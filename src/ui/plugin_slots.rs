//! Plugin slots: the elements Luna plugins insert into the DOM bridge
//! ([`crate::luna::dom::Injected`]), drawn natively next to the widget
//! they were inserted at.
//!
//! The subset drawn: text, `span`/`div`/`p`/`a`/`button`/`label`/headings/
//! lists, `img` (data:, http(s) and SVG markup), `svg`, `input`
//! (text, range, checkbox), `select`, with a simple flex row/column layout
//! and the resolved styles in [`crate::luna::dom::Style`]. Input on them goes
//! back to the plugins' listeners with [`super::plugin_dom::send`].

use std::collections::BTreeMap;

use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, UiBuilder, Vec2, vec2,
};
use serde_json::json;

use crate::luna::behind::{fixed_behind, positioned_kind, window_level, z_index};
use crate::luna::dom::{DomTarget, Position, Style, VNode};

use super::css_motion;
use super::theme_layout::TextShadowLayer;
use super::{plugin_dom, typing};

#[path = "box_effects.rs"]
mod box_effects;

/// CSS value parsing for the native renderer.
pub(crate) mod css {
    use std::borrow::Cow;
    use std::collections::BTreeMap;

    use egui::Color32;

    #[inline]
    pub(crate) fn ascii_cow_lower(s: &str) -> Cow<'_, str> {
        if s.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(s.to_ascii_lowercase())
        } else {
            Cow::Borrowed(s)
        }
    }

    #[inline]
    pub(crate) fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
        s.len() >= prefix.len()
            && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    }

    #[inline]
    pub(crate) fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
        starts_with_ignore_ascii_case(s, prefix).then(|| &s[prefix.len()..])
    }

    #[inline]
    pub(crate) fn strip_suffix_ignore_ascii_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
        (s.len() >= suffix.len()
            && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes()))
        .then(|| &s[..s.len() - suffix.len()])
    }

    #[inline]
    pub(crate) fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
        if needle.is_empty() {
            return Some(0);
        }
        debug_assert!(needle.is_ascii());
        let nb = needle.as_bytes();
        haystack
            .as_bytes()
            .windows(nb.len())
            .position(|w| w.eq_ignore_ascii_case(nb))
    }

    std::thread_local! {
        /// Device pixels per point of the window being drawn (1 until a
        /// frame says otherwise).
        static DEVICE_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    }

    /// The window's device pixels per point, for [`border_px`].
    pub fn set_device_scale(scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            DEVICE_SCALE.with(|s| s.set(scale));
        }
    }

    /// A border (or outline) width as Chromium uses it: a width of a device
    /// pixel or more is whole device pixels, rounded down (a `1.5px`
    /// border is 1 pixel wide at scale 1, `.14em` of 14 points is 1); a
    /// thinner one stays as it is (TIDAL 2.47.0's `.5px` queue panel line
    /// is a faint pixel).
    pub fn border_px(width: f32) -> f32 {
        if width.is_nan() || width <= 0.0 {
            return 0.0;
        }
        let scale = DEVICE_SCALE.with(std::cell::Cell::get);
        if width * scale < 1.0 {
            return width;
        }
        (width * scale).floor() / scale
    }

    /// A border width word ([`length`]) snapped as [`border_px`].
    pub fn border_length(value: &str, font: f32, viewport: [f32; 2]) -> Option<f32> {
        length(value, font, 0.0, viewport).map(border_px)
    }

    /// Split `s` at the first `sep` outside parentheses.
    fn split_first_top(s: &str, sep: char) -> (&str, Option<&str>) {
        let mut depth = 0i32;
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c if c == sep && depth == 0 => {
                    return (&s[..i], Some(&s[i + c.len_utf8()..]));
                }
                _ => {}
            }
        }
        (s, None)
    }

    fn has_property_defaults(vars: &BTreeMap<String, String>) -> bool {
        use std::ops::Bound::{Excluded, Included};
        vars.range::<str, _>((Included("@property "), Excluded("@property!")))
            .next()
            .is_some()
    }

    /// How long a value may grow while its variables are filled in: an
    /// embedded picture takes a few megabytes, eight times one would hurt.
    const MAX_RESOLVED: usize = 4 << 20;

    /// How many variables one value (or an SVG's markup) has filled in, and
    /// how far one may lead to the next. A value can name itself, or double
    /// at every step.
    const MAX_VARS: usize = 512;
    const MAX_VAR_DEPTH: usize = 8;

    /// Substitute `var(--x, fallback)` from `vars` (nested, a few levels),
    /// borrowing `value` when it contains no `var(`.
    pub fn resolve_vars_cow<'a>(value: &'a str, vars: &BTreeMap<String, String>) -> Cow<'a, str> {
        if !value.contains("var(") {
            return Cow::Borrowed(value);
        }
        let mut fill = Fill {
            vars,
            has_props: has_property_defaults(vars),
            left: MAX_VARS,
            overflowed: false,
            out: String::with_capacity(value.len().min(MAX_RESOLVED)),
        };
        fill.push(value, 0);
        Cow::Owned(fill.out)
    }

    /// A value being written out with its variables filled in.
    struct Fill<'a> {
        vars: &'a BTreeMap<String, String>,
        has_props: bool,
        left: usize,
        overflowed: bool,
        out: String,
    }

    impl Fill<'_> {
        fn push_limited(&mut self, s: &str) -> bool {
            if self.overflowed {
                return false;
            }
            if self.out.len().saturating_add(s.len()) > MAX_RESOLVED {
                self.overflowed = true;
                return false;
            }
            self.out.push_str(s);
            true
        }

        fn push(&mut self, value: &str, depth: usize) {
            let mut rest = value;
            while let Some(start) = rest.find("var(") {
                if self.overflowed || self.out.len().saturating_add(start) > MAX_RESOLVED {
                    self.overflowed = true;
                    return;
                }
                if depth == MAX_VAR_DEPTH || self.left == 0 {
                    break;
                }
                let Some(end) = matching_paren(rest, start + 3) else {
                    break;
                };
                self.left -= 1;
                self.out.push_str(&rest[..start]);
                let (name, fallback) = split_first_top(&rest[start + 4..end], ',');
                let name = name.trim();
                let vars = self.vars;
                let own = vars.get(name).or_else(|| {
                    self.has_props
                        .then(|| vars.get(&format!("@property {name}")))
                        .flatten()
                });
                match own {
                    Some(v) => self.push(v, depth + 1),
                    None => self.push(fallback.unwrap_or_default().trim(), depth + 1),
                }
                if self.overflowed {
                    return;
                }
                rest = &rest[end + 1..];
            }
            let _ = self.push_limited(rest);
        }
    }

    /// Substitute `var(--x, fallback)` from `vars` (nested, a few levels).
    pub fn resolve_vars(value: &str, vars: &BTreeMap<String, String>) -> String {
        resolve_vars_cow(value, vars).into_owned()
    }

    /// How deep functions and parentheses may sit in each other. Each level
    /// takes a piece of the stack, and a stylesheet can hold millions.
    const MAX_NESTING: usize = 32;

    /// Whether the parentheses in `s` go deeper than this module reads.
    /// Skips CSS quoted strings and backslash escapes so `[a=")"]` or `\)`
    /// cannot cancel real nesting depth.
    pub(crate) fn too_deep(s: &str) -> bool {
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                let _ = chars.next();
                continue;
            }
            if let Some(q) = quote {
                if c == q || c == '\n' {
                    quote = None;
                }
                continue;
            }
            match c {
                '"' | '\'' => quote = Some(c),
                '(' => {
                    depth += 1;
                    if depth > MAX_NESTING {
                        return true;
                    }
                }
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        false
    }

    /// Index of the `)` closing the `(` at `open`.
    pub(crate) fn matching_paren(s: &str, open: usize) -> Option<usize> {
        let mut depth = 0;
        for (i, b) in s.bytes().enumerate().skip(open) {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Zero-allocation iterator over segments split on `sep` outside parentheses.
    pub struct SplitTop<'a> {
        s: &'a str,
        sep: char,
        pos: usize,
        depth: usize,
        done: bool,
    }

    impl<'a> Iterator for SplitTop<'a> {
        type Item = &'a str;

        fn next(&mut self) -> Option<Self::Item> {
            if self.done {
                return None;
            }
            let start = self.pos;
            for (rel, c) in self.s[start..].char_indices() {
                let i = start + rel;
                match c {
                    '(' => self.depth += 1,
                    ')' => self.depth = self.depth.saturating_sub(1),
                    c if c == self.sep && self.depth == 0 => {
                        self.pos = i + c.len_utf8();
                        return Some(&self.s[start..i]);
                    }
                    _ => {}
                }
            }
            self.done = true;
            Some(&self.s[start..])
        }
    }

    /// Iterate over segments split on `sep` outside parentheses without allocating.
    pub fn split_top_iter(s: &str, sep: char) -> SplitTop<'_> {
        SplitTop {
            s,
            sep,
            pos: 0,
            depth: 0,
            done: false,
        }
    }

    /// Split on `sep` outside parentheses.
    pub fn split_top(s: &str, sep: char) -> Vec<&str> {
        split_top_iter(s, sep).collect()
    }

    /// Whether a picture's address from plugin or theme CSS may be loaded:
    /// `https://`, `http://` and `data:` only. Never a local or network
    /// path (`file:`, `//host/share`, `\\host\share`, `C:\...`): opening a
    /// UNC path makes Windows sign in to that server with the user's
    /// credentials.
    pub fn safe_uri(uri: &str) -> bool {
        let u = uri.trim();
        if starts_with_ignore_ascii_case(u, "data:") {
            return true;
        }
        let rest = strip_prefix_ignore_ascii_case(u, "https://")
            .or_else(|| strip_prefix_ignore_ascii_case(u, "http://"));
        rest.is_some_and(|r| !r.is_empty() && !r.starts_with(['/', '\\']) && !r.contains('\\'))
    }

    /// Zero-allocation iterator over whitespace-separated CSS tokens outside parentheses.
    pub struct Words<'a> {
        s: &'a str,
        pos: usize,
        depth: usize,
    }

    impl<'a> Iterator for Words<'a> {
        type Item = &'a str;

        fn next(&mut self) -> Option<Self::Item> {
            let mut start: Option<usize> = None;
            let bytes = self.s.as_bytes();
            let tail = &self.s[self.pos..];
            for (rel, c) in tail.char_indices() {
                let i = self.pos + rel;
                match c {
                    '(' => {
                        self.depth += 1;
                        start.get_or_insert(i);
                    }
                    ')' => {
                        if self.depth > 0 {
                            self.depth -= 1;
                            if self.depth == 0
                                && let Some(s0) = start
                            {
                                self.pos = i + 1;
                                return Some(&self.s[s0..=i]);
                            }
                        } else {
                            start.get_or_insert(i);
                        }
                    }
                    c if c.is_whitespace() && self.depth == 0 => {
                        if let Some(s0) = start {
                            self.pos = i + c.len_utf8();
                            return Some(&self.s[s0..i]);
                        }
                    }
                    _ => {
                        start.get_or_insert(i);
                    }
                }
            }
            self.pos = bytes.len();
            start.map(|s0| &self.s[s0..])
        }
    }

    /// Iterate over whitespace-separated tokens outside parentheses without allocating.
    pub fn words_iter(s: &str) -> Words<'_> {
        Words {
            s,
            pos: 0,
            depth: 0,
        }
    }

    /// Split on whitespace outside parentheses.
    pub fn words(s: &str) -> Vec<&str> {
        if s.trim().is_empty() {
            return Vec::new();
        }
        words_iter(s).collect()
    }

    fn strip_important(value: &str) -> &str {
        let v = value.trim();
        if let Some(rest) = strip_suffix_ignore_ascii_case(v, "important") {
            let before = rest.trim_end();
            if let Some(clean) = before.strip_suffix('!') {
                return clean.trim_end();
            }
        }
        v
    }

    /// A CSS colour: hex, `rgb[a]()`, `hsl[a]()`, `color-mix(in srgb, ...)`,
    /// named colours and `transparent`. `var()` must be resolved first.
    pub fn color(value: &str) -> Option<Color32> {
        let v = strip_important(value);
        if let Some(hex) = v.strip_prefix('#') {
            return hex_color(hex);
        }
        for f in [
            "rgba", "rgb", "hsla", "hsl", "hwba", "hwb", "oklab", "oklch", "lab", "lch", "color",
        ] {
            if let Some(args) = whole_func_ci(v, f)
                && starts_with_ignore_ascii_case(args.trim_start(), "from")
                && args
                    .trim_start()
                    .as_bytes()
                    .get(4)
                    .is_some_and(u8::is_ascii_whitespace)
            {
                if let Some(c) = relative_color(f, args) {
                    return Some(c);
                }
                let lower = ascii_cow_lower(v);
                return modern(&lower);
            }
        }
        if let Some(args) = whole_func_ci(v, "rgba").or_else(|| whole_func_ci(v, "rgb")) {
            let (n, len) = numbers_4(args, false);
            let ch = |i: usize| -> Option<f32> {
                if i >= len {
                    return None;
                }
                let (x, pct) = n[i];
                Some(if pct { x * 2.55 } else { x })
            };
            let a = alpha((len > 3).then_some(&n[3]));
            return Some(Color32::from_rgba_unmultiplied(
                ch(0)?.round().clamp(0.0, 255.0) as u8,
                ch(1)?.round().clamp(0.0, 255.0) as u8,
                ch(2)?.round().clamp(0.0, 255.0) as u8,
                a,
            ));
        }
        if let Some(args) = whole_func_ci(v, "hsla").or_else(|| whole_func_ci(v, "hsl")) {
            let (n, len) = numbers_4(args, true);
            if len < 3 {
                return None;
            }
            let h = n[0].0;
            let s = n[1].0 / 100.0;
            let l = n[2].0 / 100.0;
            let [r, g, b] = hsl_to_rgb(h, s, l);
            return Some(Color32::from_rgba_unmultiplied(
                r,
                g,
                b,
                alpha((len > 3).then_some(&n[3])),
            ));
        }
        if let Some(args) = whole_func_ci(v, "color-mix") {
            return color_mix(args);
        }
        if v.bytes().all(|b| b.is_ascii_alphabetic()) {
            let lower = ascii_cow_lower(v);
            return named(&lower).or_else(|| modern(&lower));
        }
        modern_func(v)
    }

    fn modern_func(v: &str) -> Option<Color32> {
        let function = ["hwb", "hwba", "lab", "lch", "oklab", "oklch", "color"]
            .iter()
            .chain(["rgb", "rgba", "hsl", "hsla"].iter())
            .any(|f| whole_func_ci(v, f).is_some());
        if !function {
            return None;
        }
        let lower = ascii_cow_lower(v);
        let [r, g, b, a] = csscolorparser::parse(&lower).ok()?.clamp().to_rgba8();
        Some(Color32::from_rgba_unmultiplied(r, g, b, a))
    }

    /// The rest of CSS Color 4 and 5 that Chromium draws, read by
    /// `csscolorparser`: all 148 named colours, `hwb()`, `lab()`, `lch()`,
    /// `oklab()`, `oklch()`, `color(srgb ...)` and the other predefined
    /// spaces, and relative colours whose channels are names or plain
    /// numbers (`rgb(from red r g b / 0.5)`; the crate does not read a
    /// percentage there yet). A name is looked up in the crate's table and
    /// only those functions are passed on: the crate also reads a bare hex
    /// word (`fade`) and `hsv()`, which CSS does not.
    fn modern(v: &str) -> Option<Color32> {
        if v.bytes().all(|b| b.is_ascii_alphabetic()) {
            let [r, g, b] = *csscolorparser::NAMED_COLORS.get(v.into())?;
            return Some(Color32::from_rgb(r, g, b));
        }
        modern_func(v)
    }

    pub fn func<'a>(v: &'a str, name: &str) -> Option<&'a str> {
        let rest = v.strip_prefix(name)?.trim_start();
        if !rest.starts_with('(') {
            return None;
        }
        match matching_paren(rest, 0) {
            Some(end) => Some(&rest[1..end]),
            None => Some(&rest[1..]),
        }
    }

    pub(crate) fn func_ci<'a>(v: &'a str, name: &str) -> Option<&'a str> {
        let rest = strip_prefix_ignore_ascii_case(v, name)?.trim_start();
        if !rest.starts_with('(') {
            return None;
        }
        match matching_paren(rest, 0) {
            Some(end) => Some(&rest[1..end]),
            None => Some(&rest[1..]),
        }
    }

    /// Like [`func_ci`], but requires a matching closing `)` and no trailing
    /// tokens after it (rejecting `rgb(255,0,0) junk` and unclosed `rgb(255,0,0`).
    pub(crate) fn whole_func_ci<'a>(v: &'a str, name: &str) -> Option<&'a str> {
        let rest = strip_prefix_ignore_ascii_case(v, name)?.trim_start();
        if !rest.starts_with('(') {
            return None;
        }
        let end = matching_paren(rest, 0)?;
        rest[end + 1..].trim().is_empty().then_some(&rest[1..end])
    }

    /// Strict CSS Syntax Level 3 `<number-token>` validator:
    /// `[+-]? ( [0-9]+ ('.' [0-9]+)? | '.' [0-9]+ ) ( [eE] [+-]? [0-9]+ )?`.
    /// Rejects trailing dots (`"0."`), `nan`, `inf`, and trailing junk.
    fn is_valid_css_number(s: &str) -> bool {
        let b = s.as_bytes();
        let mut i = 0;
        if b.get(i).is_some_and(|&c| c == b'+' || c == b'-') {
            i += 1;
        }
        let int_start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        let has_int = i > int_start;
        let mut has_frac = false;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let frac_start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == frac_start {
                return false;
            }
            has_frac = true;
        }
        if !has_int && !has_frac {
            return false;
        }
        if b.get(i).is_some_and(|&c| c == b'e' || c == b'E') {
            i += 1;
            if b.get(i).is_some_and(|&c| c == b'+' || c == b'-') {
                i += 1;
            }
            let exp_start = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == exp_start {
                return false;
            }
        }
        i == b.len()
    }

    /// Up to 4 numbers of a colour function, with whether each was a percentage,
    /// avoiding heap allocations when no `calc(` is present. Returns length `0`
    /// if any token violates CSS `<number-token>` grammar.
    fn numbers_4(args: &str, allow_hue_unit: bool) -> ([(f32, bool); 4], usize) {
        let resolved: Cow<'_, str> = if find_ignore_ascii_case(args, "calc(").is_some() {
            let mut buf = args.to_string();
            let mut found = 0;
            while let Some(at) = find_ignore_ascii_case(&buf, "calc(") {
                found += 1;
                let Some(end) = matching_paren(&buf, at + 4).filter(|_| found <= 4) else {
                    return ([(0.0, false); 4], 0);
                };
                let Some(n) =
                    length(&buf[at..=end], 14.0, 100.0, [0.0, 0.0]).filter(|v| v.is_finite())
                else {
                    return ([(0.0, false); 4], 0);
                };
                let value = n.to_string();
                buf.replace_range(at..=end, &value);
            }
            Cow::Owned(buf)
        } else {
            Cow::Borrowed(args)
        };
        let mut out = [(0.0f32, false); 4];
        let mut len = 0;
        for raw in resolved.split(|c: char| c == ',' || c == '/' || c.is_whitespace()) {
            if raw.is_empty() {
                continue;
            }
            if len == 4 {
                return ([(0.0, false); 4], 0);
            }
            let pct = raw.ends_with('%');
            let (num_str, scale) = if pct {
                (&raw[..raw.len() - 1], 1.0_f32)
            } else if allow_hue_unit && len == 0 {
                if let Some(n) = strip_suffix_ignore_ascii_case(raw, "deg") {
                    (n, 1.0_f32)
                } else if let Some(n) = strip_suffix_ignore_ascii_case(raw, "grad") {
                    (n, 0.9_f32)
                } else if let Some(n) = strip_suffix_ignore_ascii_case(raw, "rad") {
                    (n, 180.0 / std::f32::consts::PI)
                } else if let Some(n) = strip_suffix_ignore_ascii_case(raw, "turn") {
                    (n, 360.0_f32)
                } else {
                    (raw, 1.0_f32)
                }
            } else {
                (raw, 1.0_f32)
            };
            if !is_valid_css_number(num_str) {
                return ([(0.0, false); 4], 0);
            }
            let Ok(x) = num_str.parse::<f32>() else {
                return ([(0.0, false); 4], 0);
            };
            if !x.is_finite() {
                return ([(0.0, false); 4], 0);
            }
            out[len] = (x * scale, pct);
            len += 1;
        }
        (out, len)
    }

    fn alpha(a: Option<&(f32, bool)>) -> u8 {
        match a {
            Some((x, true)) => (x / 100.0 * 255.0).round().clamp(0.0, 255.0) as u8,
            Some((x, false)) => (x * 255.0).round().clamp(0.0, 255.0) as u8,
            None => 255,
        }
    }

    fn hex_color(hex: &str) -> Option<Color32> {
        let digit = |i: usize| u8::from_str_radix(hex.get(i..i + 1)?, 16).ok();
        let pair = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        match hex.len() {
            3 | 4 => {
                let d = |i| digit(i).map(|x| x * 17);
                let a = if hex.len() == 4 { d(3)? } else { 255 };
                Some(Color32::from_rgba_unmultiplied(d(0)?, d(1)?, d(2)?, a))
            }
            6 | 8 => {
                let a = if hex.len() == 8 { pair(6)? } else { 255 };
                Some(Color32::from_rgba_unmultiplied(
                    pair(0)?,
                    pair(2)?,
                    pair(4)?,
                    a,
                ))
            }
            _ => None,
        }
    }

    fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
        let h = h.rem_euclid(360.0) / 360.0;
        let s = s.clamp(0.0, 1.0);
        let l = l.clamp(0.0, 1.0);
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let channel = |t: f32| {
            let t = t.rem_euclid(1.0);
            let v = if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            };
            (v * 255.0).round().clamp(0.0, 255.0) as u8
        };
        [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
    }

    /// `color-mix(in <space> [<method> hue], A [p], B [p])`, premultiplied
    /// as CSS mixes, in the space it names (see [`mix_in`]). Percentages
    /// summing to under 100% scale the result's alpha by their sum, as CSS
    /// Color 5 says (`color-mix(in srgb, red 20%, blue 20%)` is 40% opaque).
    fn color_mix(args: &str) -> Option<Color32> {
        if too_deep(args) {
            return None;
        }
        let mut split = split_top_iter(args, ',');
        let p0 = split.next()?;
        let p1 = split.next()?;
        let p2 = split.next()?;
        if split.next().is_some() {
            return None;
        }
        let mut method_iter = words_iter(p0.trim());
        let (space, hue) = match (
            method_iter.next(),
            method_iter.next(),
            method_iter.next(),
            method_iter.next(),
        ) {
            (Some(kw), Some(sp), Some(h), Some(hue_kw))
                if kw.eq_ignore_ascii_case("in") && hue_kw.eq_ignore_ascii_case("hue") =>
            {
                (sp, h)
            }
            (Some(kw), Some(sp), _, _) if kw.eq_ignore_ascii_case("in") => (sp, "shorter"),
            _ => ("srgb", "shorter"),
        };
        fn separate_glued_pct(input: &str) -> Cow<'_, str> {
            let bytes = input.as_bytes();
            let needs_split = bytes.windows(2).any(|w| {
                w[0] == b')' && (w[1].is_ascii_digit() || matches!(w[1], b'.' | b'+' | b'-'))
            });
            if !needs_split {
                return Cow::Borrowed(input);
            }
            let mut out = String::with_capacity(input.len() + 4);
            let mut prev_close = false;
            for ch in input.chars() {
                if prev_close && (ch.is_ascii_digit() || matches!(ch, '.' | '+' | '-')) {
                    out.push(' ');
                }
                out.push(ch);
                prev_close = ch == ')';
            }
            Cow::Owned(out)
        }
        let side = |p: &str| -> Option<(Color32, Option<f32>)> {
            let normalized = separate_glued_pct(p.trim());
            let mut pct = None;
            let mut first_col: Option<&str> = None;
            let mut multi_col: Option<String> = None;
            for tok in words_iter(&normalized) {
                if tok.ends_with('%') {
                    if pct.is_none() {
                        pct = tok
                            .trim_end_matches('%')
                            .parse::<f32>()
                            .ok()
                            .map(|x| x / 100.0);
                    }
                } else if let Some(buf) = &mut multi_col {
                    buf.push(' ');
                    buf.push_str(tok);
                } else if let Some(prev) = first_col {
                    let mut buf = String::with_capacity(prev.len() + 1 + tok.len());
                    buf.push_str(prev);
                    buf.push(' ');
                    buf.push_str(tok);
                    multi_col = Some(buf);
                } else {
                    first_col = Some(tok);
                }
            }
            let c = match (&multi_col, first_col) {
                (Some(s), _) => color(s)?,
                (None, Some(s)) => color(s)?,
                (None, None) => return None,
            };
            Some((c, pct))
        };
        let (a, pa) = side(p1)?;
        let (b, pb) = side(p2)?;
        let (pa, pb, scale) = match (pa, pb) {
            (Some(pa), Some(pb)) => (
                pa / (pa + pb).max(1e-6),
                pb / (pa + pb).max(1e-6),
                (pa + pb).min(1.0),
            ),
            (Some(pa), None) => (pa, 1.0 - pa, 1.0),
            (None, Some(pb)) => (1.0 - pb, pb, 1.0),
            (None, None) => (0.5, 0.5, 1.0),
        };
        if !space.eq_ignore_ascii_case("srgb") {
            let space_lc = ascii_cow_lower(space);
            let hue_lc = ascii_cow_lower(hue);
            let mixed = mix_in(&space_lc, &hue_lc, a, b, pa, pb)?;
            let [r, g, b, alpha] = mixed.to_srgba_unmultiplied();
            let alpha = (f32::from(alpha) * scale).round() as u8;
            return Some(Color32::from_rgba_unmultiplied(r, g, b, alpha));
        }
        let a = a.to_srgba_unmultiplied().map(f32::from);
        let b = b.to_srgba_unmultiplied().map(f32::from);
        let alpha = a[3] * pa + b[3] * pb;
        if alpha <= 0.0 {
            return Some(Color32::TRANSPARENT);
        }
        let ch = |i: usize| ((a[i] * a[3] * pa + b[i] * b[3] * pb) / alpha).round() as u8;
        Some(Color32::from_rgba_unmultiplied(
            ch(0),
            ch(1),
            ch(2),
            (alpha * scale).round() as u8,
        ))
    }

    /// `a` `t` of the way to `b` in Oklab, alpha premultiplied: how CSS
    /// interpolates a gradient whose stops are not all legacy sRGB colours.
    pub fn oklab_between(a: Color32, b: Color32, t: f32) -> Color32 {
        mix_in("oklab", "shorter", a, b, 1.0 - t, t).unwrap_or(a)
    }

    /// Two colours mixed in a CSS interpolation space other than `srgb`:
    /// `srgb-linear`, `lab`, `oklab`, `xyz`/`xyz-d65`, `xyz-d50`, or the
    /// polar `hsl`, `hwb`, `lch`, `oklch`, whose hue goes the `shorter`
    /// (default), `longer`, `increasing` or `decreasing` way round. Every
    /// other component is premultiplied by alpha; a hue that is powerless
    /// (a grey) takes the other colour's.
    fn mix_in(space: &str, hue: &str, a: Color32, b: Color32, pa: f32, pb: f32) -> Option<Color32> {
        use csscolorparser::Color;
        type To = fn(&Color) -> [f32; 4];
        type From = fn([f32; 4]) -> Color;
        let (to, from, hue_at): (To, From, Option<usize>) = match space {
            "srgb-linear" => (
                |c| c.to_linear_rgba(),
                |[r, g, b, a]| Color::from_linear_rgba(r, g, b, a),
                None,
            ),
            "lab" => (
                |c| c.to_laba(),
                |[l, x, y, a]| Color::from_laba(l, x, y, a),
                None,
            ),
            "oklab" => (
                |c| c.to_oklaba(),
                |[l, x, y, a]| Color::from_oklaba(l, x, y, a),
                None,
            ),
            "xyz" | "xyz-d65" => (
                |c| c.to_xyz_d65(),
                |[x, y, z, a]| Color::from_xyz_d65(x, y, z, a),
                None,
            ),
            "xyz-d50" => (
                |c| c.to_xyz_d50(),
                |[x, y, z, a]| Color::from_xyz_d50(x, y, z, a),
                None,
            ),
            "hsl" => (
                |c| c.to_hsla(),
                |[h, s, l, a]| Color::from_hsla(h, s, l, a),
                Some(0),
            ),
            "hwb" => (
                |c| c.to_hwba(),
                |[h, w, b, a]| Color::from_hwba(h, w, b, a),
                Some(0),
            ),
            "lch" => (
                |c| {
                    let [l, c, h, a] = c.to_lcha();
                    [l, c, h.to_degrees(), a]
                },
                |[l, c, h, a]| Color::from_lcha(l, c, h.to_radians(), a),
                Some(2),
            ),
            "oklch" => (
                |c| {
                    let [l, c, h, a] = c.to_oklcha();
                    [l, c, h.to_degrees(), a]
                },
                |[l, c, h, a]| Color::from_oklcha(l, c, h.to_radians(), a),
                Some(2),
            ),
            _ => return None,
        };
        let parsed = |c: Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            to(&Color::from_rgba8(r, g, b, a))
        };
        let (mut x, mut y) = (parsed(a), parsed(b));
        let alpha = x[3] * pa + y[3] * pb;
        if alpha <= 0.0 {
            return Some(Color32::TRANSPARENT);
        }
        let mut out = [0.0, 0.0, 0.0, alpha];
        if let Some(h) = hue_at {
            // A grey's hue is powerless: hsl with no saturation, hwb as
            // white plus black reaches 1, lch and oklch with no chroma.
            let powerless = |c: &[f32; 4]| match space {
                "hsl" => c[1] < 1e-4,
                "hwb" => c[1] + c[2] >= 1.0 - 1e-4,
                "lch" => c[1] < 1e-2,
                _ => c[1] < 1e-4,
            };
            match (powerless(&x), powerless(&y)) {
                (true, false) => x[h] = y[h],
                (false, true) => y[h] = x[h],
                (true, true) => (x[h], y[h]) = (0.0, 0.0),
                (false, false) => {}
            }
            let (mut h1, mut h2) = (x[h].rem_euclid(360.0), y[h].rem_euclid(360.0));
            let d = h2 - h1;
            match hue {
                "longer" if d > 0.0 && d < 180.0 => h1 += 360.0,
                "longer" if d > -180.0 && d <= 0.0 => h2 += 360.0,
                "increasing" if h2 < h1 => h2 += 360.0,
                "decreasing" if h1 < h2 => h1 += 360.0,
                "shorter" if d > 180.0 => h1 += 360.0,
                "shorter" if d < -180.0 => h2 += 360.0,
                _ => {}
            }
            out[h] = h1 * pa + h2 * pb;
        }
        for i in (0..3).filter(|i| Some(*i) != hue_at) {
            out[i] = (x[i] * x[3] * pa + y[i] * y[3] * pb) / alpha;
        }
        let [r, g, b, a] = from(out).clamp().to_rgba8();
        Some(Color32::from_rgba_unmultiplied(r, g, b, a))
    }

    /// Evaluates CSS Color 5 relative color syntax (`rgb(from ...)`,
    /// `hsl(from ...)`, `hwb(from ...)`, `oklab(from ...)`, `oklch(from ...)`,
    /// `lab(from ...)`, `lch(from ...)`, `color(from ...)`), including channel
    /// variables, percentages, angle units, `none`, and `calc(...)` / `min()` /
    /// `max()` / `clamp()` expressions.
    fn relative_color(fn_name: &str, args: &str) -> Option<Color32> {
        use csscolorparser::Color;
        if too_deep(args) {
            return None;
        }
        let rest = strip_prefix_ignore_ascii_case(args.trim_start(), "from")?.trim_start();
        let mut iter = words_iter(rest);
        let origin_tok = iter.next()?;
        let origin = color(origin_tok)?;
        // Remaining channel syntax after `<origin>` (and `<space>` for `color()`):
        // split top-level `/` for optional alpha.
        let mut tail = rest.get(origin_tok.len()..)?.trim();
        let color_space = if fn_name == "color" {
            let space_tok = words_iter(tail).next()?;
            tail = tail.get(space_tok.len()..)?.trim();
            Some(space_tok)
        } else {
            None
        };
        let (chan_part, alpha_part) = split_top_once(tail, '/');
        let mut chans = [""; 3];
        let mut count = 0usize;
        for tok in words_iter(chan_part) {
            if count >= 3 {
                return None;
            }
            chans[count] = tok;
            count += 1;
        }
        if count != 3 {
            return None;
        }
        let alpha_tok = alpha_part.map(str::trim).filter(|s| !s.is_empty());
        let [or, og, ob, oa] = origin.to_srgba_unmultiplied();
        let oc = Color::from_rgba8(or, og, ob, oa);
        let orig_a = f32::from(oa) / 255.0;
        let eval_alpha = |vars: &[(&str, f32)]| -> Option<f32> {
            match alpha_tok {
                Some(tok) => eval_rel_expr(tok, vars, 1.0, false).map(|a| a.clamp(0.0, 1.0)),
                None => Some(orig_a),
            }
        };
        match fn_name {
            "rgb" | "rgba" => {
                let vars = [
                    ("r", f32::from(or)),
                    ("g", f32::from(og)),
                    ("b", f32::from(ob)),
                    ("alpha", orig_a),
                ];
                let r = eval_rel_expr(chans[0], &vars, 255.0, false)?;
                let g = eval_rel_expr(chans[1], &vars, 255.0, false)?;
                let b = eval_rel_expr(chans[2], &vars, 255.0, false)?;
                let a = eval_alpha(&vars)?;
                Some(Color32::from_rgba_unmultiplied(
                    r.round().clamp(0.0, 255.0) as u8,
                    g.round().clamp(0.0, 255.0) as u8,
                    b.round().clamp(0.0, 255.0) as u8,
                    (a * 255.0).round().clamp(0.0, 255.0) as u8,
                ))
            }
            "hsl" | "hsla" => {
                let [oh, os, ol, _] = oc.to_hsla();
                let vars = [
                    ("h", oh.rem_euclid(360.0)),
                    ("s", os * 100.0),
                    ("l", ol * 100.0),
                    ("alpha", orig_a),
                ];
                let h = eval_rel_expr(chans[0], &vars, 360.0, true)?.rem_euclid(360.0);
                let s = (eval_rel_expr(chans[1], &vars, 100.0, false)? / 100.0).clamp(0.0, 1.0);
                let l = (eval_rel_expr(chans[2], &vars, 100.0, false)? / 100.0).clamp(0.0, 1.0);
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = Color::from_hsla(h, s, l, a).clamp().to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            "hwb" | "hwba" => {
                let [oh, ow, ob, _] = oc.to_hwba();
                let vars = [
                    ("h", oh.rem_euclid(360.0)),
                    ("w", ow * 100.0),
                    ("b", ob * 100.0),
                    ("alpha", orig_a),
                ];
                let h = eval_rel_expr(chans[0], &vars, 360.0, true)?.rem_euclid(360.0);
                let w = (eval_rel_expr(chans[1], &vars, 100.0, false)? / 100.0).clamp(0.0, 1.0);
                let b = (eval_rel_expr(chans[2], &vars, 100.0, false)? / 100.0).clamp(0.0, 1.0);
                let a = eval_alpha(&vars)?;
                let [r, g, bl, al] = Color::from_hwba(h, w, b, a).clamp().to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, bl, al))
            }
            "oklab" => {
                let [ol, oa_c, ob_c, _] = oc.to_oklaba();
                let vars = [("l", ol), ("a", oa_c), ("b", ob_c), ("alpha", orig_a)];
                let l = eval_rel_expr(chans[0], &vars, 1.0, false)?.clamp(0.0, 1.0);
                let a_c = eval_rel_expr(chans[1], &vars, 0.4, false)?;
                let b_c = eval_rel_expr(chans[2], &vars, 0.4, false)?;
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = Color::from_oklaba(l, a_c, b_c, a).clamp().to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            "oklch" => {
                let [ol, oc_c, oh_rad, _] = oc.to_oklcha();
                let vars = [
                    ("l", ol),
                    ("c", oc_c),
                    ("h", oh_rad.to_degrees().rem_euclid(360.0)),
                    ("alpha", orig_a),
                ];
                let l = eval_rel_expr(chans[0], &vars, 1.0, false)?.clamp(0.0, 1.0);
                let c = eval_rel_expr(chans[1], &vars, 0.4, false)?.max(0.0);
                let h = eval_rel_expr(chans[2], &vars, 360.0, true)?.rem_euclid(360.0);
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = Color::from_oklcha(l, c, h.to_radians(), a)
                    .clamp()
                    .to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            "lab" => {
                let [ol, oa_c, ob_c, _] = oc.to_laba();
                let vars = [("l", ol), ("a", oa_c), ("b", ob_c), ("alpha", orig_a)];
                let l = eval_rel_expr(chans[0], &vars, 100.0, false)?.clamp(0.0, 100.0);
                let a_c = eval_rel_expr(chans[1], &vars, 125.0, false)?;
                let b_c = eval_rel_expr(chans[2], &vars, 125.0, false)?;
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = Color::from_laba(l, a_c, b_c, a).clamp().to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            "lch" => {
                let [ol, oc_c, oh_rad, _] = oc.to_lcha();
                let vars = [
                    ("l", ol),
                    ("c", oc_c),
                    ("h", oh_rad.to_degrees().rem_euclid(360.0)),
                    ("alpha", orig_a),
                ];
                let l = eval_rel_expr(chans[0], &vars, 100.0, false)?.clamp(0.0, 100.0);
                let c = eval_rel_expr(chans[1], &vars, 150.0, false)?.max(0.0);
                let h = eval_rel_expr(chans[2], &vars, 360.0, true)?.rem_euclid(360.0);
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = Color::from_lcha(l, c, h.to_radians(), a).clamp().to_rgba8();
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            "color" => {
                let space = ascii_cow_lower(color_space?);
                let (origin_ch, is_xyz) = match space.as_ref() {
                    "srgb" => (
                        [
                            f32::from(or) / 255.0,
                            f32::from(og) / 255.0,
                            f32::from(ob) / 255.0,
                        ],
                        false,
                    ),
                    "srgb-linear" => {
                        let [lr, lg, lb, _] = oc.to_linear_rgba();
                        ([lr, lg, lb], false)
                    }
                    "xyz" | "xyz-d65" => {
                        let [x, y, z, _] = oc.to_xyz_d65();
                        ([x, y, z], true)
                    }
                    "xyz-d50" => {
                        let [x, y, z, _] = oc.to_xyz_d50();
                        ([x, y, z], true)
                    }
                    "display-p3" => {
                        let [x, y, z, _] = oc.to_xyz_d65();
                        (xyz65_to_display_p3([x, y, z]), false)
                    }
                    "a98-rgb" => {
                        let [x, y, z, _] = oc.to_xyz_d65();
                        (xyz65_to_a98_rgb([x, y, z]), false)
                    }
                    "prophoto-rgb" => {
                        let [x, y, z, _] = oc.to_xyz_d50();
                        (xyz50_to_prophoto_rgb([x, y, z]), false)
                    }
                    "rec2020" => {
                        let [x, y, z, _] = oc.to_xyz_d65();
                        (xyz65_to_rec2020([x, y, z]), false)
                    }
                    _ => return None,
                };
                let vars = if is_xyz {
                    [
                        ("x", origin_ch[0]),
                        ("y", origin_ch[1]),
                        ("z", origin_ch[2]),
                        ("alpha", orig_a),
                    ]
                } else {
                    [
                        ("r", origin_ch[0]),
                        ("g", origin_ch[1]),
                        ("b", origin_ch[2]),
                        ("alpha", orig_a),
                    ]
                };
                let c0 = eval_rel_expr(chans[0], &vars, 1.0, false)?;
                let c1 = eval_rel_expr(chans[1], &vars, 1.0, false)?;
                let c2 = eval_rel_expr(chans[2], &vars, 1.0, false)?;
                let a = eval_alpha(&vars)?;
                let [r, g, b, al] = match space.as_ref() {
                    "srgb" => [
                        (c0 * 255.0).round().clamp(0.0, 255.0) as u8,
                        (c1 * 255.0).round().clamp(0.0, 255.0) as u8,
                        (c2 * 255.0).round().clamp(0.0, 255.0) as u8,
                        (a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ],
                    "srgb-linear" => Color::from_linear_rgba(c0, c1, c2, a).clamp().to_rgba8(),
                    "xyz" | "xyz-d65" => Color::from_xyz_d65(c0, c1, c2, a).clamp().to_rgba8(),
                    "xyz-d50" => Color::from_xyz_d50(c0, c1, c2, a).clamp().to_rgba8(),
                    "display-p3" => {
                        let [x, y, z] = display_p3_to_xyz65([c0, c1, c2]);
                        Color::from_xyz_d65(x, y, z, a).clamp().to_rgba8()
                    }
                    "a98-rgb" => {
                        let [x, y, z] = a98_rgb_to_xyz65([c0, c1, c2]);
                        Color::from_xyz_d65(x, y, z, a).clamp().to_rgba8()
                    }
                    "prophoto-rgb" => {
                        let [x, y, z] = prophoto_rgb_to_xyz50([c0, c1, c2]);
                        Color::from_xyz_d50(x, y, z, a).clamp().to_rgba8()
                    }
                    "rec2020" => {
                        let [x, y, z] = rec2020_to_xyz65([c0, c1, c2]);
                        Color::from_xyz_d65(x, y, z, a).clamp().to_rgba8()
                    }
                    _ => return None,
                };
                Some(Color32::from_rgba_unmultiplied(r, g, b, al))
            }
            _ => None,
        }
    }

    fn mat3_mul(m: [f64; 9], v: [f64; 3]) -> [f64; 3] {
        [
            m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
            m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
            m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
        ]
    }

    fn srgb_to_lin_f64(c: f64) -> f64 {
        let a = c.abs();
        if a <= 0.04045 {
            c / 12.92
        } else {
            c.signum() * ((a + 0.055) / 1.055).powf(2.4)
        }
    }

    fn lin_to_srgb_f64(c: f64) -> f64 {
        let a = c.abs();
        if a <= 0.003_130_8 {
            12.92 * c
        } else {
            c.signum() * (1.055 * a.powf(1.0 / 2.4) - 0.055)
        }
    }

    fn xyz65_to_display_p3(xyz: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            2.493_496_911_941_43,
            -0.931_383_617_919_124,
            -0.402_710_784_450_717,
            -0.829_488_969_561_575,
            1.762_664_060_318_35,
            0.023_624_685_841_943_6,
            0.035_845_830_243_784_5,
            -0.076_172_389_268_041_8,
            0.956_884_524_007_687,
        ];
        let lin = mat3_mul(M, xyz.map(f64::from));
        [
            lin_to_srgb_f64(lin[0]) as f32,
            lin_to_srgb_f64(lin[1]) as f32,
            lin_to_srgb_f64(lin[2]) as f32,
        ]
    }

    fn display_p3_to_xyz65(rgb: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            0.486_570_948_648_216,
            0.265_667_693_169_093,
            0.198_217_285_234_363,
            0.228_974_564_069_749,
            0.691_738_521_836_506,
            0.079_286_914_093_745,
            0.0,
            0.045_113_381_858_902_6,
            1.043_944_368_900_98,
        ];
        let lin = [
            srgb_to_lin_f64(f64::from(rgb[0])),
            srgb_to_lin_f64(f64::from(rgb[1])),
            srgb_to_lin_f64(f64::from(rgb[2])),
        ];
        let xyz = mat3_mul(M, lin);
        [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32]
    }

    fn xyz65_to_a98_rgb(xyz: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            2.041_587_903_810_75,
            -0.565_006_974_278_86,
            -0.344_731_350_778_33,
            -0.969_243_636_280_88,
            1.875_967_501_507_72,
            0.041_555_057_407_175_6,
            0.013_444_280_632_031_1,
            -0.118_362_392_231_018,
            1.015_174_994_391_21,
        ];
        let enc = |c: f64| c.signum() * c.abs().powf(256.0 / 563.0);
        let lin = mat3_mul(M, xyz.map(f64::from));
        [enc(lin[0]) as f32, enc(lin[1]) as f32, enc(lin[2]) as f32]
    }

    fn a98_rgb_to_xyz65(rgb: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            0.576_669_042_910_131,
            0.185_558_237_906_546,
            0.188_228_646_234_995,
            0.297_344_975_250_536,
            0.627_363_566_255_466,
            0.075_291_458_493_997_9,
            0.027_031_361_386_412_3,
            0.070_688_852_535_827_2,
            0.991_337_536_837_639,
        ];
        let dec = |c: f64| c.signum() * c.abs().powf(563.0 / 256.0);
        let lin = [
            dec(f64::from(rgb[0])),
            dec(f64::from(rgb[1])),
            dec(f64::from(rgb[2])),
        ];
        let xyz = mat3_mul(M, lin);
        [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32]
    }

    fn xyz50_to_prophoto_rgb(xyz: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            1.345_798_973_102_83,
            -0.255_580_100_079_975,
            -0.051_106_285_067_534,
            -0.544_622_493_902_835,
            1.508_232_741_313_28,
            0.020_536_032_391_479_7,
            0.0,
            0.0,
            1.211_967_545_638_95,
        ];
        let enc = |c: f64| {
            let a = c.abs();
            if a < 1.0 / 512.0 {
                16.0 * c
            } else {
                c.signum() * a.powf(1.0 / 1.8)
            }
        };
        let lin = mat3_mul(M, xyz.map(f64::from));
        [enc(lin[0]) as f32, enc(lin[1]) as f32, enc(lin[2]) as f32]
    }

    fn prophoto_rgb_to_xyz50(rgb: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            0.797_760_489_672_303,
            0.135_185_837_175_74,
            0.031_349_349_581_524_8,
            0.288_071_128_229_293,
            0.711_843_217_810_101,
            8.565_396_060_525_9e-5,
            0.0,
            0.0,
            0.825_104_602_510_46,
        ];
        let dec = |c: f64| {
            let a = c.abs();
            if a <= 16.0 / 512.0 {
                c / 16.0
            } else {
                c.signum() * a.powf(1.8)
            }
        };
        let lin = [
            dec(f64::from(rgb[0])),
            dec(f64::from(rgb[1])),
            dec(f64::from(rgb[2])),
        ];
        let xyz = mat3_mul(M, lin);
        [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32]
    }

    fn xyz65_to_rec2020(xyz: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            1.716_651_187_971_27,
            -0.355_670_783_776_392,
            -0.253_366_281_373_66,
            -0.666_684_351_832_489,
            1.616_481_236_634_94,
            0.015_768_545_813_911_1,
            0.017_639_857_445_310_8,
            -0.042_770_613_257_808_5,
            0.942_103_121_235_474,
        ];
        const ALPHA: f64 = 1.099_296_826_809_44;
        const BETA: f64 = 0.018_053_968_510_807;
        let enc = |c: f64| {
            let a = c.abs();
            if a >= BETA {
                c.signum() * (ALPHA * a.powf(0.45) - (ALPHA - 1.0))
            } else {
                4.5 * c
            }
        };
        let lin = mat3_mul(M, xyz.map(f64::from));
        [enc(lin[0]) as f32, enc(lin[1]) as f32, enc(lin[2]) as f32]
    }

    fn rec2020_to_xyz65(rgb: [f32; 3]) -> [f32; 3] {
        const M: [f64; 9] = [
            0.636_958_048_301_291,
            0.144_616_903_586_208,
            0.168_880_975_164_172,
            0.262_700_212_011_267,
            0.677_998_071_518_871,
            0.059_301_716_469_862,
            0.0,
            0.028_072_693_049_087_4,
            1.060_985_057_710_79,
        ];
        const ALPHA: f64 = 1.099_296_826_809_44;
        const BETA: f64 = 0.018_053_968_510_807;
        let dec = |c: f64| {
            let a = c.abs();
            if a < BETA * 4.5 {
                c / 4.5
            } else {
                c.signum() * ((a + ALPHA - 1.0) / ALPHA).powf(1.0 / 0.45)
            }
        };
        let lin = [
            dec(f64::from(rgb[0])),
            dec(f64::from(rgb[1])),
            dec(f64::from(rgb[2])),
        ];
        let xyz = mat3_mul(M, lin);
        [xyz[0] as f32, xyz[1] as f32, xyz[2] as f32]
    }

    fn split_top_once(s: &str, sep: char) -> (&str, Option<&str>) {
        let mut depth = 0i32;
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c if c == sep && depth == 0 => {
                    return (&s[..i], Some(&s[i + c.len_utf8()..]));
                }
                _ => {}
            }
        }
        (s, None)
    }

    struct RelExpr<'a> {
        s: &'a str,
        pos: usize,
        vars: &'a [(&'a str, f32)],
        pct_ref: f32,
        is_hue: bool,
    }

    impl<'a> RelExpr<'a> {
        fn skip_ws(&mut self) {
            while let Some(c) = self.s[self.pos..].chars().next() {
                if c.is_whitespace() {
                    self.pos += c.len_utf8();
                } else {
                    break;
                }
            }
        }

        fn peek(&self) -> Option<char> {
            self.s[self.pos..].chars().next()
        }

        fn parse_add(&mut self) -> Option<f32> {
            let mut left = self.parse_mul()?;
            loop {
                self.skip_ws();
                let op = match self.peek() {
                    Some('+') => '+',
                    Some('-') => '-',
                    _ => break,
                };
                self.pos += 1;
                let right = self.parse_mul()?;
                left = if op == '+' {
                    left + right
                } else {
                    left - right
                };
            }
            left.is_finite().then_some(left)
        }

        fn parse_mul(&mut self) -> Option<f32> {
            let mut left = self.parse_unary()?;
            loop {
                self.skip_ws();
                let op = match self.peek() {
                    Some('*') => '*',
                    Some('/') => '/',
                    _ => break,
                };
                self.pos += 1;
                let right = self.parse_unary()?;
                left = if op == '*' {
                    left * right
                } else if right.abs() > 1e-12 {
                    left / right
                } else {
                    return None;
                };
            }
            left.is_finite().then_some(left)
        }

        fn parse_unary(&mut self) -> Option<f32> {
            let mut minus = false;
            loop {
                self.skip_ws();
                match self.peek() {
                    Some('+') => {}
                    Some('-') => minus = !minus,
                    _ => break,
                }
                self.pos += 1;
            }
            self.parse_atom().map(|v| if minus { -v } else { v })
        }

        fn parse_atom(&mut self) -> Option<f32> {
            self.skip_ws();
            if self.peek() == Some('(') {
                self.pos += 1;
                let v = self.parse_add()?;
                self.skip_ws();
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                return Some(v);
            }
            let start = self.pos;
            let rest = &self.s[start..];
            if rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
                while self.s[self.pos..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    self.pos += 1;
                }
                let ident = &self.s[start..self.pos];
                self.skip_ws();
                if self.peek() == Some('(') {
                    let end = matching_paren(self.s, self.pos)?;
                    let inner = &self.s[self.pos + 1..end];
                    self.pos = end + 1;
                    if ident.eq_ignore_ascii_case("calc") {
                        return eval_rel_expr(inner, self.vars, self.pct_ref, self.is_hue);
                    }
                    if ident.eq_ignore_ascii_case("min") || ident.eq_ignore_ascii_case("max") {
                        let is_min = ident.eq_ignore_ascii_case("min");
                        let mut acc: Option<f32> = None;
                        for part in split_top_iter(inner, ',') {
                            let val = eval_rel_expr(part, self.vars, self.pct_ref, self.is_hue)?;
                            acc = Some(match acc {
                                Some(cur) if is_min => cur.min(val),
                                Some(cur) => cur.max(val),
                                None => val,
                            });
                        }
                        return acc;
                    }
                    if ident.eq_ignore_ascii_case("clamp") {
                        let mut parts = split_top_iter(inner, ',');
                        let lo =
                            eval_rel_expr(parts.next()?, self.vars, self.pct_ref, self.is_hue)?;
                        let mid =
                            eval_rel_expr(parts.next()?, self.vars, self.pct_ref, self.is_hue)?;
                        let hi =
                            eval_rel_expr(parts.next()?, self.vars, self.pct_ref, self.is_hue)?;
                        if parts.next().is_some() {
                            return None;
                        }
                        // As in CSS the lower end wins when the two cross.
                        return Some(mid.min(hi).max(lo));
                    }
                    return None;
                }
                if ident.eq_ignore_ascii_case("none") {
                    return Some(0.0);
                }
                return self
                    .vars
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(ident))
                    .map(|(_, v)| *v);
            }
            // Number with optional `%` or angle unit (`deg`, `grad`, `rad`, `turn`).
            while self.s[self.pos..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '.')
            {
                self.pos += 1;
            }
            if self.s[self.pos..].starts_with(['e', 'E']) {
                let save = self.pos;
                self.pos += 1;
                if self.s[self.pos..].starts_with(['+', '-']) {
                    self.pos += 1;
                }
                let exp_start = self.pos;
                while self.s[self.pos..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                {
                    self.pos += 1;
                }
                if self.pos == exp_start {
                    self.pos = save;
                }
            }
            let num_str = &self.s[start..self.pos];
            if !is_valid_css_number(num_str) {
                return None;
            }
            let n: f32 = num_str.parse().ok()?;
            if self.peek() == Some('%') {
                self.pos += 1;
                return Some(n / 100.0 * self.pct_ref);
            }
            let unit_start = self.pos;
            while self.s[self.pos..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            {
                self.pos += 1;
            }
            let unit = &self.s[unit_start..self.pos];
            if unit.is_empty() {
                return Some(n);
            }
            if self.is_hue
                || unit.eq_ignore_ascii_case("deg")
                || unit.eq_ignore_ascii_case("grad")
                || unit.eq_ignore_ascii_case("rad")
                || unit.eq_ignore_ascii_case("turn")
            {
                let scale = if unit.eq_ignore_ascii_case("deg") {
                    1.0
                } else if unit.eq_ignore_ascii_case("grad") {
                    0.9
                } else if unit.eq_ignore_ascii_case("rad") {
                    180.0 / std::f32::consts::PI
                } else if unit.eq_ignore_ascii_case("turn") {
                    360.0
                } else {
                    return None;
                };
                return Some(n * scale);
            }
            None
        }
    }

    fn eval_rel_expr(expr: &str, vars: &[(&str, f32)], pct_ref: f32, is_hue: bool) -> Option<f32> {
        if too_deep(expr) {
            return None;
        }
        let mut p = RelExpr {
            s: expr.trim(),
            pos: 0,
            vars,
            pct_ref,
            is_hue,
        };
        let v = p.parse_add()?;
        p.skip_ws();
        (p.pos == p.s.len() && v.is_finite()).then_some(v)
    }

    /// Parses CSS `clip-path: inset(top [right [bottom [left]]] [round <radius>])`
    /// into an inset clip rectangle and optional rounded corner radii.
    pub fn parse_clip_path_inset(
        raw: &str,
        rect: egui::Rect,
        font: f32,
        viewport: [f32; 2],
    ) -> Option<(egui::Rect, Option<egui::CornerRadius>)> {
        let v = strip_important(raw);
        let args = func_ci(v, "inset")?.trim();
        if args.is_empty() {
            return None;
        }
        let mut lengths: Vec<&str> = Vec::new();
        let mut round_parts: Vec<&str> = Vec::new();
        let mut in_round = false;
        for tok in words_iter(args) {
            if tok.eq_ignore_ascii_case("round") {
                in_round = true;
                continue;
            }
            if in_round {
                round_parts.push(tok);
            } else {
                lengths.push(tok);
            }
        }
        if lengths.is_empty() || lengths.len() > 4 {
            return None;
        }
        let dim = |tok: &str, of: f32| length(tok, font, of, viewport).filter(|n| n.is_finite());
        let (t, r, b, l) = match lengths.as_slice() {
            [a] => {
                let v = dim(a, rect.height())?;
                let h = dim(a, rect.width())?;
                (v, h, v, h)
            }
            [vert, horiz] => {
                let v = dim(vert, rect.height())?;
                let h = dim(horiz, rect.width())?;
                (v, h, v, h)
            }
            [top, horiz, bottom] => (
                dim(top, rect.height())?,
                dim(horiz, rect.width())?,
                dim(bottom, rect.height())?,
                dim(horiz, rect.width())?,
            ),
            [top, right, bottom, left] => (
                dim(top, rect.height())?,
                dim(right, rect.width())?,
                dim(bottom, rect.height())?,
                dim(left, rect.width())?,
            ),
            _ => return None,
        };
        let min_x = rect.min.x + l;
        let max_x = rect.max.x - r;
        let min_y = rect.min.y + t;
        let max_y = rect.max.y - b;
        let clipped = if min_x >= max_x || min_y >= max_y {
            egui::Rect::NOTHING
        } else {
            egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
        };
        let corners = if round_parts.is_empty() {
            None
        } else {
            let ref_side = clipped.width().min(clipped.height()).max(0.0);
            let mut vals = Vec::new();
            for part in round_parts {
                if part == "/" {
                    break;
                }
                if let Some(n) = length(part, font, ref_side, viewport).filter(|n| n.is_finite()) {
                    vals.push(n.max(0.0).round().clamp(0.0, 255.0) as u8);
                }
            }
            match vals.as_slice() {
                [a] => Some(egui::CornerRadius::same(*a)),
                [tl_br, tr_bl] => Some(egui::CornerRadius {
                    nw: *tl_br,
                    ne: *tr_bl,
                    se: *tl_br,
                    sw: *tr_bl,
                }),
                [tl, tr_bl, br] => Some(egui::CornerRadius {
                    nw: *tl,
                    ne: *tr_bl,
                    se: *br,
                    sw: *tr_bl,
                }),
                [tl, tr, br, bl, ..] => Some(egui::CornerRadius {
                    nw: *tl,
                    ne: *tr,
                    se: *br,
                    sw: *bl,
                }),
                _ => None,
            }
        };
        Some((clipped, corners))
    }

    fn named(v: &str) -> Option<Color32> {
        let rgb = |r, g, b| Some(Color32::from_rgb(r, g, b));
        match v {
            "transparent" | "none" | "unset" | "initial" => Some(Color32::TRANSPARENT),
            "black" => rgb(0, 0, 0),
            "white" => rgb(255, 255, 255),
            "red" => rgb(255, 0, 0),
            "green" => rgb(0, 128, 0),
            "lime" => rgb(0, 255, 0),
            "blue" => rgb(0, 0, 255),
            "yellow" => rgb(255, 255, 0),
            "cyan" | "aqua" => rgb(0, 255, 255),
            "magenta" | "fuchsia" => rgb(255, 0, 255),
            "gray" | "grey" => rgb(128, 128, 128),
            "darkgray" | "darkgrey" => rgb(169, 169, 169),
            "lightgray" | "lightgrey" => rgb(211, 211, 211),
            "silver" => rgb(192, 192, 192),
            "maroon" => rgb(128, 0, 0),
            "olive" => rgb(128, 128, 0),
            "purple" => rgb(128, 0, 128),
            "teal" => rgb(0, 128, 128),
            "navy" => rgb(0, 0, 128),
            "orange" => rgb(255, 165, 0),
            "gold" => rgb(255, 215, 0),
            "pink" => rgb(255, 192, 203),
            "hotpink" => rgb(255, 105, 180),
            "violet" => rgb(238, 130, 238),
            "indigo" => rgb(75, 0, 130),
            "crimson" => rgb(220, 20, 60),
            "tomato" => rgb(255, 99, 71),
            "coral" => rgb(255, 127, 80),
            "salmon" => rgb(250, 128, 114),
            "brown" => rgb(165, 42, 42),
            "skyblue" => rgb(135, 206, 235),
            "deepskyblue" => rgb(0, 191, 255),
            "dodgerblue" => rgb(30, 144, 255),
            "royalblue" => rgb(65, 105, 225),
            "steelblue" => rgb(70, 130, 180),
            "turquoise" => rgb(64, 224, 208),
            "limegreen" => rgb(50, 205, 50),
            "seagreen" => rgb(46, 139, 87),
            "whitesmoke" => rgb(245, 245, 245),
            "gainsboro" => rgb(220, 220, 220),
            "dimgray" | "dimgrey" => rgb(105, 105, 105),
            "slategray" | "slategrey" => rgb(112, 128, 144),
            "rebeccapurple" => rgb(102, 51, 153),
            _ => None,
        }
    }

    const GRADIENT_FUNCS: &[&str] = &[
        "linear-gradient",
        "radial-gradient",
        "conic-gradient",
        "repeating-linear-gradient",
        "repeating-radial-gradient",
        "repeating-conic-gradient",
        "-webkit-linear-gradient",
        "-webkit-radial-gradient",
        "-webkit-repeating-linear-gradient",
        "-webkit-repeating-radial-gradient",
    ];

    /// The colours of a `background`/`background-image` value, in order
    /// (gradient stops or a plain colour).
    pub fn colors_in(value: &str) -> Vec<Color32> {
        let mut out = Vec::new();
        for layer in split_top_iter(value, ',') {
            let layer = layer.trim();
            let inner = GRADIENT_FUNCS.iter().find_map(|f| func_ci(layer, f));
            match inner {
                Some(inner) => {
                    for stop in split_top_iter(inner, ',') {
                        if let Some(c) = words_iter(stop.trim()).next().and_then(color) {
                            out.push(c);
                        }
                    }
                }
                None => {
                    for w in words_iter(layer) {
                        if let Some(c) = color(w) {
                            out.push(c);
                        }
                    }
                }
            }
        }
        out
    }

    /// The first colour of a `background`/`background-image` value, without
    /// allocating a `Vec`.
    pub(crate) fn first_color_in(value: &str) -> Option<Color32> {
        for layer in split_top_iter(value, ',') {
            let layer = layer.trim();
            let inner = GRADIENT_FUNCS.iter().find_map(|f| func_ci(layer, f));
            match inner {
                Some(inner) => {
                    for stop in split_top_iter(inner, ',') {
                        if let Some(c) = words_iter(stop.trim()).next().and_then(color) {
                            return Some(c);
                        }
                    }
                }
                None => {
                    for w in words_iter(layer) {
                        if let Some(c) = color(w) {
                            return Some(c);
                        }
                    }
                }
            }
        }
        None
    }

    /// A length in points: `px`, `em` (of `font`), `rem` (TIDAL's root
    /// font, 14: `html { font-size: calc(var(--baseFontSize) * 1px) }` with
    /// `:root { --baseFontSize: 14 }`, measured in TIDAL 2.46.0), `%` (of
    /// `reference`), `vw`/`vh` and their `s`/`l`/`d` forms (of `viewport`),
    /// plain numbers and simple
    /// `calc(a ± b)`. `auto` and unknown units give `None`.
    pub fn length(value: &str, font: f32, reference: f32, viewport: [f32; 2]) -> Option<f32> {
        /// TIDAL's root font size in points, what `1rem` is.
        const ROOT_FONT: f32 = 14.0;
        let v = strip_important(value);
        if ["calc(", "min(", "max(", "clamp("]
            .iter()
            .any(|f| starts_with_ignore_ascii_case(v, f))
        {
            if too_deep(v) {
                return None;
            }
            let mut m = Math {
                s: v.as_bytes(),
                i: 0,
                font,
                reference,
                viewport,
            };
            let n = m.expr()?;
            m.ws();
            return (m.i == m.s.len()).then_some(n);
        }
        // The small, large and dynamic viewport units are the window's
        // own (`100svh`, Lunallena's `#main`): a desktop window has no
        // browser bars that come and go. Before `vh`/`vw`, which they end
        // in.
        let units: [(&str, f32); 15] = [
            ("vmax", viewport[0].max(viewport[1]) / 100.0),
            ("vmin", viewport[0].min(viewport[1]) / 100.0),
            ("svh", viewport[1] / 100.0),
            ("lvh", viewport[1] / 100.0),
            ("dvh", viewport[1] / 100.0),
            ("svw", viewport[0] / 100.0),
            ("lvw", viewport[0] / 100.0),
            ("dvw", viewport[0] / 100.0),
            ("px", 1.0),
            ("rem", ROOT_FONT),
            ("em", font),
            ("%", reference / 100.0),
            ("vw", viewport[0] / 100.0),
            ("vh", viewport[1] / 100.0),
            ("pt", 4.0 / 3.0),
        ];
        for (unit, scale) in units {
            if let Some(n) = strip_suffix_ignore_ascii_case(v, unit) {
                return n.trim().parse::<f32>().ok().map(|n| n * scale);
            }
        }
        v.parse::<f32>().ok()
    }

    /// CSS math (`calc()`, `min()`, `max()`, `clamp()`, nested, with `+ -
    /// * /` and parentheses) over lengths in points.
    struct Math<'a> {
        s: &'a [u8],
        i: usize,
        font: f32,
        reference: f32,
        viewport: [f32; 2],
    }

    impl Math<'_> {
        fn ws(&mut self) {
            while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
                self.i += 1;
            }
        }
        fn eat(&mut self, c: u8) -> bool {
            self.ws();
            if self.s.get(self.i) == Some(&c) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn expr(&mut self) -> Option<f32> {
            let mut v = self.term()?;
            loop {
                // `+`/`-` between terms need whitespace in CSS; a sign
                // glued to a number belongs to it.
                let at = self.i;
                self.ws();
                let spaced = self.i > at;
                match self.s.get(self.i) {
                    Some(b'+') if spaced => {
                        self.i += 1;
                        v += self.term()?;
                    }
                    Some(b'-') if spaced => {
                        self.i += 1;
                        v -= self.term()?;
                    }
                    _ => return Some(v),
                }
            }
        }
        fn term(&mut self) -> Option<f32> {
            let mut v = self.factor()?;
            loop {
                let at = self.i;
                if self.eat(b'*') {
                    v *= self.factor()?;
                } else if self.eat(b'/') {
                    let d = self.factor()?;
                    if d == 0.0 {
                        return None;
                    }
                    v /= d;
                } else {
                    // Leave the whitespace for `expr` to see.
                    self.i = at;
                    return Some(v);
                }
            }
        }
        fn args(&mut self) -> Option<Vec<f32>> {
            let mut out = vec![self.expr()?];
            while self.eat(b',') {
                out.push(self.expr()?);
            }
            self.eat(b')').then_some(out)
        }
        fn factor(&mut self) -> Option<f32> {
            self.ws();
            if self.eat(b'(') {
                let v = self.expr()?;
                return self.eat(b')').then_some(v);
            }
            let start = self.i;
            while self.s.get(self.i).is_some_and(|c| {
                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'%' | b'-' | b'+')
            }) {
                // A sign only starts a token.
                if matches!(self.s[self.i], b'-' | b'+') && self.i > start {
                    break;
                }
                self.i += 1;
            }
            let word = std::str::from_utf8(&self.s[start..self.i]).ok()?;
            if self.s.get(self.i) == Some(&b'(') {
                self.i += 1;
                let a = self.args()?;
                if word.eq_ignore_ascii_case("calc") && a.len() == 1 {
                    return Some(a[0]);
                } else if word.eq_ignore_ascii_case("min") {
                    return a.into_iter().reduce(f32::min);
                } else if word.eq_ignore_ascii_case("max") {
                    return a.into_iter().reduce(f32::max);
                } else if word.eq_ignore_ascii_case("clamp") && a.len() == 3 {
                    return Some(a[1].min(a[2]).max(a[0]));
                } else {
                    return None;
                }
            }
            if word.is_empty() {
                return None;
            }
            length(word, self.font, self.reference, self.viewport)
        }
    }

    /// `padding`/`margin` shorthand: [top, right, bottom, left].
    pub fn sides(value: &str, font: f32) -> [f32; 4] {
        let mut l = [0.0f32; 4];
        let mut count = 0usize;
        for w in words_iter(strip_important(value)) {
            l[count] = length(w, font, 0.0, [0.0, 0.0]).unwrap_or(0.0);
            count += 1;
            if count == 4 {
                break;
            }
        }
        match count {
            1 => [l[0]; 4],
            2 => [l[0], l[1], l[0], l[1]],
            3 => [l[0], l[1], l[2], l[1]],
            4 => l,
            _ => [0.0; 4],
        }
    }

    /// `border` (or `outline`) shorthand: width and colour. As in a
    /// browser, a border without a style keyword (`border: 1px #fff`, or a
    /// value left empty by variables nothing defines) draws nothing.
    pub fn border(value: &str) -> Option<(f32, Color32)> {
        let v = strip_important(value);
        if v.eq_ignore_ascii_case("none") || v == "0" || v.eq_ignore_ascii_case("unset") {
            return None;
        }
        let mut width = 3.0;
        let mut colour = None;
        let mut styled = false;
        for w in words_iter(v) {
            // `em` of TIDAL's 14-point text, as on its boxes.
            if let Some(px) = border_length(w, 14.0, [0.0, 0.0]) {
                width = px;
            } else if let Some(c) = color(w) {
                colour = Some(c);
            } else if w.eq_ignore_ascii_case("none") || w.eq_ignore_ascii_case("hidden") {
                return None;
            } else if w.eq_ignore_ascii_case("solid")
                || w.eq_ignore_ascii_case("dashed")
                || w.eq_ignore_ascii_case("dotted")
                || w.eq_ignore_ascii_case("double")
                || w.eq_ignore_ascii_case("groove")
                || w.eq_ignore_ascii_case("ridge")
                || w.eq_ignore_ascii_case("inset")
                || w.eq_ignore_ascii_case("outset")
            {
                styled = true;
            } else if w.eq_ignore_ascii_case("thin") {
                width = 1.0;
            } else if w.eq_ignore_ascii_case("medium") {
                width = 3.0;
            } else if w.eq_ignore_ascii_case("thick") {
                width = 5.0;
            }
        }
        styled.then(|| (width, colour.unwrap_or(Color32::GRAY)))
    }

    /// `font-weight` as a number.
    pub fn weight(value: &str) -> u16 {
        let v = strip_important(value);
        if v.eq_ignore_ascii_case("bold") || v.eq_ignore_ascii_case("bolder") {
            700
        } else if v.eq_ignore_ascii_case("normal") || v.eq_ignore_ascii_case("lighter") {
            400
        } else {
            v.parse().unwrap_or(400)
        }
    }

    /// `opacity` 0..=1.
    pub fn opacity(value: &str) -> Option<f32> {
        let v = strip_important(value).trim();
        // `calc(.2 * 0.4)` (betterFullscreen's glows, a setting times a
        // factor): worked out as CSS does, a percentage of 1.
        if ["calc(", "min(", "max(", "clamp("]
            .iter()
            .any(|f| starts_with_ignore_ascii_case(v, f))
        {
            return length(v, 0.0, 1.0, [0.0, 0.0]).map(|o| o.clamp(0.0, 1.0));
        }
        match v.strip_suffix('%') {
            Some(p) => p.parse::<f32>().ok().map(|p| p / 100.0),
            None => v.parse::<f32>().ok(),
        }
        .map(|o| o.clamp(0.0, 1.0))
    }

    /// The first family of a `font-family` list, unquoted.
    /// Every family named in a `font-family` value, generic ones left out.
    pub fn families(value: &str) -> Vec<String> {
        split_top(strip_important(value), ',')
            .into_iter()
            .map(|f| {
                f.trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .trim()
                    .to_string()
            })
            .filter(|f| {
                !f.is_empty()
                    && !matches!(
                        f.to_ascii_lowercase().as_str(),
                        "serif"
                            | "sans-serif"
                            | "monospace"
                            | "cursive"
                            | "fantasy"
                            | "system-ui"
                            | "ui-sans-serif"
                            | "ui-serif"
                            | "ui-monospace"
                            | "ui-rounded"
                            | "emoji"
                            | "math"
                            | "inherit"
                            | "initial"
                            | "unset"
                            | "-apple-system"
                            | "blinkmacsystemfont"
                    )
            })
            .collect()
    }

    /// One entry of a `font-family` list, in order: a family by name, or one
    /// of the generic families a browser always has a face for (`monospace`,
    /// `serif`, `cursive`, `fantasy`, `system-ui`). Other generic words
    /// (`sans-serif`, ...) are left out: the app's own face stands for them.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Family {
        Named(String),
        Generic(Generic),
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Generic {
        Monospace,
        Serif,
        Cursive,
        Fantasy,
        /// The system's interface face (Segoe UI on Windows), as Chromium
        /// draws `system-ui` (lyrics-everywhere's line).
        SystemUi,
    }

    impl Generic {
        /// The families a browser maps the generic to on the three desktop
        /// systems, in the order it would find them (Chromium's Windows
        /// defaults first).
        pub fn candidates(self) -> &'static [&'static str] {
            match self {
                Self::Monospace => &[
                    "Consolas",
                    "Cascadia Mono",
                    "Menlo",
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "Courier New",
                ],
                Self::Serif => &[
                    "Times New Roman",
                    "Times",
                    "Liberation Serif",
                    "DejaVu Serif",
                    "Georgia",
                ],
                Self::Cursive => &["Comic Sans MS", "Apple Chancery", "Z003"],
                Self::Fantasy => &["Impact", "Papyrus"],
                Self::SystemUi => &[
                    "Segoe UI",
                    "SF Pro Text",
                    "Helvetica Neue",
                    "Cantarell",
                    "Ubuntu",
                    "Noto Sans",
                    "DejaVu Sans",
                ],
            }
        }
    }

    /// The families of a `font-family` value in order, named and generic.
    pub fn family_list(value: &str) -> Vec<Family> {
        split_top(strip_important(value), ',')
            .into_iter()
            .filter_map(|entry| {
                let entry = entry.trim();
                let quoted = entry.starts_with(['"', '\'']);
                let name = entry.trim_matches(|c| c == '"' || c == '\'').trim();
                if name.is_empty() {
                    return None;
                }
                let generic = match name.to_ascii_lowercase().as_str() {
                    "monospace" | "ui-monospace" if !quoted => Some(Generic::Monospace),
                    "serif" | "ui-serif" if !quoted => Some(Generic::Serif),
                    "cursive" if !quoted => Some(Generic::Cursive),
                    "fantasy" if !quoted => Some(Generic::Fantasy),
                    "system-ui" if !quoted => Some(Generic::SystemUi),
                    // Chromium's other names for it, on macOS only.
                    "-apple-system" | "blinkmacsystemfont"
                        if !quoted && cfg!(target_os = "macos") =>
                    {
                        Some(Generic::SystemUi)
                    }
                    _ => None,
                };
                match generic {
                    Some(g) => Some(Family::Generic(g)),
                    None if families(name).is_empty() => None,
                    None => Some(Family::Named(name.to_string())),
                }
            })
            .collect()
    }

    pub fn first_family(value: &str) -> Option<String> {
        let first = split_top(strip_important(value), ',').into_iter().next()?;
        let name = first.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        (!name.is_empty()).then(|| name.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn colours_parse() {
            assert_eq!(color("#f00"), Some(Color32::from_rgb(255, 0, 0)));
            assert_eq!(
                color("#00ff0080"),
                Some(Color32::from_rgba_unmultiplied(0, 255, 0, 128))
            );
            assert_eq!(color("rgb(1, 2, 3)"), Some(Color32::from_rgb(1, 2, 3)));
            assert_eq!(
                color("rgba(255,255,255,.5) !important"),
                Some(Color32::from_rgba_unmultiplied(255, 255, 255, 128))
            );
            assert_eq!(
                color("rgb(10 20 30 / 50%)"),
                Some(Color32::from_rgba_unmultiplied(10, 20, 30, 128))
            );
            assert_eq!(
                color("hsl(0, 100%, 50%)"),
                Some(Color32::from_rgb(255, 0, 0))
            );
            assert_eq!(
                color("hsl(120deg 100% 25%)"),
                Some(Color32::from_rgb(0, 128, 0))
            );
            assert_eq!(color("Transparent"), Some(Color32::TRANSPARENT));
            assert_eq!(color("hotpink"), Some(Color32::from_rgb(255, 105, 180)));
            assert_eq!(color("nonsense"), None);
            assert_eq!(color("currentColor"), None);
        }

        #[test]
        fn a_clamp_whose_ends_cross_gives_the_lower_one() {
            assert_eq!(
                color("rgb(from red clamp(200, r, 10) 0 0)"),
                Some(Color32::from_rgb(200, 0, 0))
            );
        }

        #[test]
        fn vars_and_color_mix_resolve() {
            let mut vars = BTreeMap::new();
            vars.insert("--wave-color-solid-base-brighter".into(), "#202020".into());
            vars.insert("--cover-DarkVibrant".into(), "10, 20, 30".into());
            let mixed = resolve_vars(
                "color-mix(in srgb, var(--wave-color-solid-base-brighter), transparent 70%)",
                &vars,
            );
            assert_eq!(
                color(&mixed),
                Some(Color32::from_rgba_unmultiplied(32, 32, 32, 77))
            );
            let rgb = resolve_vars(
                "rgb(var(--cover-DarkVibrant), var(--cover-opacity, 0.5))",
                &vars,
            );
            assert_eq!(rgb, "rgb(10, 20, 30, 0.5)");
            assert_eq!(
                color(&rgb),
                Some(Color32::from_rgba_unmultiplied(10, 20, 30, 128))
            );
            assert_eq!(resolve_vars("var(--missing, red)", &vars), "red");
            assert_eq!(resolve_vars("var(--missing)", &vars), "");
        }

        /// Within one step per channel of `want` (float rounding).
        #[track_caller]
        fn near(got: Option<Color32>, want: [u8; 4]) {
            let got = got.expect("a colour").to_srgba_unmultiplied();
            assert!(
                got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1),
                "{got:?} is not {want:?}"
            );
        }

        /// Every colour CSS names draws as Chromium draws it, not only the
        /// few the parser listed (`deeppink` was dropped).
        #[test]
        fn all_named_colours_parse() {
            near(color("deeppink"), [255, 20, 147, 255]);
            near(color("DarkSlateGray"), [47, 79, 79, 255]);
            near(color("lavender"), [230, 230, 250, 255]);
            near(color("mediumseagreen"), [60, 179, 113, 255]);
            // Words that only look like hex or other syntaxes stay unknown.
            assert_eq!(color("fade"), None);
            assert_eq!(color("solid"), None);
            assert_eq!(color("hsv(0, 100%, 100%)"), None);
        }

        /// CSS Color 4's functions beyond rgb() and hsl(), with values
        /// worked from the specification's conversions.
        #[test]
        fn css_colour_4_functions_parse() {
            near(color("hwb(120 0% 50%)"), [0, 128, 0, 255]);
            near(color("lab(54.29% 80.8 69.89)"), [255, 0, 0, 255]);
            near(color("lab(50 40 -30)"), [165, 91, 171, 255]);
            near(color("lch(60 50 300)"), [157, 131, 222, 255]);
            near(color("oklab(0.6 0.1 -0.1)"), [159, 99, 186, 255]);
            near(color("oklch(70% 0.15 200 / 50%)"), [0, 185, 195, 128]);
            near(color("color(srgb 1 0.5 0)"), [255, 128, 0, 255]);
            // Relative colours as far as the crate reads them: channel
            // names and plain numbers (not yet a percentage literal).
            near(color("rgb(from red r g b / 0.5)"), [255, 0, 0, 128]);
            near(color("hsl(from #00f h s 25)"), [0, 0, 128, 255]);
        }

        /// `color-mix()` mixes in the space it names, and percentages that
        /// add up to less than 100% make it see-through.
        #[test]
        fn color_mix_mixes_in_its_space() {
            near(color("color-mix(in oklab, red, blue)"), [140, 83, 162, 255]);
            near(
                color("color-mix(in srgb-linear, red, blue)"),
                [188, 0, 188, 255],
            );
            near(
                color("color-mix(in oklch, oklch(0.7 0.1 350), oklch(0.7 0.1 30))"),
                [212, 132, 144, 255],
            );
            near(
                color("color-mix(in oklch longer hue, oklch(0.7 0.1 350), oklch(0.7 0.1 30))"),
                [67, 178, 172, 255],
            );
            near(
                color("color-mix(in hsl, hsl(350 80% 50%), hsl(30 80% 50%))"),
                [230, 60, 26, 255],
            );
            near(
                color("color-mix(in srgb, red 20%, blue 20%)"),
                [128, 0, 128, 102],
            );
            near(
                color("color-mix(in oklab, red 30%, blue 30%)"),
                [140, 83, 162, 153],
            );
        }

        /// A function ends its word at its `)`, as CSS tokenises it:
        /// Sugarcoat's label colour writes the second percentage with no
        /// space before it (`rgb(0, 0, 0)87%`).
        #[test]
        fn a_percentage_right_after_a_colour_function_still_mixes() {
            assert_eq!(
                words("rgb(0, 0, 0)87% red"),
                vec!["rgb(0, 0, 0)", "87%", "red"]
            );
            assert_eq!(
                color("color-mix(in srgb, rgb(7, 0, 39) 13% , rgb(0, 0, 0)87%)"),
                Some(Color32::from_rgb(1, 0, 5))
            );
        }

        /// The small, large and dynamic viewport units (Lunallena's `#main
        /// { height: 100svh; max-height: calc(100svh - var(--os-title-bar-
        /// height)) }`) are the window's: `100svh` read as `100s` and
        /// `vh`, no length, so the theme's height was dropped.
        #[test]
        fn small_large_and_dynamic_viewport_units_are_the_windows() {
            let vp = [1000.0, 800.0];
            for (v, n) in [
                ("100svh", 800.0),
                ("50lvh", 400.0),
                ("10dvh", 80.0),
                ("100svw", 1000.0),
                ("50lvw", 500.0),
                ("10dvw", 100.0),
            ] {
                assert_eq!(length(v, 14.0, 0.0, vp), Some(n), "{v}");
            }
            assert_eq!(length("calc(100svh - 30px)", 14.0, 0.0, vp), Some(770.0));
        }

        #[test]
        fn lengths_parse() {
            let vp = [1000.0, 800.0];
            assert_eq!(length("12px", 14.0, 0.0, vp), Some(12.0));
            assert_eq!(length("2em", 14.0, 0.0, vp), Some(28.0));
            assert_eq!(length("1.5rem", 14.0, 0.0, vp), Some(21.0));
            assert_eq!(length("50%", 14.0, 200.0, vp), Some(100.0));
            assert_eq!(length("10vh", 14.0, 0.0, vp), Some(80.0));
            assert_eq!(length("calc(100vh - 126px)", 14.0, 0.0, vp), Some(674.0));
            // betterFullscreen's sizes.
            assert_eq!(
                length(
                    "calc(\n    clamp(1.5rem, 5vw, 3rem) * 1\n  )",
                    14.0,
                    0.0,
                    vp
                ),
                Some(42.0)
            );
            assert_eq!(length("clamp(1rem, 1vw, 3rem)", 14.0, 0.0, vp), Some(14.0));
            assert_eq!(length("min(90%, 80px)", 14.0, 200.0, vp), Some(80.0));
            assert_eq!(length("max(10px, 2em)", 14.0, 0.0, vp), Some(28.0));
            assert_eq!(
                length("calc((100% - 20px) / 2)", 14.0, 200.0, vp),
                Some(90.0)
            );
            assert_eq!(length("calc(-1 * 4px)", 14.0, 0.0, vp), Some(-4.0));
            assert_eq!(length("calc(10px + auto)", 14.0, 0.0, vp), None);
            assert_eq!(length("auto", 14.0, 0.0, vp), None);
            assert_eq!(length("0", 14.0, 0.0, vp), Some(0.0));
            assert_eq!(sides("4px 8px", 14.0), [4.0, 8.0, 4.0, 8.0]);
            assert_eq!(sides("1px 2px 3px", 14.0), [1.0, 2.0, 3.0, 2.0]);
            assert_eq!(border("2px solid #fff"), Some((2.0, Color32::WHITE)));
            assert_eq!(border("none"), None);
            assert_eq!(weight("bold"), 700);
            assert_eq!(opacity("0.4"), Some(0.4));
            assert_eq!(
                first_family("\"Comic Sans MS\", sans-serif"),
                Some("Comic Sans MS".into())
            );
        }

        /// An opacity worked out by `calc()` and its kin, as CSS has it:
        /// it read as none, so betterFullscreen's faint glows (`calc(.2 *
        /// var(--vibrant-color-opacity))`) covered the player in white.
        #[test]
        fn an_opacity_can_be_worked_out() {
            assert_eq!(
                opacity("calc(.2 * 0.4)").map(|o| (o * 1000.0).round()),
                Some(80.0)
            );
            assert_eq!(opacity("min(0.5, 0.3)"), Some(0.3));
            assert_eq!(opacity("clamp(0, 2, 1)"), Some(1.0));
            assert_eq!(opacity("calc(50% / 2)"), Some(0.25));
            assert_eq!(opacity("0.4"), Some(0.4));
            assert_eq!(opacity("40%"), Some(0.4));
        }

        #[test]
        fn gradient_colours_are_found() {
            let c = colors_in("linear-gradient(180deg, #000000, #142b44) fixed");
            assert_eq!(c, vec![Color32::BLACK, Color32::from_rgb(0x14, 0x2b, 0x44)]);
        }

        /// Every colour of a value or of a drawing is filled in, however many
        /// it names. Only the first eight were: a gradient of nine of TIDAL's
        /// colours was not drawn, and a plugin's icon lost its ninth part.
        #[test]
        fn a_value_may_name_many_variables() {
            let vars = BTreeMap::from([
                ("--link".into(), "var(--a)".into()),
                ("--a".into(), "#112233".into()),
            ]);
            let stops = |c: &str| format!("linear-gradient({})", [c; 40].join(", "));
            assert_eq!(resolve_vars(&stops("var(--link)"), &vars), stops("#112233"));
            assert_eq!(
                resolve_vars("var(--no, var(--nor, var(--a))) var(--no)|", &vars),
                "#112233 |"
            );
        }

        /// A variable that names itself, or two that double at each step, end.
        #[test]
        fn variables_that_never_end_do() {
            let doubled = |n: usize| format!("var(--v{n})").repeat(9);
            let mut vars: BTreeMap<String, String> = (0..12)
                .map(|n| (format!("--v{n}"), doubled(n + 1)))
                .collect();
            vars.insert("--self".into(), "x var(--self)".into());
            assert!(resolve_vars("var(--self)", &vars).starts_with("x x x"));
            assert!(resolve_vars("var(--v0)", &vars).len() < 1 << 20);
            let large = BTreeMap::from([("--p".into(), "p".repeat(1 << 20))]);
            let all = resolve_vars(&"var(--p)".repeat(500), &large);
            assert!(all.len() < 6 << 20, "{}", all.len());
        }

        #[test]
        fn resolve_vars_cow_borrows_without_var_and_fast_paths_allocate_zero() {
            let vars = BTreeMap::from([("--a".into(), "#112233".into())]);
            let borrowed = resolve_vars_cow("10px solid #fff", &vars);
            assert!(matches!(
                borrowed,
                std::borrow::Cow::Borrowed("10px solid #fff")
            ));
            let owned = resolve_vars_cow("var(--a)", &vars);
            assert!(matches!(owned, std::borrow::Cow::Owned(ref s) if s == "#112233"));

            assert_eq!(color("#FF00AA"), Some(Color32::from_rgb(255, 0, 170)));
            assert_eq!(color("RGB(1, 2, 3)"), Some(Color32::from_rgb(1, 2, 3)));
            assert_eq!(
                color("HSL(0, 100%, 50%)"),
                Some(Color32::from_rgb(255, 0, 0))
            );
            assert_eq!(length("10PX", 14.0, 0.0, [1000.0, 800.0]), Some(10.0));
            assert_eq!(
                length("CALC(10PX + 2EM)", 14.0, 0.0, [1000.0, 800.0]),
                Some(38.0)
            );
            assert_eq!(border("2PX SOLID #FFF"), Some((2.0, Color32::WHITE)));
            assert!(safe_uri("HTTPS://example.com/a.png"));
            assert!(!safe_uri("FILE:///c:/test.png"));

            #[cfg(feature = "demo")]
            {
                let before = crate::bench::thread_allocations();
                let _ = std::hint::black_box(resolve_vars_cow("rgba(10, 20, 30, 0.5)", &vars));
                let _ = std::hint::black_box(color("#112233"));
                let _ = std::hint::black_box(color("rgb(10, 20, 30)"));
                let _ = std::hint::black_box(color("rgba(10, 20, 30, 50%)"));
                let _ = std::hint::black_box(color("transparent"));
                let _ = std::hint::black_box(color("solid"));
                let _ = std::hint::black_box(length("16px", 14.0, 100.0, [1000.0, 800.0]));
                let _ = std::hint::black_box(length("50%", 14.0, 200.0, [1000.0, 800.0]));
                let _ = std::hint::black_box(border("1px solid #112233"));
                let _ = std::hint::black_box(sides("4px 8px", 14.0));
                let _ = std::hint::black_box(opacity("0.5"));
                let _ = std::hint::black_box(safe_uri("https://example.com/img.png"));
                let after = crate::bench::thread_allocations();
                assert_eq!(
                    after - before,
                    0,
                    "expected zero heap allocations on CSS fast paths"
                );
            }
        }
    }
}

/// What children inherit while drawing.
#[derive(Clone, Copy)]
struct Inherit {
    color: Color32,
    /// What the text is read against: the panel, then each plugin box's own
    /// fill over it.
    back: Color32,
    size: f32,
    weight: u16,
    italic: bool,
    /// The family an element's `font-family` named, numbered by
    /// [`plugin_dom::element_font_id`] and inherited by the text inside;
    /// `None` is the app's face.
    family: Option<u32>,
    /// `text-transform: uppercase`.
    upper: bool,
    /// SVG `fill` set by CSS on the element or an ancestor.
    fill: Option<Color32>,
    /// Inherited CSS SVG presentation properties (`fill`, `stroke`,
    /// `stroke-width`, `stroke-linecap`, `stroke-linejoin`) applied to inline
    /// `<svg>` elements that omit matching attributes.
    svg: SvgStyle,
    /// `line-height`, inherited as CSS does: a number scales each
    /// element's own font size, a length is kept. `None` is `normal` (the
    /// face's own row height).
    line_height: Option<LineHeight>,
    /// `text-shadow` layers (inherited, as in CSS), the first painted on top.
    shadow: [Option<TextShadowLayer>; 4],
    /// `filter: blur()` on the element or one round it, in points (the
    /// standard deviation): its words are drawn soft. 0 is sharp.
    blur: f32,
    /// The block round this text cuts it with "…" (`text-overflow:
    /// ellipsis`): its inline content, words in spans included.
    ellipsis: bool,
    /// `list-style-type`, inherited from the list: what a list item's
    /// marker is.
    marker: Marker,
    /// Bitmask of `SIBLING_BACKS` entries already composited into `back` by
    /// an ancestor box, preventing semi-transparent sibling layers from being
    /// applied more than once down a subtree.
    seen_backs: u64,
    /// Inherited `pointer-events: none` state (`css.js` does not inherit
    /// `pointer-events` onto descendants).
    inert: bool,
}

/// A list item's marker (`list-style-type`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Marker {
    #[default]
    Disc,
    Circle,
    Square,
    Decimal,
    None,
}

impl Marker {
    fn parse(value: &str) -> Option<Self> {
        let v = value.trim();
        Some(if v.eq_ignore_ascii_case("disc") {
            Self::Disc
        } else if v.eq_ignore_ascii_case("circle") {
            Self::Circle
        } else if v.eq_ignore_ascii_case("square") {
            Self::Square
        } else if v.eq_ignore_ascii_case("decimal")
            || v.eq_ignore_ascii_case("decimal-leading-zero")
        {
            Self::Decimal
        } else if v.eq_ignore_ascii_case("none") {
            Self::None
        } else {
            return None;
        })
    }

    /// The marker's text for the `n`-th item (from 1), as Chromium writes
    /// it before the item: a bullet, or the number and a full stop.
    fn text(self, n: usize) -> Option<String> {
        Some(match self {
            Self::Disc => "\u{2022}".into(),
            Self::Circle => "\u{25E6}".into(),
            Self::Square => "\u{25AA}".into(),
            Self::Decimal => format!("{n}."),
            Self::None => return None,
        })
    }
}

thread_local! {
    /// The items counted so far in each list being drawn, innermost last
    /// (an `<ol>`'s numbers).
    static LIST_ITEMS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LineHeight {
    Factor(f32),
    Points(f32),
}

impl LineHeight {
    /// A `line-height` value for an element whose font is `font` points:
    /// `Some(None)` for `normal`, `None` when it cannot be read.
    fn parse(value: &str, font: f32, viewport: [f32; 2]) -> Option<Option<Self>> {
        let v = value.trim().trim_end_matches("!important").trim();
        if v.eq_ignore_ascii_case("normal") {
            return Some(None);
        }
        if let Ok(f) = v.parse::<f32>() {
            return (f >= 0.0).then_some(Some(Self::Factor(f)));
        }
        let px = css::length(v, font, font, viewport)?;
        (px >= 0.0).then_some(Some(Self::Points(px)))
    }

    /// The row height for text `size` points tall.
    fn points(self, size: f32) -> f32 {
        match self {
            Self::Factor(f) => f * size,
            Self::Points(p) => p,
        }
        .max(1.0)
    }
}

/// A CSS `fill` or `stroke` paint value inherited into inline `<svg>` nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SvgPaint {
    #[default]
    Unset,
    None,
    CurrentColor,
    Color(Color32),
}

/// Inherited CSS SVG stroke and fill presentation attributes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SvgStyle {
    fill: SvgPaint,
    stroke: SvgPaint,
    stroke_width: Option<f32>,
    stroke_linecap: Option<&'static str>,
    stroke_linejoin: Option<&'static str>,
}

impl SvgStyle {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Inherit {
    /// What a slot starts from: the app's text on its panel.
    fn root(ui: &egui::Ui) -> Self {
        Self {
            color: ui.visuals().text_color(),
            back: ui.visuals().panel_fill,
            size: 13.0,
            weight: 400,
            italic: false,
            family: None,
            upper: false,
            fill: None,
            svg: SvgStyle::default(),
            line_height: None,
            shadow: [None; 4],
            blur: 0.0,
            ellipsis: false,
            marker: Marker::Disc,
            seen_backs: 0,
            inert: false,
        }
    }

    /// What a plugin window's page starts from: a browser's defaults for a
    /// document (black 16-pixel text on a white page), which the page's own
    /// stylesheet then sets.
    fn page(ui: &egui::Ui) -> Self {
        Self {
            color: Color32::BLACK,
            back: Color32::WHITE,
            size: 16.0,
            weight: 400,
            ..Self::root(ui)
        }
    }

    /// What an element appended to `body` starts from: TIDAL's body text is
    /// weight 500 (measured in TIDAL 2.43.2), and plugin text that sets no
    /// weight keeps it. In Chromium on Windows a family without a 500 cut
    /// draws it with its semibold one (DownloadManager's window title and
    /// its "Output:" row, in Segoe UI), as [`crate::fonts::pick_weight`]
    /// picks it here.
    fn body(ui: &egui::Ui) -> Self {
        Self {
            weight: 500,
            ..Self::root(ui)
        }
    }
}

/// The text a host element's own class gives what plugins put in it (a
/// clone of TIDAL's time heading reads as a heading: 12-point semibold
/// capitals; a cell cloned from a row's time reads as the row's text).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub color: Color32,
    pub size: f32,
    pub weight: u16,
    pub upper: bool,
}

/// Elements injected at `key`/`position` laid out as table columns: the
/// n-th in a cell `widths[n]` wide, one after another from `point` (the
/// left edge, at the row's middle), each clipped to its cell, its text in
/// `look`. Nodes past `widths` are left out.
pub fn columns(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    point: Pos2,
    widths: &[f32],
    look: Look,
) {
    let Some(overlay) = plugin_dom::overlay() else {
        return;
    };
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let inherit = Inherit {
        color: look.color,
        size: look.size,
        weight: look.weight,
        upper: look.upper,
        ..Inherit::root(ui)
    };
    let mut x = point.x;
    for (n, (node, width)) in overlay.at(key, position).zip(widths).enumerate() {
        // One line of the text, centred on the row.
        let line = (look.size * 1.25).round();
        let cell = Rect::from_min_size(egui::pos2(x, point.y - line / 2.0), vec2(*width, line));
        x += width;
        if !ui.is_rect_visible(cell) {
            continue;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("luna-column", key, position as u8, n))
                .max_rect(cell)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(cell.intersect(ui.clip_rect()));
        draw_at(&mut child, node, key, inherit, &cx);
    }
}

/// The first layers of a `text-shadow`, for words in `current`.
fn text_shadows(value: &str, font: f32, current: Color32, cx: &Cx) -> [Option<TextShadowLayer>; 4] {
    let all = super::theme_layout::text_shadows(Some(value), cx.vars, cx.viewport, font);
    let mut layers = all.into_iter().map(|layer| TextShadowLayer {
        color: Some(layer.color.unwrap_or(current)),
        ..layer
    });
    std::array::from_fn(|_| layers.next())
}

/// Add a text label, with the `text-shadow` it inherits painted under it:
/// copies of its glyphs at each layer's offset in the layer's colour, spread
/// over its blur, the last layer lowest (custom-fonts' gold and pink Comic
/// Sans tag, the glow of the line being sung in lyrics).
fn add_text(
    ui: &mut egui::Ui,
    text: RichText,
    wrap: Option<egui::TextWrapMode>,
    inherit: Inherit,
) -> egui::Response {
    let layers: Vec<TextShadowLayer> = inherit.shadow.iter().flatten().copied().collect();
    if inherit.blur >= 0.5 {
        return add_blurred(ui, text, wrap, inherit);
    }
    if layers.is_empty() {
        return add_line(ui, text, wrap, inherit);
    }
    let slot = ui.painter().add(egui::Shape::Noop);
    let layer = ui.layer_id();
    let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let response = add_line(ui, text, wrap, inherit);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        let texts: Vec<(Rect, egui::epaint::TextShape)> = list
            .all_entries()
            .skip(from)
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((c.clip_rect, t.clone())),
                _ => None,
            })
            .collect();
        let copies = texts
            .iter()
            .flat_map(|(_, t)| plugin_dom::text_shadow_shapes(t, &layers))
            .collect();
        if let Some((clip, _)) = texts.first() {
            list.set(slot, *clip, egui::Shape::Vec(copies));
        }
    });
    response
}

/// Where the copies of blurred words sit, in standard deviations, and how
/// much of the Gaussian each carries: the centre, then six points at 0.7
/// and six at 1.4 between them.
fn blur_taps() -> impl Iterator<Item = (Vec2, f32)> {
    let ring = |r: f32, turn: f32| {
        (0..6).map(move |i| {
            let a = std::f32::consts::TAU * (i as f32 + turn) / 6.0;
            (vec2(a.cos(), a.sin()) * r, (-r * r / 2.0).exp())
        })
    };
    std::iter::once((Vec2::ZERO, 1.0))
        .chain(ring(0.7, 0.0))
        .chain(ring(1.4, 0.5))
}

/// Add a text label whose words are blurred (`filter: blur()`): the glyphs
/// are drawn as see-through copies spread over the blur, which together
/// cover as much as the sharp words did where they all overlap and fade
/// at the edges. Its `text-shadow` is left out, as the blur would soften
/// it into the words.
fn add_blurred(
    ui: &mut egui::Ui,
    text: RichText,
    wrap: Option<egui::TextWrapMode>,
    inherit: Inherit,
) -> egui::Response {
    let layer = ui.layer_id();
    let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let response = add_line(ui, text, wrap, inherit);
    let total: f32 = blur_taps().map(|(_, w)| w).sum();
    // Opaque words would stay opaque in every copy; a tenth short of it
    // keeps the overlap solid and lets the edges fade.
    let clear = 0.1_f32;
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        let texts: Vec<(usize, Rect, egui::epaint::TextShape)> = list
            .all_entries()
            .enumerate()
            .skip(from)
            .filter_map(|(i, c)| match &c.shape {
                egui::Shape::Text(t) => Some((i, c.clip_rect, t.clone())),
                _ => None,
            })
            .collect();
        for (i, clip, t) in texts {
            let copies = blur_taps()
                .map(|(at, w)| {
                    let mut c = t.clone();
                    c.pos += at * inherit.blur;
                    c.opacity_factor *= 1.0 - clear.powf(w / total);
                    egui::Shape::Text(c)
                })
                .collect();
            list.set(egui::layers::ShapeIdx(i), clip, egui::Shape::Vec(copies));
        }
    });
    response
}

/// `top` laid over `under`.
fn over(top: Color32, under: Color32) -> Color32 {
    // Colour32 holds premultiplied channels.
    let [r, g, b, a] = top.to_srgba_unmultiplied();
    let a = f32::from(a) / 255.0;
    let mix = |t: u8, u: u8| (f32::from(t) * a + f32::from(u) * (1.0 - a)).round() as u8;
    Color32::from_rgb(mix(r, under.r()), mix(g, under.g()), mix(b, under.b()))
}

fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// Text a plugin wrote for TIDAL's dark window (white on a pill that is
/// near black there) stays readable where the backdrop is not that: the
/// colour is kept while it reads (contrast 1.6 or more over `back`), else the
/// ink that contrasts, dark on a light backdrop and white on a dark one,
/// with the colour's own opacity. TIDAL has no light window, so this is
/// what its plugins' colours would have been had it one.
fn readable(text: Color32, back: Color32) -> Color32 {
    // A plugin window's page has the colours it chose, as in a browser.
    if plugin_dom::drawing_page() || plugin_dom::contrast(over(text, back), back) >= 1.6 {
        return text;
    }
    let ink = if luminance(back) > 0.4 {
        Color32::from_rgb(0x1a, 0x1a, 0x1a)
    } else {
        Color32::WHITE
    };
    Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), text.a())
}

/// One drawing pass over a slot.
struct Cx<'a> {
    vars: &'a BTreeMap<String, String>,
    viewport: [f32; 2],
    keyframes: &'a BTreeMap<String, Vec<(f32, Style)>>,
}

impl Cx<'_> {
    fn color_str(&self, v: &str) -> Option<Color32> {
        let v = css::resolve_vars_cow(v, self.vars);
        css::color(&v)
    }

    fn color(&self, value: &Option<String>) -> Option<Color32> {
        self.color_str(value.as_deref()?)
    }

    fn len_str(&self, v: &str, font: f32, reference: f32) -> Option<f32> {
        let v = css::resolve_vars_cow(v, self.vars);
        css::length(&v, font, reference, self.viewport)
    }

    fn len(&self, value: &Option<String>, font: f32, reference: f32) -> Option<f32> {
        self.len_str(value.as_deref()?, font, reference)
    }
}

/// Elements injected at `key`/`position`, drawn into `ui`'s current layout
/// (a horizontal run). Returns whether anything was drawn. Costs one bool
/// check while Luna is off.
pub fn inline(ui: &mut egui::Ui, key: &str, position: Position) -> bool {
    inline_with(ui, key, position, false, None, None)
}

/// Cached width of what plugins drew inline at `key`/`position`, using a
/// caller-fetched `overlay` so callers scanning multiple slots per row avoid
/// repeated `RefCell` borrows and `Arc` clones.
pub fn inline_width_in(
    ctx: &egui::Context,
    overlay: &crate::luna::dom::DomOverlay,
    key: &str,
    position: Position,
) -> f32 {
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position && !i.nodes.is_empty())
    {
        return 0.0;
    }
    ctx.data(|d| d.get_temp::<f32>(egui::Id::new(("luna-inline-w", key, position as u8))))
        .unwrap_or(0.0)
}

/// [`inline`] for elements inside a host element whose text is `size`
/// points, which they inherit (custom-fonts' tag in TIDAL's 12-pixel title).
pub fn inline_sized(ui: &mut egui::Ui, key: &str, position: Position, size: f32) -> bool {
    inline_with(ui, key, position, false, None, Some(size))
}

/// Which side of a flex row's free space the elements at `key`/`position`
/// sit on, when the host element before them has `margin-right: auto`
/// (TIDAL's navigation arrows push the search field to the bar's right
/// end): the first `n` stay at the start, the rest go to the end beside
/// the next host element. As in CSS flex, a shown element with
/// `margin-right: auto` keeps itself and those before it at the start,
/// one with `margin-left: auto` takes itself and those after it to the
/// end; with neither, all go to the end.
pub fn auto_margin_split(key: &str, position: Position) -> usize {
    let Some(overlay) = plugin_dom::overlay() else {
        return 0;
    };
    let auto = |v: &Option<String>| v.as_deref().is_some_and(|v| v.trim() == "auto");
    let side_auto = |s: &Style, side: usize| {
        let longhand = if side == 1 {
            &s.margin_right
        } else {
            &s.margin_left
        };
        if longhand.is_some() {
            return auto(longhand);
        }
        s.margin.as_deref().is_some_and(|m| {
            let words: Vec<&str> = m.split_whitespace().collect();
            let at = match words.len() {
                1 => 0,
                2 | 3 => 1,
                _ => side,
            };
            words.get(at).is_some_and(|w| *w == "auto")
        })
    };
    for (i, node) in overlay.at(key, position).enumerate() {
        if node.style.hidden() {
            continue;
        }
        if side_auto(&node.style, 1) {
            return i + 1;
        }
        if side_auto(&node.style, 3) {
            return i;
        }
    }
    0
}

/// [`inline`] for the elements `range` of those at `key`/`position`, in
/// document order (see [`auto_margin_split`]).
pub fn inline_range(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    range: std::ops::Range<usize>,
) -> bool {
    if range.is_empty() {
        return false;
    }
    inline_with(ui, key, position, false, Some(range), None)
}

/// Elements injected at `key`/`position` of a block container (TIDAL's
/// context menu), laid out as a browser lays a block's children: each
/// block-level element on a line of its own, as wide as the container, and
/// runs of inline-level ones side by side. element-hider's divider and its
/// two `display: flex` buttons stack under the menu's rows, as in TIDAL.
pub fn column(ui: &mut egui::Ui, key: &str, position: Position) -> bool {
    let Some(overlay) = plugin_dom::overlay() else {
        return false;
    };
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position)
    {
        return false;
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let inherit = Inherit::root(ui);
    let nodes: Vec<&VNode> = overlay.at(key, position).collect();
    let mut drawn = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut i = 0;
        while i < nodes.len() {
            if !flows_in_line(nodes[i]) {
                // A block is as wide as the menu (element-hider's divider).
                IN_COLUMN.with(|s| s.set(true));
                drawn |= draw_at(ui, nodes[i], key, inherit, &cx);
                IN_COLUMN.with(|s| s.set(false));
                i += 1;
                continue;
            }
            let start = i;
            while i < nodes.len() && flows_in_line(nodes[i]) {
                i += 1;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for node in &nodes[start..i] {
                    drawn |= draw_at(ui, node, key, inherit, &cx);
                }
            });
        }
    });
    drawn
}

/// [`column()`] in the open context menu, whose rows are filled with `hover`
/// under the pointer: a plugin's copies of them too.
pub fn menu_column(ui: &mut egui::Ui, key: &str, position: Position, hover: Color32) {
    let outside = MENU_HOVER.with(|h| h.replace(Some(hover)));
    column(ui, key, position);
    MENU_HOVER.with(|h| h.set(outside));
}

/// The fill TIDAL gives a context menu's row under the pointer, for a
/// plugin's copy of one that was drawn in `last`.
fn menu_row_fill(ui: &egui::Ui, node: &VNode, last: egui::Id) -> Option<Color32> {
    let hover = MENU_HOVER.with(std::cell::Cell::get)?;
    let last: Rect = menu_row(node).then(|| ui.data(|d| d.get_temp(last)))??;
    ui.rect_contains_pointer(last).then_some(hover)
}

/// Whether an element is a row of TIDAL's context menu that can be clicked.
fn menu_row(node: &VNode) -> bool {
    attr(node, "class").is_some_and(|c| {
        c.split_whitespace().any(|c| c.starts_with("_actionItem_"))
            && !c.contains("_actionItemDisabled_")
    })
}

/// Whether a top-level element sits in a line with its inline-level
/// neighbours: an inline element, or a replaced or form element (`button`,
/// `img`, `input`, ...) with no `display` of its own, which a browser lays
/// out inline.
fn flows_in_line(n: &VNode) -> bool {
    inline_level(n)
        || (n
            .style
            .display
            .as_deref()
            .is_none_or(|d| d.trim().is_empty())
            && matches!(
                n.tag.as_str(),
                "button" | "img" | "input" | "select" | "textarea" | "svg" | "video" | "canvas"
            ))
}

/// [`inline`] that also tells each top-level element's own width to its
/// plugin (`offsetWidth`, which is the anchor's until an element has a box
/// of its own): a plugin sizing a pill from its mark's width must not read
/// the pill's.
pub fn inline_measured(ui: &mut egui::Ui, key: &str, position: Position) -> bool {
    inline_with(ui, key, position, true, None, None)
}

/// [`inline`] for a run with a limit (the player bar's right side): when
/// `show` is false the elements are laid out beside the run, not in it, so
/// their width is known without their taking room or being drawn. Returns
/// the width they take in the run, spacing included, 0 when there are none.
pub fn inline_fit(ui: &mut egui::Ui, key: &str, position: Position, show: bool) -> f32 {
    if plugin_dom::overlay().is_none() {
        return 0.0;
    }
    let right_to_left = ui.layout().prefer_right_to_left();
    let edge = |ui: &egui::Ui| {
        if right_to_left {
            ui.cursor().right()
        } else {
            -ui.cursor().left()
        }
    };
    if show {
        let from = edge(ui);
        inline(ui, key, position);
        return (from - edge(ui)).max(0.0);
    }
    let mut aside = ui.new_child(
        UiBuilder::new()
            .max_rect(ui.available_rect_before_wrap())
            .layout(*ui.layout())
            .invisible(),
    );
    aside.spacing_mut().item_spacing = ui.spacing().item_spacing;
    let from = edge(&aside);
    inline(&mut aside, key, position);
    (from - edge(&aside)).max(0.0)
}

fn inline_with(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    measure: bool,
    range: Option<std::ops::Range<usize>>,
    size: Option<f32>,
) -> bool {
    let Some(overlay) = plugin_dom::overlay() else {
        return false;
    };
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position)
    {
        return false;
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let mut inherit = Inherit::root(ui);
    if let Some(size) = size {
        inherit.size = size;
    }
    let mut drawn = false;
    // A run as tall as what it held last frame, so a centred row centres
    // it: an element taller than egui's 18-point row used to hang down
    // from that row's top (OneClickLyrics' 32-point button sat 3 points
    // below the player bar's icons).
    let run_id = ui.id().with(("luna-run", key, format!("{position:?}")));
    let last_height: f32 = ui.data(|d| d.get_temp(run_id)).unwrap_or(0.0);
    let layout = if ui.layout().prefer_right_to_left() {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let size = vec2(
        ui.available_size_before_wrap().x,
        last_height.max(ui.spacing().interact_size.y),
    );
    // The tallest element of a right-to-left run, from the boxes it laid
    // out: the run's own rect can be taller than what it holds once it
    // outgrew its row, and would keep growing.
    let mut tallest: f32 = 0.0;
    let rtl_run = ui.layout().prefer_right_to_left();
    let centre = ui.available_rect_before_wrap().center().y;
    let run = ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // In a right-to-left run the first element goes rightmost.
        let rtl = ui.layout().prefer_right_to_left();
        let mut nodes: Vec<&VNode> = overlay.at(key, position).collect();
        if let Some(range) = &range {
            let end = range.end.min(nodes.len());
            nodes = nodes[range.start.min(end)..end].to_vec();
        }
        if rtl {
            nodes.reverse();
        }
        for node in nodes {
            if !rtl {
                let from = ui.cursor().left();
                let spacing = ui.spacing().item_spacing.x;
                let did = draw_at(ui, node, key, inherit, &cx);
                drawn |= did;
                if measure && did {
                    let width = (ui.cursor().left() - from - spacing).max(0.0);
                    let min = ui.min_rect();
                    let rect =
                        Rect::from_min_size(egui::pos2(from, min.top()), vec2(width, min.height()));
                    report_measure(ui, node.id, rect);
                }
                continue;
            }
            // Each element is laid out left to right in a box the size it
            // took last frame, taken from the right-to-left run: drawn
            // straight into that run, a box would claim all the room left.
            // The box is centred on the row the run sits in: egui would
            // hang one about as tall as the row from the row's top
            // (the audio-visualizer's 48-point panel in the top bar).
            let id = egui::Id::new(("luna-inline", node.id));
            let last: Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or(Vec2::ZERO);
            let size = vec2(last.x.max(1.0), last.y.max(1.0));
            let right = ui.available_rect_before_wrap().right();
            let rect = Rect::from_min_max(
                egui::pos2(right - size.x, centre - size.y / 2.0),
                egui::pos2(right, centre + size.y / 2.0),
            );
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            drawn |= draw_at(&mut child, node, key, inherit, &cx);
            let used = child.min_rect().size();
            ui.advance_cursor_after_rect(rect);
            tallest = tallest.max(used.y);
            if (used - last).length() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, used));
                plugin_dom::request_frame(ui.ctx());
            }
        }
        ui.min_rect().width()
    });
    if range.is_none() {
        let used_w = if drawn { run.inner } else { 0.0 };
        let width_id = egui::Id::new(("luna-inline-w", key, position as u8));
        let last_w: Option<f32> = ui.ctx().data(|d| d.get_temp(width_id));
        if last_w.is_none_or(|w| (w - used_w).abs() > 0.5) {
            ui.ctx().data_mut(|d| d.insert_temp(width_id, used_w));
            if drawn {
                plugin_dom::request_frame(ui.ctx());
            }
        }
    }
    let height = if rtl_run {
        tallest
    } else {
        run.response.rect.height()
    };
    if (height - last_height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(run_id, height));
        plugin_dom::request_frame(ui.ctx());
    }
    drawn
}

/// A gradient layer of a plugin box's background.
enum BoxGradient {
    Linear(super::theme_gradient::Angled),
    /// A `radial-gradient()`, as written.
    Radial(String),
    /// A `conic-gradient()` or `repeating-conic-gradient()`.
    Conic(plugin_dom::ConicGradient),
}

/// A plugin box's `background-image` when every layer is a gradient: its
/// linear (see [`box_gradient`]), radial, and conic layers, the first on top
/// as CSS paints them.
fn box_gradients(value: &str) -> Option<Vec<BoxGradient>> {
    let mut out = Vec::new();
    for layer in css::split_top_iter(value, ',') {
        let layer = layer.trim();
        if css::starts_with_ignore_ascii_case(layer, "linear-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "repeating-linear-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "-webkit-linear-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "-webkit-repeating-linear-gradient(")
        {
            out.push(BoxGradient::Linear(box_gradient(layer)?));
        } else if css::starts_with_ignore_ascii_case(layer, "radial-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "repeating-radial-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "-webkit-radial-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "-webkit-repeating-radial-gradient(")
        {
            out.push(BoxGradient::Radial(layer.to_string()));
        } else if css::starts_with_ignore_ascii_case(layer, "conic-gradient(")
            || css::starts_with_ignore_ascii_case(layer, "repeating-conic-gradient(")
        {
            out.push(BoxGradient::Conic(plugin_dom::parse_conic(layer)?));
        } else {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A `linear-gradient()` a plugin box is filled with: an angled one as a
/// theme writes it, or a plain ramp (`to top`, `to right`, none) with its
/// colours spread evenly.
fn box_gradient(value: &str) -> Option<super::theme_gradient::Angled> {
    let trimmed = value.trim();
    if !(css::starts_with_ignore_ascii_case(trimmed, "linear-gradient(")
        || css::starts_with_ignore_ascii_case(trimmed, "repeating-linear-gradient(")
        || css::starts_with_ignore_ascii_case(trimmed, "-webkit-linear-gradient(")
        || css::starts_with_ignore_ascii_case(trimmed, "-webkit-repeating-linear-gradient("))
    {
        return None;
    }
    if let Some(g) = super::theme_gradient::parse(trimmed) {
        return Some(g);
    }
    let colours = css::colors_in(trimmed);
    if colours.len() < 2 {
        return None;
    }
    let angle = if css::find_ignore_ascii_case(trimmed, "to top").is_some() {
        0.0
    } else if css::find_ignore_ascii_case(trimmed, "to right").is_some() {
        90.0
    } else if css::find_ignore_ascii_case(trimmed, "to left").is_some() {
        270.0
    } else {
        180.0
    };
    let last = (colours.len() - 1) as f32;
    Some(super::theme_gradient::Angled {
        stops: colours
            .into_iter()
            .enumerate()
            .map(|(i, c)| (i as f32 / last, c))
            .collect(),
        angle,
        spin: None,
        size: [1.0, 1.0],
        position: [0.0, 0.0],
        lengths: None,
        oklab: false,
    })
}

/// Tell a plugin element its own drawn box, when it changed.
fn report_measure(ui: &egui::Ui, id: u64, rect: Rect) {
    if id & MEASURE_ID != 0 {
        return;
    }
    if id & MEASURE_ID != 0 {
        return;
    }
    let key = egui::Id::new(("luna-measure", id));
    let last: Option<Rect> = ui.data(|d| d.get_temp(key));
    if last.is_some_and(|l| {
        (l.width() - rect.width()).abs() < 0.5 && (l.min - rect.min).length() < 0.5
    }) {
        return;
    }
    ui.data_mut(|d| d.insert_temp(key, rect));
    plugin_dom::send(
        DomTarget::Node(id),
        "measure",
        json!({ "rect": [rect.min.x, rect.min.y, rect.width(), rect.height()] }),
    );
}

/// A top-level slot element: positioned ones go against their anchor's rect
/// (star-ratings' row stars, discord-utils' title-bar label).
fn draw_at(ui: &mut egui::Ui, node: &VNode, key: &str, inherit: Inherit, cx: &Cx) -> bool {
    if fixed_behind(node) {
        return false;
    }
    if positioned_kind(&node.style).is_some()
        && !node.style.hidden()
        && let Some(container) = plugin_dom::host_rect(key)
    {
        if z_index(&node.style) > 0 {
            above(ui, node, container, inherit, cx);
        } else {
            positioned(ui, node, container, inherit, cx);
        }
        return true;
    }
    draw(ui, node, inherit, cx)
}

fn is_inert(style: &Style) -> bool {
    style
        .pointer_events
        .as_deref()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("none"))
}

/// Whether `style` explicitly sets `pointer-events` to an interactive value
/// (e.g. `auto`, `all`), overriding an ancestor's `pointer-events: none`.
fn pointer_events_re_enabled(style: &Style) -> bool {
    style.pointer_events.as_deref().is_some_and(|p| {
        let p = p.trim();
        !p.is_empty() && !p.eq_ignore_ascii_case("none") && !p.eq_ignore_ascii_case("inherit")
    })
}

/// Effective `pointer-events: none` state for `style`, inheriting from
/// `parent_inert` when `pointer-events` is omitted or `inherit`.
fn effective_inert(style: &Style, parent_inert: bool) -> bool {
    match style.pointer_events.as_deref().map(str::trim) {
        Some(p) if p.eq_ignore_ascii_case("none") => true,
        Some(p) if !p.is_empty() && !p.eq_ignore_ascii_case("inherit") => false,
        _ => parent_inert,
    }
}

struct InertAreaGuard {
    prev_area: Option<egui::Order>,
    prev_fallback: bool,
}

impl InertAreaGuard {
    fn enter(order: egui::Order) -> Self {
        let prev_area = INERT_AREA.replace(Some(order));
        let prev_fallback = INERT_FALLBACK.replace(false);
        Self {
            prev_area,
            prev_fallback,
        }
    }

    fn suspend() -> Self {
        let prev_area = INERT_AREA.replace(None);
        let prev_fallback = INERT_FALLBACK.get();
        Self {
            prev_area,
            prev_fallback,
        }
    }

    fn finish(self) -> bool {
        INERT_FALLBACK.get()
    }
}

impl Drop for InertAreaGuard {
    fn drop(&mut self) {
        INERT_AREA.set(self.prev_area);
        INERT_FALLBACK.set(self.prev_fallback);
    }
}

fn inert_wrapper_interactable(
    ctx: &egui::Context,
    fallback_id: egui::Id,
    node: &VNode,
    inert: bool,
) -> (bool, bool) {
    if !inert {
        return (true, false);
    }
    let need_fallback = ctx
        .data(|d| d.get_temp::<bool>(fallback_id))
        .unwrap_or(false);
    (need_fallback && takes_pointer(node, inert), need_fallback)
}

fn finish_inert_wrapper(
    ctx: &egui::Context,
    fallback_id: egui::Id,
    need_fallback: bool,
    fell_back: bool,
) {
    if fell_back != need_fallback {
        ctx.data_mut(|d| d.insert_temp(fallback_id, fell_back));
        plugin_dom::request_frame(ctx);
    }
}

/// A positioned element with a positive `z-index` stacks over its anchor's
/// native content, which the view may paint after its slots
/// (betterFullscreen's player over the now-playing view): it gets a layer
/// of its own above the panels, clipped as its slot is.
fn above(ui: &egui::Ui, node: &VNode, container: Rect, inherit: Inherit, cx: &Cx) {
    let clip = ui.clip_rect();
    let inert = effective_inert(&node.style, inherit.inert);
    let order = egui::Order::Middle;
    let key = ("luna-above", ui.ctx().viewport_id(), node.id);
    let fallback_id = egui::Id::new(("luna-inert-fallback", key));
    let (pos, placed) = layer_origin(ui.ctx(), key, container.min);
    let (interactive, need_fallback) =
        inert_wrapper_interactable(ui.ctx(), fallback_id, node, inert);
    egui::Area::new(egui::Id::new(("luna-above", node.id)))
        .order(order)
        .fixed_pos(pos)
        .constrain(false)
        .interactable(placed && interactive)
        .show(ui.ctx(), |ui| {
            ui.set_clip_rect(clip);
            let guard = if inert {
                InertAreaGuard::enter(order)
            } else {
                InertAreaGuard::suspend()
            };
            let used = positioned(ui, node, container, inherit, cx);
            let fell_back = guard.finish();
            if inert {
                finish_inert_wrapper(ui.ctx(), fallback_id, need_fallback, fell_back);
            }
            ui.expand_to_include_rect(used);
            place_layer(ui.ctx(), key, used);
        });
}

/// Where the layer of a positioned plugin element starts: the top-left
/// corner of the box it drew last frame. An egui area takes input over its
/// whole rect, from its origin to the far edge of what it drew, so a layer
/// placed at the window's corner with a bar at the bottom (DownloadManager's
/// taskbar) took every click in the window. Until the box is known (its
/// first frame) the layer is drawn but lets input through (`false`).
fn layer_origin(
    ctx: &egui::Context,
    key: impl std::hash::Hash + std::fmt::Debug,
    fallback: Pos2,
) -> (Pos2, bool) {
    let at: Option<Pos2> = ctx.data(|d| d.get_temp(egui::Id::new(("luna-layer-at", key))));
    (at.unwrap_or(fallback), at.is_some())
}

/// Whether an element's layer takes the pointer: all of it, or under
/// `pointer-events: none` where the pointer is on something in it that does
/// (a notice in a stack of them that covers the window).
fn takes_pointer(node: &VNode, inert: bool) -> bool {
    fn holds(nodes: &[VNode], id: u64) -> bool {
        nodes.iter().any(|n| n.id == id || holds(&n.children, id))
    }
    !inert || plugin_dom::last_under_pointer().is_some_and(|id| holds(&node.children, id))
}

/// Whether the pointer is over `r` in `layer`, with nothing over it there.
/// A layer takes the pointer where its element's own box is, and not at all
/// under `pointer-events: none`; what it holds may lie beside that box (a
/// submenu at a menu's edge) or take the pointer itself (a notice's button).
fn pointer_on(ctx: &egui::Context, layer: egui::LayerId, r: Rect) -> bool {
    if ctx.rect_contains_pointer(layer, r) {
        return true;
    }
    let pos = ctx.input(|i| i.pointer.interact_pos());
    let Some(pos) = pos.filter(|p| r.is_positive() && r.contains(*p)) else {
        return false;
    };
    // In its first frame it is not in its place yet.
    if egui::AreaState::load(ctx, layer.id).is_none() {
        return false;
    }
    let on_top = ctx.layer_id_at(pos);
    // From the back to the front: ours is over the one that comes first.
    ctx.memory(|m| {
        let first = m.layer_ids().find(|l| *l == layer || Some(*l) == on_top);
        on_top.is_none() || first == on_top
    })
}

/// Remember where a positioned element's box starts, for [`layer_origin`];
/// a move is drawn again at once so the layer follows.
fn place_layer(ctx: &egui::Context, key: impl std::hash::Hash + std::fmt::Debug, used: Rect) {
    let id = egui::Id::new(("luna-layer-at", key));
    let at = used.min;
    if !at.is_finite() || ctx.data(|d| d.get_temp::<Pos2>(id)) == Some(at) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, at));
    plugin_dom::request_frame(ctx);
}

/// Elements injected at `key`/`position`, drawn as a row placed by `align`
/// at `point` (e.g. right of a title: `LEFT_CENTER` at its right edge). The
/// row's size comes from the last frame, so it lines up after one frame.
/// Returns the rect used.
pub fn at(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    point: Pos2,
    align: Align2,
) -> Option<Rect> {
    slot(ui, key, position, point, align, false, None)
}

/// [`at`] for a place with a limit (the player bar's track info, which ends
/// where the transport begins): the row is laid out where it would go, so
/// its size is always known, but drawn only when all of it fits within
/// `bounds`; one that does not is left out whole, not clipped through its
/// text. The decision depends on the row's own size and place, so a window
/// resized across the limit switches it once, never back and forth. The
/// rect returned is where the row goes, shown or not.
pub fn at_within(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    point: Pos2,
    align: Align2,
    bounds: Rect,
) -> Option<Rect> {
    slot(ui, key, position, point, align, false, Some(bounds))
}

/// How wide what plugins put at `key`/`position` was when last drawn
/// there; `None` while nothing is there.
pub fn slot_width(ctx: &egui::Context, key: &str, position: Position) -> Option<f32> {
    slot_size(ctx, key, position).map(|v| v.x)
}

/// Size of what plugins put at `key`/`position` when last drawn there, using a
/// caller-fetched `overlay`; `None` while nothing is there.
pub fn slot_size_in(
    ctx: &egui::Context,
    overlay: &crate::luna::dom::DomOverlay,
    key: &str,
    position: Position,
) -> Option<Vec2> {
    overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position && !i.nodes.is_empty())
        .then(|| {
            ctx.data(|d| d.get_temp::<Vec2>(egui::Id::new(("luna-slot", key, position as u8))))
        })
        .flatten()
}

/// Size of what plugins put at `key`/`position` when last drawn there;
/// `None` while nothing is there.
pub fn slot_size(ctx: &egui::Context, key: &str, position: Position) -> Option<Vec2> {
    let overlay = plugin_dom::overlay()?;
    slot_size_in(ctx, &overlay, key, position)
}

/// Whether what plugins put at `key`/`position` starts on a new block line
/// (at least one visible injected node has block-level `display` or is a
/// block element without an inline `display`).
pub fn slot_is_block_in(
    overlay: &crate::luna::dom::DomOverlay,
    key: &str,
    position: Position,
) -> bool {
    overlay
        .at(key, position)
        .filter(|n| !n.style.hidden())
        .any(|n| {
            let d = n.style.display.as_deref().map(str::trim).unwrap_or("");
            if !d.is_empty() {
                !d.starts_with("inline") && d != "contents"
            } else {
                block(&n.tag)
            }
        })
}

/// Whether what plugins put at `key`/`position` starts on a new block line.
pub fn slot_is_block(key: &str, position: Position) -> bool {
    let Some(overlay) = plugin_dom::overlay() else {
        return false;
    };
    slot_is_block_in(&overlay, key, position)
}

/// [`at`] for an anchor whose box does not clip (TIDAL's player bar cover):
/// what plugins put there may stand out of the bar (a `position: relative`
/// offset can lift an element past the bar's top), so it is drawn above
/// the page and clipped only by the window.
pub fn at_unclipped(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    point: Pos2,
    align: Align2,
) -> Option<Rect> {
    slot(ui, key, position, point, align, true, None)
}

fn slot(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    point: Pos2,
    align: Align2,
    unclipped: bool,
    within: Option<Rect>,
) -> Option<Rect> {
    let overlay = plugin_dom::overlay()?;
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position)
    {
        return None;
    }
    let id = egui::Id::new(("luna-slot", key, position as u8));
    let measured = ui.ctx().data(|d| d.get_temp::<Vec2>(id));
    let last = measured.unwrap_or(vec2(0.0, 20.0));
    let rect = align.anchor_size(point, last);
    // Not known to fit until it has been measured once, so that it never
    // shows for a frame where it does not belong.
    let shown = within.is_none_or(|b| {
        measured.is_some() && rect.min.x >= b.min.x - 0.5 && rect.max.x <= b.max.x + 0.5
    });
    let mut builder = UiBuilder::new()
        .id_salt(id)
        .max_rect(Rect::from_min_size(
            rect.min,
            vec2(last.x.max(400.0), last.y.max(20.0)),
        ))
        .layout(Layout::left_to_right(Align::Center));
    if unclipped {
        builder = builder.layer_id(egui::LayerId::new(egui::Order::Middle, id));
    }
    if !shown {
        builder = builder.invisible();
    }
    let mut child = ui.new_child(builder);
    if unclipped {
        child.set_clip_rect(ui.ctx().content_rect());
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let inherit = Inherit::root(ui);
    child.spacing_mut().item_spacing.x = 6.0;
    for node in overlay.at(key, position) {
        draw_at(&mut child, node, key, inherit, &cx);
    }
    let used = child.min_rect().size();
    if (used - last).length() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, used));
        plugin_dom::request_frame(ui.ctx());
    }
    Some(Rect::from_min_size(rect.min, used))
}

/// A plugin window's page (`plugin_windows.rs`): `root`, its `<html>`
/// element, drawn into `rect` (the window's inside) as a browser draws a
/// document, from the browser's defaults. `canvas` is the background that
/// covers the whole window: the root's, or the body's when the root has
/// none, as CSS gives the canvas (the caller took it off that element).
pub fn page(ui: &mut egui::Ui, root: &VNode, canvas: &Style, rect: Rect) {
    let vars = plugin_dom::vars();
    let overlay = plugin_dom::overlay();
    let none = BTreeMap::new();
    let cx = Cx {
        vars: &vars,
        viewport: [rect.width(), rect.height()],
        keyframes: overlay.as_ref().map_or(&none, |o| &o.keyframes),
    };
    if let Some(fill) = cx.color(&canvas.background_color) {
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    let bg_resolved = canvas.background_image.as_deref().map(|b| {
        let kept = super::theme_gradient::keep_spin_cow(b, cx.vars);
        match kept {
            std::borrow::Cow::Borrowed(s) => css::resolve_vars_cow(s, cx.vars),
            std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(css::resolve_vars(&s, cx.vars)),
        }
    });
    if let Some(bg_val) = bg_resolved.as_deref() {
        if css::find_ignore_ascii_case(bg_val, "url(").is_some() {
            let idx = ui.painter().add(egui::Shape::Noop);
            paint_background(ui, idx, rect, canvas, 0.0, CornerRadius::ZERO, &cx);
        } else if let Some(layers) = box_gradients(bg_val) {
            for layer in layers.iter().rev() {
                let mesh = match layer {
                    BoxGradient::Linear(g) => {
                        super::theme_gradient::mesh(rect, None, g, g.angle, g.position)
                    }
                    BoxGradient::Radial(raw) => {
                        plugin_dom::radial_box_mesh_masked(raw, rect, None, 16.0, cx.viewport, None)
                    }
                    BoxGradient::Conic(conic) => {
                        plugin_dom::conic_box_mesh(conic, conic.from_deg, rect, None, None)
                    }
                };
                if let Some(mesh) = mesh {
                    ui.painter().add(egui::Shape::mesh(mesh));
                }
            }
        }
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(("luna-page", root.id))
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect);
    child.spacing_mut().item_spacing = Vec2::ZERO;
    // The root fills the window's width, as a document's root does.
    IN_COLUMN.with(|s| s.set(true));
    draw(&mut child, root, Inherit::page(ui), &cx);
}

/// Positioned (`absolute`/`fixed`) plugin elements appended to anchor `key`,
/// placed in the anchor's box (the audiovisualiser's bars fill the player
/// bar). Elements in the anchor's flow are left out: where they would go
/// among the host's own widgets is not known.
pub fn positioned_in(ui: &mut egui::Ui, key: &str) {
    let Some(overlay) = plugin_dom::overlay() else {
        return;
    };
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == Position::Append)
    {
        return;
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let inherit = Inherit::root(ui);
    for node in overlay.at(key, Position::Append) {
        if positioned_kind(&node.style).is_some() {
            draw_at(ui, node, key, inherit, &cx);
        }
    }
}

/// Positioned plugin elements at `key`/`position` drawn in place, in the
/// layer being painted, whatever their `z-index`: inside the now-playing
/// cover's tilt they lean with the cover, as children of TIDAL's `_tilt_`
/// box do (3d-cover's canvas and spinner after the cover's `img`).
pub fn positioned_here(ui: &mut egui::Ui, key: &str, position: Position) {
    if let Some(container) = plugin_dom::host_rect(key) {
        positioned_over(ui, key, position, container);
    }
}

/// [`positioned_here`] in the box `container` the anchor is drawn in this
/// frame (a now-playing tab's pill, which a plugin's padding widens).
pub fn positioned_over(ui: &mut egui::Ui, key: &str, position: Position, container: Rect) {
    positioned_over_on(ui, key, position, container, None);
}

/// [`positioned_over`] on a box filled with `back` (the open now-playing
/// tab's white pill): plugin colours are kept readable against that fill,
/// not the window's. radiant-lyrics' `#1e1e1e` sparkle in the open Lyrics
/// tab was read against the dark window, turned white, and vanished into
/// the white pill.
pub fn positioned_over_on(
    ui: &mut egui::Ui,
    key: &str,
    position: Position,
    container: Rect,
    back: Option<Color32>,
) {
    let Some(overlay) = plugin_dom::overlay() else {
        return;
    };
    if !overlay
        .injected
        .iter()
        .any(|i| i.anchor == key && i.position == position)
    {
        return;
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let mut inherit = Inherit::root(ui);
    if let Some(back) = back {
        inherit.back = back;
    }
    for node in overlay.at(key, position) {
        if positioned_kind(&node.style).is_some() && !node.style.hidden() {
            positioned(ui, node, container, inherit, &cx);
        }
    }
}

/// Plugin elements appended to `body` (anchor `""`) or placed directly in
/// TIDAL's root: positioned ones (`fixed`/`absolute`, scroll-to-playing's
/// jump button, modals, betterFullscreen's player in the place of
/// `section._fullscreen_`) float over the window at their `top`/`right`/
/// `bottom`/`left`, above it for `z-index` > 0. Elements behind the page
/// (negative `z-index`) are drawn by [`backdrop`]; unpositioned ones are
/// not drawn.
pub fn floating(ui: &egui::Ui) {
    let Some(overlay) = plugin_dom::overlay() else {
        return;
    };
    if !overlay
        .injected
        .iter()
        .any(|i| window_level(&i.anchor, i.position))
    {
        return;
    }
    let _timer = crate::luna::ui_stats::time_plugin_slots();
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let screen = ui.ctx().content_rect();
    let inherit = Inherit::body(ui);
    let floating_nodes = sorted_floating_nodes(
        overlay
            .injected
            .iter()
            .filter(|i| window_level(&i.anchor, i.position))
            .flat_map(|i| i.nodes.iter()),
    );
    for (z, node) in floating_nodes {
        let style = &node.style;
        let inert = is_inert(style);
        let order = if z > 0 {
            egui::Order::Foreground
        } else {
            egui::Order::Middle
        };
        let key = ("luna-float", ui.ctx().viewport_id(), node.id);
        let fallback_id = egui::Id::new(("luna-inert-fallback", key));
        let (pos, placed) = layer_origin(ui.ctx(), key, screen.min);
        let (interactive, need_fallback) =
            inert_wrapper_interactable(ui.ctx(), fallback_id, node, inert);
        egui::Area::new(egui::Id::new(("luna-float", node.id)))
            .order(order)
            .fixed_pos(pos)
            // Kept inside the window, the area would be moved back to the
            // corner while it still has the size it had there.
            .constrain(false)
            .interactable(placed && interactive)
            .show(ui.ctx(), |ui| {
                // A box over most of the window (a modal's backdrop) keeps
                // clicks from reaching the window under it (its size from
                // the last frame, so it sits under its own content).
                let big_id = egui::Id::new(("luna-float-big", node.id));
                let big: Option<Rect> = ui.data(|d| d.get_temp(big_id));
                if let Some(r) = big {
                    ui.interact(
                        r,
                        egui::Id::new(("luna-float-block", node.id)),
                        Sense::click(),
                    );
                }
                let guard = inert.then(|| InertAreaGuard::enter(order));
                let used = positioned(ui, node, screen, inherit, &cx);
                if let Some(guard) = guard {
                    finish_inert_wrapper(ui.ctx(), fallback_id, need_fallback, guard.finish());
                }
                let now = (!inert && used.area() > screen.area() * 0.5).then_some(used);
                if now != big {
                    ui.data_mut(|d| d.insert_temp(big_id, now));
                    plugin_dom::request_frame(ui.ctx());
                }
                ui.expand_to_include_rect(used);
                place_layer(ui.ctx(), key, used);
            });
    }
    // Top-layer pass (`:popover-open` and `dialog:modal`): painted strictly
    // above all regular floating nodes regardless of `z-index`, in DOM order.
    let top_layer_nodes: Vec<&VNode> = overlay
        .injected
        .iter()
        .filter(|i| window_level(&i.anchor, i.position))
        .flat_map(|i| i.nodes.iter())
        .filter(|node| node.top_layer && !node.style.hidden())
        .collect();
    for node in top_layer_nodes {
        let style = &node.style;
        let inert = is_inert(style);
        let order = egui::Order::Tooltip;
        let key = ("luna-top-layer", ui.ctx().viewport_id(), node.id);
        let fallback_id = egui::Id::new(("luna-inert-fallback", key));
        let (pos, placed) = layer_origin(ui.ctx(), key, screen.min);
        let (interactive, need_fallback) =
            inert_wrapper_interactable(ui.ctx(), fallback_id, node, inert);
        egui::Area::new(egui::Id::new(("luna-top-layer", node.id)))
            .order(order)
            .fixed_pos(pos)
            .constrain(false)
            .interactable(placed && interactive)
            .show(ui.ctx(), |ui| {
                let big_id = egui::Id::new(("luna-top-layer-big", node.id));
                let big: Option<Rect> = ui.data(|d| d.get_temp(big_id));
                if let Some(r) = big {
                    ui.interact(
                        r,
                        egui::Id::new(("luna-top-layer-block", node.id)),
                        Sense::click(),
                    );
                }
                let guard = inert.then(|| InertAreaGuard::enter(order));
                let used = positioned(ui, node, screen, inherit, &cx);
                if let Some(guard) = guard {
                    finish_inert_wrapper(ui.ctx(), fallback_id, need_fallback, guard.finish());
                }
                let now = (!inert && (node.tag == "dialog" || used.area() > screen.area() * 0.5))
                    .then_some(if node.tag == "dialog" { screen } else { used });
                if now != big {
                    ui.data_mut(|d| d.insert_temp(big_id, now));
                    plugin_dom::request_frame(ui.ctx());
                }
                ui.expand_to_include_rect(used);
                place_layer(ui.ctx(), key, used);
            });
    }
}

/// Filters visible, non-negative `z-index` positioned floating overlays and
/// sorts them stably by `(z_index, original_index)`.
fn sorted_floating_nodes<'a>(nodes: impl Iterator<Item = &'a VNode>) -> Vec<(i64, &'a VNode)> {
    let mut out: Vec<(i64, usize, &'a VNode)> = nodes
        .enumerate()
        .filter_map(|(idx, node)| {
            let style = &node.style;
            let positioned_now = style
                .position
                .as_deref()
                .is_some_and(|p| matches!(p.trim(), "fixed" | "absolute" | "sticky"));
            let z = z_index(style);
            if style.hidden() || node.top_layer || !positioned_now || z < 0 {
                return None;
            }
            Some((z, idx, node))
        })
        .collect();
    out.sort_by_key(|&(z, idx, _)| (z, idx));
    out.into_iter().map(|(z, _, node)| (z, node)).collect()
}

// ---------------------------------------------------------------- effects

/// A CSS `transform` reduced to what the renderer applies: a translation
/// (points plus a fraction of the element's own size), a uniform scale and
/// a rotation in radians (drawn for images and background images).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Xf {
    tx: f32,
    ty: f32,
    fx: f32,
    fy: f32,
    scale: f32,
    rot: f32,
    flip_x: bool,
    flip_y: bool,
}

impl Default for Xf {
    fn default() -> Self {
        Xf {
            tx: 0.0,
            ty: 0.0,
            fx: 0.0,
            fy: 0.0,
            scale: 1.0,
            rot: 0.0,
            flip_x: false,
            flip_y: false,
        }
    }
}

fn angle(a: &str) -> f32 {
    let a = a.trim();
    let n = |s: &str| s.trim().parse::<f32>().unwrap_or(0.0);
    if let Some(v) = a.strip_suffix("deg") {
        n(v).to_radians()
    } else if let Some(v) = a.strip_suffix("grad") {
        n(v) * std::f32::consts::PI / 200.0
    } else if let Some(v) = a.strip_suffix("rad") {
        n(v)
    } else if let Some(v) = a.strip_suffix("turn") {
        n(v) * std::f32::consts::TAU
    } else {
        n(a).to_radians()
    }
}

impl Xf {
    fn parse(value: &str, font: f32) -> Xf {
        let mut x = Xf::default();
        let v = value.to_ascii_lowercase();
        let mut rest = v.as_str();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let Some(close) = css::matching_paren(rest, open) else {
                break;
            };
            let inner = &rest[open + 1..close];
            let args: Vec<&str> = if css::split_top_iter(inner, ',').nth(1).is_some() {
                css::split_top_iter(inner, ',')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .collect()
            } else {
                css::words_iter(inner)
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .collect()
            };
            rest = &rest[close + 1..];
            let len = |a: &str| -> (f32, f32) {
                match a.strip_suffix('%') {
                    Some(p) => (0.0, p.trim().parse::<f32>().unwrap_or(0.0) / 100.0),
                    None => {
                        let vp = plugin_dom::viewport();
                        match (
                            css::length(a, font, 0.0, vp).filter(|n| n.is_finite()),
                            css::length(a, font, 100.0, vp).filter(|n| n.is_finite()),
                        ) {
                            (Some(at0), Some(at100)) => (at0, (at100 - at0) / 100.0),
                            _ => (0.0, 0.0),
                        }
                    }
                }
            };
            let num = |a: &str| match a.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok().map(|n| n / 100.0),
                None => a.parse::<f32>().ok(),
            };
            match name {
                "translate" | "translate3d" => {
                    if let Some(a) = args.first() {
                        let (p, f) = len(a);
                        x.tx += p;
                        x.fx += f;
                    }
                    if let Some(a) = args.get(1) {
                        let (p, f) = len(a);
                        x.ty += p;
                        x.fy += f;
                    }
                }
                "translatex" => {
                    let (p, f) = len(args.first().copied().unwrap_or("0"));
                    x.tx += p;
                    x.fx += f;
                }
                "translatey" => {
                    let (p, f) = len(args.first().copied().unwrap_or("0"));
                    x.ty += p;
                    x.fy += f;
                }
                "scale" | "scale3d" => {
                    let sx = args.first().and_then(|a| num(a)).unwrap_or(1.0);
                    let sy = args.get(1).and_then(|a| num(a)).unwrap_or(sx);
                    if sx < 0.0 {
                        x.flip_x = !x.flip_x;
                    }
                    if sy < 0.0 {
                        x.flip_y = !x.flip_y;
                    }
                    x.scale *= (sx.abs() + sy.abs()) / 2.0;
                }
                // One-axis scales stretch the box itself (see `stretch`), while
                // negative values mirror the rendered shapes.
                "scalex" => {
                    if args.first().and_then(|a| num(a)).is_some_and(|v| v < 0.0) {
                        x.flip_x = !x.flip_x;
                    }
                }
                "scaley" => {
                    if args.first().and_then(|a| num(a)).is_some_and(|v| v < 0.0) {
                        x.flip_y = !x.flip_y;
                    }
                }
                "rotate" | "rotatez" => x.rot += angle(args.first().copied().unwrap_or("0")),
                _ => {}
            }
        }
        x
    }

    fn lerp(a: Xf, b: Xf, t: f32) -> Xf {
        let l = |x: f32, y: f32| x + (y - x) * t;
        Xf {
            tx: l(a.tx, b.tx),
            ty: l(a.ty, b.ty),
            fx: l(a.fx, b.fx),
            fy: l(a.fy, b.fy),
            scale: l(a.scale, b.scale),
            rot: l(a.rot, b.rot),
            flip_x: if t < 0.5 { a.flip_x } else { b.flip_x },
            flip_y: if t < 0.5 { a.flip_y } else { b.flip_y },
        }
    }

    fn css(&self) -> String {
        let mut out = format!(
            "translate({}px,{}px) translate({}%,{}%) scale({}) rotate({}rad)",
            self.tx,
            self.ty,
            self.fx * 100.0,
            self.fy * 100.0,
            self.scale,
            self.rot
        );
        if self.flip_x {
            out.push_str(" scaleX(-1)");
        }
        if self.flip_y {
            out.push_str(" scaleY(-1)");
        }
        out
    }

    fn offset(&self, size: Vec2) -> Vec2 {
        vec2(self.tx + self.fx * size.x, self.ty + self.fy * size.y)
    }
}

fn rgba(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    format!("rgba({r},{g},{b},{})", f32::from(a) / 255.0)
}

/// A `background-position` as two lengths, keywords as percentages (a share
/// of the room around the image, as [`paint_background`] places it): what an
/// animation moves on a sprite sheet or a gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BgPos {
    /// (value, whether it is a percentage) per axis.
    x: (f32, bool),
    y: (f32, bool),
}

impl BgPos {
    fn parse(value: &str, font: f32, viewport: [f32; 2]) -> Option<BgPos> {
        let lower = value.to_ascii_lowercase();
        let words = css::words(&lower);
        let axis = |w: &str| -> Option<(f32, bool)> {
            match w {
                "left" | "top" => Some((0.0, true)),
                "center" => Some((50.0, true)),
                "right" | "bottom" => Some((100.0, true)),
                w if w.ends_with('%') => Some((w.trim_end_matches('%').trim().parse().ok()?, true)),
                w => Some((css::length(w, font, 0.0, viewport)?, false)),
            }
        };
        let centre = (50.0, true);
        match words.as_slice() {
            [w] if matches!(*w, "top" | "bottom") => Some(BgPos {
                x: centre,
                y: axis(w)?,
            }),
            [w] => Some(BgPos {
                x: axis(w)?,
                y: centre,
            }),
            [a, b] if matches!(*a, "top" | "bottom") || matches!(*b, "left" | "right") => {
                Some(BgPos {
                    x: axis(b)?,
                    y: axis(a)?,
                })
            }
            [a, b] => Some(BgPos {
                x: axis(a)?,
                y: axis(b)?,
            }),
            _ => None,
        }
    }

    fn css(&self) -> String {
        let f = |(v, pct): (f32, bool)| {
            if pct {
                format!("{v}%")
            } else {
                format!("{v}px")
            }
        };
        format!("{} {}", f(self.x), f(self.y))
    }
}

impl css_motion::Lerp for BgPos {
    /// Lengths of the same kind blend; a length and a percentage swap half
    /// way, as CSS does for values it cannot blend.
    fn lerp(&self, to: &Self, t: f32) -> Self {
        let l = |a: (f32, bool), b: (f32, bool)| {
            if a.1 == b.1 {
                (a.0 + (b.0 - a.0) * t, a.1)
            } else if t < 0.5 {
                a
            } else {
                b
            }
        };
        BgPos {
            x: l(self.x, to.x),
            y: l(self.y, to.y),
        }
    }
}

impl css_motion::Lerp for Xf {
    fn lerp(&self, to: &Self, t: f32) -> Self {
        Xf::lerp(*self, *to, t)
    }
}

/// A `background-size` or `background-position` list (one entry per
/// background layer) an animation moves: each length between the two ends
/// as a `calc()` of both, worked out against the box when it is painted, so
/// `0 100%` to `100% 100%` and `calc(.75em / -2) 0` to `calc(100% + .75em /
/// 2) 0` blend as in a browser.
#[derive(Clone, PartialEq)]
struct BgList(String);

impl css_motion::Lerp for BgList {
    fn lerp(&self, to: &Self, t: f32) -> Self {
        if t <= 0.0 || self == to {
            return self.clone();
        }
        if t >= 1.0 {
            return to.clone();
        }
        let near = |a: &str, b: &str| if t < 0.5 { a } else { b }.to_string();
        // Keywords that are lengths along their axis.
        fn length(w: &str) -> &str {
            match w {
                "left" | "top" => "0%",
                "center" => "50%",
                "right" | "bottom" => "100%",
                w => w,
            }
        }
        let from = css::split_top(&self.0, ',');
        let to_list = css::split_top(&to.0, ',');
        if from.len() != to_list.len() {
            return BgList(near(&self.0, &to.0));
        }
        let layers: Vec<String> = from
            .iter()
            .zip(&to_list)
            .map(|(a, b)| {
                let (wa, wb) = (css::words(a), css::words(b));
                if wa.len() != wb.len() {
                    return near(a, b);
                }
                wa.iter()
                    .zip(&wb)
                    .map(|(x, y)| {
                        let (x, y) = (length(x), length(y));
                        if x == y {
                            x.to_string()
                        } else if [x, y]
                            .iter()
                            .any(|v| matches!(*v, "auto" | "cover" | "contain"))
                        {
                            near(x, y)
                        } else {
                            format!("calc(({x}) * {} + ({y}) * {t})", 1.0 - t)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        BgList(layers.join(","))
    }
}

/// What moves one plugin element: its transitions and its animations'
/// clock, kept while it is drawn.
#[derive(Default)]
struct NodeMotion {
    /// The pass it was last drawn in.
    pass: Option<u64>,
    opacity: Option<css_motion::Eased<f32>>,
    transform: Option<css_motion::Eased<Xf>>,
    color: Option<css_motion::Eased<Color32>>,
    background: Option<css_motion::Eased<Color32>>,
    width: Option<css_motion::Eased<f32>>,
    height: Option<css_motion::Eased<f32>>,
    clock: css_motion::Clock,
    anim_gen: u64,
}

thread_local! {
    static MOTION: std::cell::RefCell<(u64, std::collections::HashMap<u64, NodeMotion>)> =
        std::cell::RefCell::new((0, std::collections::HashMap::new()));
}

/// The motion of plugin element `id`. One not drawn for more than a frame
/// starts over, as an element shown again does in CSS (its transitions do
/// not run from what it was before it went, its animations start again);
/// those no longer drawn are dropped every couple of seconds.
fn with_motion<R>(ctx: &egui::Context, id: u64, f: impl FnOnce(&mut NodeMotion) -> R) -> R {
    let pass = ctx.cumulative_pass_nr();
    MOTION.with(|m| {
        let (pruned, map) = &mut *m.borrow_mut();
        if pass >= *pruned + 120 {
            *pruned = pass;
            map.retain(|_, s| s.pass.is_some_and(|p| p + 2 >= pass));
        }
        let s = map.entry(id).or_default();
        if s.pass.is_some_and(|p| pass > p + 1) {
            *s = NodeMotion::default();
        }
        s.pass = Some(pass);
        f(s)
    })
}

/// One property's step: towards `target` by `spec`, from `from` on first
/// sight; the soonest wake of all goes in `wake`.
fn step<V: css_motion::Lerp>(
    slot: &mut Option<css_motion::Eased<V>>,
    target: V,
    from: Option<V>,
    spec: Option<&css_motion::Transition>,
    now: f64,
    wake: &mut Option<f64>,
) -> V {
    let eased =
        slot.get_or_insert_with(|| css_motion::Eased::new(from.unwrap_or_else(|| target.clone())));
    let (value, w) = eased.step(target, spec, now);
    if let Some(w) = w {
        *wake = Some(wake.map_or(w, |o| o.min(w)));
    }
    value
}

/// The keyframes of `frames` that set what `get` reads.
fn track<V: css_motion::Lerp>(
    frames: &[(f32, Style)],
    get: impl Fn(&Style) -> Option<V>,
) -> Option<css_motion::Track<V>> {
    let frames: Vec<_> = frames
        .iter()
        .filter_map(|(o, s)| Some((*o, get(s)?, css_motion::keyframe_timing(s))))
        .collect();
    (!frames.is_empty()).then_some(css_motion::Track { frames })
}

/// `style` as it shows now: its transitions under way (each property from
/// where it was when it changed) and its running animations over them.
/// `None` when nothing moves it. Asks for frames only while something
/// moves. `inherited` is the colour it inherits.
fn moved(
    ctx: &egui::Context,
    node: &VNode,
    style: &Style,
    inherited: Color32,
    cx: &Cx,
) -> Option<Style> {
    if node.id & MEASURE_ID != 0 {
        return None;
    }
    let now = ctx.input(|i| i.time);
    let reduced = crate::motion::reduced(ctx);
    let font = 14.0;
    let spec = |p: &str| {
        (!reduced && style.transition.is_some())
            .then(|| css_motion::transition(style, p))
            .flatten()
    };
    let opacity_of = |s: &Style| s.opacity.as_deref().and_then(css::opacity).unwrap_or(1.0);
    let xf_of = |s: &Style| {
        s.transform
            .as_deref()
            .map(|t| Xf::parse(t, font))
            .unwrap_or_default()
    };
    let color_of = |s: &Style| cx.color(&s.color).unwrap_or(inherited);
    let back_of = |s: &Style| {
        cx.color(&s.background_color)
            .unwrap_or(Color32::TRANSPARENT)
    };
    let from = node.from.as_deref();
    let anims: Vec<css_motion::Animation> = if style.animation.is_some() && !cx.keyframes.is_empty()
    {
        css_motion::animations(style)
            .into_iter()
            .filter(|a| cx.keyframes.get(&a.name).is_some_and(|f| !f.is_empty()))
            .collect()
    } else {
        Vec::new()
    };
    let mut wake = None;
    let out = with_motion(ctx, node.id, |m| {
        if m.anim_gen != node.anim_gen {
            m.anim_gen = node.anim_gen;
            m.clock.reset();
        }
        let mut out: Option<Style> = None;
        let target = opacity_of(style);
        let o = step(
            &mut m.opacity,
            target,
            from.map(opacity_of),
            spec("opacity").as_ref(),
            now,
            &mut wake,
        );
        if o != target {
            out.get_or_insert_with(|| style.clone()).opacity = Some(o.to_string());
        }
        let target = xf_of(style);
        let x = step(
            &mut m.transform,
            target,
            from.map(xf_of),
            spec("transform").as_ref(),
            now,
            &mut wake,
        );
        if x != target {
            out.get_or_insert_with(|| style.clone()).transform = Some(x.css());
        }
        let target = color_of(style);
        let c = step(
            &mut m.color,
            target,
            from.map(color_of),
            spec("color").as_ref(),
            now,
            &mut wake,
        );
        if c != target {
            out.get_or_insert_with(|| style.clone()).color = Some(rgba(c));
        }
        let target = back_of(style);
        let b = step(
            &mut m.background,
            target,
            from.map(back_of),
            spec("background-color").as_ref(),
            now,
            &mut wake,
        );
        if b != target {
            out.get_or_insert_with(|| style.clone()).background_color = Some(rgba(b));
        }
        if !anims.is_empty() {
            let entries = css_motion::moments_without_wake(ctx, &mut m.clock, &anims);
            let base = out.clone().unwrap_or_else(|| style.clone());
            let own_opacity = opacity_of(&base);
            let own_xf = xf_of(&base);
            let own_color = color_of(&base);
            let own_back = back_of(&base);
            let own_pos = base
                .background_position
                .as_deref()
                .and_then(|v| BgPos::parse(v, font, cx.viewport))
                .unwrap_or(BgPos {
                    x: (0.0, false),
                    y: (0.0, false),
                });
            for (a, (moment, base_wake, is_reverse)) in anims.iter().zip(entries) {
                let Some(moment) = moment else {
                    if let Some(bw) = base_wake {
                        wake = Some(wake.map_or(bw, |w: f64| w.min(bw)));
                    }
                    continue;
                };
                let Some(frames) = cx.keyframes.get(&a.name).filter(|f| !f.is_empty()) else {
                    continue;
                };
                let p = moment.progress;
                let s = out.get_or_insert_with(|| base.clone());
                let mut activity = css_motion::TrackActivity::Constant;
                if let Some(t) = track(frames, |f| f.opacity.as_deref().and_then(css::opacity)) {
                    activity = activity.merge(t.activity(p, &own_opacity, is_reverse));
                    s.opacity = Some(t.at(p, &own_opacity, &a.timing).to_string());
                }
                if let Some(t) = track(frames, |f| {
                    f.transform.as_deref().map(|v| Xf::parse(v, font))
                }) {
                    activity = activity.merge(t.activity(p, &own_xf, is_reverse));
                    s.transform = Some(t.at(p, &own_xf, &a.timing).css());
                }
                if let Some(t) = track(frames, |f| cx.color(&f.color)) {
                    activity = activity.merge(t.activity(p, &own_color, is_reverse));
                    s.color = Some(rgba(t.at(p, &own_color, &a.timing)));
                }
                if let Some(t) = track(frames, |f| cx.color(&f.background_color)) {
                    activity = activity.merge(t.activity(p, &own_back, is_reverse));
                    s.background_color = Some(rgba(t.at(p, &own_back, &a.timing)));
                }
                if let Some(t) = track(frames, |f| {
                    f.background_position
                        .as_deref()
                        .and_then(|v| BgPos::parse(v, font, cx.viewport))
                }) {
                    activity = activity.merge(t.activity(p, &own_pos, is_reverse));
                    s.background_position = Some(t.at(p, &own_pos, &a.timing).css());
                } else if let Some(t) = track(frames, |f| f.background_position.clone().map(BgList))
                {
                    // One position per layer (a list): blended entry by entry.
                    let own = BgList(base.background_position.clone().unwrap_or_default());
                    activity = activity.merge(t.activity(p, &own, is_reverse));
                    s.background_position = Some(t.at(p, &own, &a.timing).0);
                }
                if let Some(t) = track(frames, |f| f.background_size.clone().map(BgList)) {
                    let own = BgList(base.background_size.clone().unwrap_or_default());
                    activity = activity.merge(t.activity(p, &own, is_reverse));
                    s.background_size = Some(t.at(p, &own, &a.timing).0);
                }
                if let Some(bw) = base_wake {
                    let next = match activity {
                        css_motion::TrackActivity::Constant => None,
                        css_motion::TrackActivity::Holding(delta) => {
                            Some((f64::from(delta) * a.seconds).max(bw))
                        }
                        css_motion::TrackActivity::Moving => Some(bw),
                    };
                    if let Some(d) = next {
                        wake = Some(wake.map_or(d, |w: f64| w.min(d)));
                    }
                }
            }
        }
        out
    });
    css_motion::wake(ctx, wake);
    out
}

/// A width or height of plugin element `node` that its style transitions
/// (`width .3s`): where it is on its way to `target` points.
fn moved_length(
    ctx: &egui::Context,
    node: &VNode,
    style: &Style,
    property: &str,
    target: Option<f32>,
) -> Option<f32> {
    let target = target?;
    if node.id & MEASURE_ID != 0 || style.transition.is_none() {
        return Some(target);
    }
    let spec = (!crate::motion::reduced(ctx))
        .then(|| css_motion::transition(style, property))
        .flatten();
    let now = ctx.input(|i| i.time);
    let mut wake = None;
    let value = with_motion(ctx, node.id, |m| {
        let slot = if property == "width" {
            &mut m.width
        } else {
            &mut m.height
        };
        step(slot, target, None, spec.as_ref(), now, &mut wake)
    });
    css_motion::wake(ctx, wake);
    Some(value)
}

/// A box's fill and border drawn by hand, turned `rot` radians about its
/// centre, each side (top, right, bottom, left) in its own colour: the ring
/// of a CSS spinner (`border-radius: 50%`, a bright `border-top-color`,
/// `animation: spin 1s linear infinite`) turns as in a browser. A round box
/// is a circle whose sides are its quarters; any other is its rectangle
/// (corners of a turned box are not rounded).
/// A hand-drawn box's border: each side's width and colour, and the dash
/// and gap lengths of a `dashed` or `dotted` one.
#[derive(Clone, Copy)]
struct Edges {
    widths: [f32; 4],
    colours: [Color32; 4],
    dash: Option<(f32, f32)>,
}

/// The outline of `q` with per-corner radii `[nw, ne, se, sw]`, clockwise from
/// the top-left corner's arc.
fn rounded_points(q: Rect, radii: [f32; 4]) -> Vec<Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let mut r = radii.map(|x| x.max(0.0));
    let (w, h) = (q.width().max(0.0), q.height().max(0.0));
    if w > 0.0 && h > 0.0 {
        let mut scale = 1.0f32;
        for (sum, limit) in [
            (r[0] + r[1], w),
            (r[3] + r[2], w),
            (r[0] + r[3], h),
            (r[1] + r[2], h),
        ] {
            if sum > limit && sum > 0.0 {
                scale = scale.min(limit / sum);
            }
        }
        if scale < 1.0 {
            for x in &mut r {
                *x *= scale;
            }
        }
    }
    if r.iter().all(|&x| x <= 0.01) {
        return vec![
            q.left_top(),
            q.right_top(),
            q.right_bottom(),
            q.left_bottom(),
        ];
    }
    let corners = [
        (q.left_top(), vec2(r[0], r[0]), PI, r[0]),
        (q.right_top(), vec2(-r[1], r[1]), PI + FRAC_PI_2, r[1]),
        (q.right_bottom(), vec2(-r[2], -r[2]), 0.0, r[2]),
        (q.left_bottom(), vec2(r[3], -r[3]), FRAC_PI_2, r[3]),
    ];
    let mut points = Vec::with_capacity(64);
    for (pt, off, begin, rad) in corners {
        if rad <= 0.01 {
            points.push(pt);
        } else {
            let steps = ((rad * 0.75).ceil() as usize).clamp(12, 32);
            let c = pt + off;
            for i in 0..=steps {
                let a = begin + FRAC_PI_2 * i as f32 / steps as f32;
                points.push(c + vec2(a.cos(), a.sin()) * rad);
            }
        }
    }
    points
}

fn box_shape(
    r: Rect,
    radii: [f32; 4],
    fill: Option<Color32>,
    edges: Option<Edges>,
    rot: f32,
) -> egui::Shape {
    let border = edges.map(|e| (e.widths[0], e.colours));
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
    let mut shapes = Vec::new();
    let c = r.center();
    let all_same = (radii[0] - radii[1]).abs() < 0.01
        && (radii[1] - radii[2]).abs() < 0.01
        && (radii[2] - radii[3]).abs() < 0.01;
    let round = all_same
        && (r.width() - r.height()).abs() < 1.0
        && radii[0] >= r.width().min(r.height()) / 2.0 - 0.5;
    if round {
        let outer = r.width().min(r.height()) / 2.0;
        if let Some(f) = fill {
            shapes.push(egui::Shape::circle_filled(c, outer, f));
        }
        if let Some((w, colours)) = border {
            let mid = (outer - w / 2.0).max(0.0);
            if colours.iter().all(|k| *k == colours[0]) {
                shapes.push(egui::Shape::circle_stroke(
                    c,
                    mid,
                    Stroke::new(w, colours[0]),
                ));
            } else {
                // Screen angles grow clockwise (y points down): the top side
                // is centred at -90 degrees. Neighbouring sides of one colour
                // are one arc, so the ring only breaks where colours change.
                let first = (0..4)
                    .find(|&s| colours[s] != colours[(s + 3) % 4])
                    .unwrap_or(0);
                let mut side = first;
                loop {
                    let colour = colours[side];
                    let mut quarters = 1;
                    while quarters < 4 && colours[(side + quarters) % 4] == colour {
                        quarters += 1;
                    }
                    let begin = -FRAC_PI_2 - FRAC_PI_4 + side as f32 * FRAC_PI_2 + rot;
                    let steps = 12 * quarters;
                    let points: Vec<Pos2> = (0..=steps)
                        .map(|i| {
                            let a = begin + FRAC_PI_2 * i as f32 / 12.0;
                            c + vec2(a.cos(), a.sin()) * mid
                        })
                        .collect();
                    shapes.push(egui::Shape::line(points, Stroke::new(w, colour)));
                    side = (side + quarters) % 4;
                    if side == first {
                        break;
                    }
                }
            }
        }
        return egui::Shape::Vec(shapes);
    }
    let uniform_solid_edge = edges.is_none_or(|e| {
        e.dash.is_none()
            && e.widths.iter().all(|w| *w == e.widths[0])
            && e.colours.iter().all(|col| *col == e.colours[0])
    });
    if rot == 0.0 && uniform_solid_edge {
        let cr = corners_u8(radii);
        if let Some(f) = fill {
            shapes.push(egui::Shape::rect_filled(r, cr, f));
        }
        if let Some(e) = edges
            && e.widths[0] > 0.0
            && e.colours[0].a() > 0
        {
            shapes.push(egui::Shape::rect_stroke(
                r,
                cr,
                Stroke::new(e.widths[0], e.colours[0]),
                egui::StrokeKind::Inside,
            ));
        }
        return egui::Shape::Vec(shapes);
    }
    let turn = egui::emath::Rot2::from_angle(rot);
    let at = |p: Pos2| c + turn * (p - c);
    let corners = |q: Rect| {
        [
            q.left_top(),
            q.right_top(),
            q.right_bottom(),
            q.left_bottom(),
        ]
        .map(at)
    };
    if let Some(f) = fill {
        let outline: Vec<Pos2> = rounded_points(r, radii).into_iter().map(at).collect();
        shapes.push(egui::Shape::convex_polygon(outline, f, Stroke::NONE));
    }
    let Some(e) = edges else {
        return egui::Shape::Vec(shapes);
    };
    let [t, rt, b, l] = e.widths;
    if e.widths.iter().any(|w| *w != t) {
        // Sides of their own widths (a CSS triangle: a box with no size,
        // `border: 10px solid transparent; border-top-color: #111;
        // border-bottom: 0`): each side is the trapezoid between the outer
        // and the inner corners.
        let outer = corners(r);
        let inner = corners(Rect::from_min_max(
            r.min + vec2(l, t),
            egui::pos2(
                (r.max.x - rt).max(r.min.x + l),
                (r.max.y - b).max(r.min.y + t),
            ),
        ));
        for side in 0..4 {
            let colour = e.colours[side];
            if e.widths[side] <= 0.0 || colour.a() == 0 {
                continue;
            }
            let next = (side + 1) % 4;
            shapes.push(egui::Shape::convex_polygon(
                vec![outer[side], outer[next], inner[next], inner[side]],
                colour,
                Stroke::NONE,
            ));
        }
        return egui::Shape::Vec(shapes);
    }
    let w = t;
    let any_radius = radii.iter().any(|&x| x > 0.0);
    if (any_radius || e.dash.is_some()) && e.colours.iter().all(|k| *k == e.colours[0]) {
        let mut path: Vec<Pos2> =
            rounded_points(r.shrink(w / 2.0), radii.map(|x| (x - w / 2.0).max(0.0)))
                .into_iter()
                .map(at)
                .collect();
        let stroke = Stroke::new(w, e.colours[0]);
        match e.dash {
            Some((dash, gap)) => {
                path.push(path[0]);
                shapes.extend(egui::Shape::dashed_line(&path, stroke, dash, gap));
            }
            None => shapes.push(egui::Shape::closed_line(path, stroke)),
        }
        return egui::Shape::Vec(shapes);
    }
    let k = corners(r.shrink(w / 2.0));
    for side in 0..4 {
        shapes.push(egui::Shape::line_segment(
            [k[side], k[(side + 1) % 4]],
            Stroke::new(w, e.colours[side]),
        ));
    }
    egui::Shape::Vec(shapes)
}

/// The first `url(...)` in a background value (ASCII case-insensitive, handling
/// quoted strings and balanced parentheses).
fn background_url(value: &str) -> Option<&str> {
    let at = css::find_ignore_ascii_case(value, "url(")?;
    let open = at + 3;
    let rest = &value[open + 1..];
    let trimmed = rest.trim_start();
    if let Some(q) = trimmed
        .as_bytes()
        .first()
        .copied()
        .filter(|&b| b == b'"' || b == b'\'')
    {
        let body = &trimmed[1..];
        let end = body.find(q as char)?;
        return Some(&body[..end]);
    }
    let close = css::matching_paren(value, open)?;
    Some(value[open + 1..close].trim())
}

#[derive(Clone)]
enum CachedBgSource {
    Uri(String),
    Bytes(String, egui::load::Bytes),
}

struct BgSourceCacheEntry {
    url: String,
    color: Option<Color32>,
    source: Option<CachedBgSource>,
}

const BG_SOURCE_CACHE_CAP: usize = 128;

thread_local! {
    static BG_SOURCE_CACHE: std::cell::RefCell<Vec<BgSourceCacheEntry>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn cached_bg_source(url: &str, text_color: Color32) -> Option<CachedBgSource> {
    let trimmed = url.trim();
    let color_key = trimmed.starts_with('<').then_some(text_color);
    BG_SOURCE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(entry) = cache
            .iter()
            .find(|e| e.url.as_str() == trimmed && e.color == color_key)
        {
            return entry.source.clone();
        }
        let parsed = source_of(trimmed, text_color).map(|src| match src {
            ImageSource::Uri(u) => CachedBgSource::Uri(u),
            ImageSource::Bytes(u, b) => {
                let shared: std::sync::Arc<[u8]> = b.into();
                CachedBgSource::Bytes(u, egui::load::Bytes::Shared(shared))
            }
        });
        if cache.len() >= BG_SOURCE_CACHE_CAP {
            cache.drain(..BG_SOURCE_CACHE_CAP / 2);
        }
        cache.push(BgSourceCacheEntry {
            url: trimmed.to_string(),
            color: color_key,
            source: parsed.clone(),
        });
        parsed
    })
}

/// Parse CSS `background-repeat` into `(repeat_x, repeat_y)`.
pub(crate) fn parse_bg_repeat(value: Option<&str>) -> (bool, bool) {
    let Some(raw) = value else {
        return (true, true);
    };
    let clean = raw.trim().trim_end_matches("!important").trim();
    let first = css::split_top_iter(clean, ',').next().unwrap_or("").trim();
    let first = first.trim_end_matches("!important").trim();
    let mut words = css::words_iter(first);
    let Some(w0) = words.next() else {
        return (true, true);
    };
    if let Some(w1) = words.next() {
        let axis = |w: &str| !w.eq_ignore_ascii_case("no-repeat");
        return (axis(w0), axis(w1));
    }
    if w0.eq_ignore_ascii_case("no-repeat") {
        (false, false)
    } else if w0.eq_ignore_ascii_case("repeat-x") {
        (true, false)
    } else if w0.eq_ignore_ascii_case("repeat-y") {
        (false, true)
    } else {
        (true, true)
    }
}

/// Resolves full CSS 1/2/3/4-value `background-position` (stripping
/// `!important`, supporting `center left`/`center right`, `right 10px bottom
/// 20px`, negative offsets, `%`, `em`/`rem`/`vw`/`vh`, and `calc()`) into an
/// `(x, y)` offset in points inside `box_size` for a layer of `img_size`.
pub(crate) fn resolve_bg_position(
    pos_prop: Option<&str>,
    box_size: Vec2,
    img_size: Vec2,
    font: f32,
    viewport: [f32; 2],
) -> Vec2 {
    let free_x = box_size.x - img_size.x;
    let free_y = box_size.y - img_size.y;
    let Some(raw) = pos_prop else {
        return Vec2::ZERO;
    };
    let clean = raw.trim().trim_end_matches("!important").trim();
    if clean.is_empty() {
        return Vec2::ZERO;
    }
    let toks: Vec<&str> = css::words_iter(clean).collect();
    if toks.is_empty() {
        return Vec2::ZERO;
    }
    let is_h = |s: &str| s.eq_ignore_ascii_case("left") || s.eq_ignore_ascii_case("right");
    let is_v = |s: &str| s.eq_ignore_ascii_case("top") || s.eq_ignore_ascii_case("bottom");
    let is_c = |s: &str| s.eq_ignore_ascii_case("center");
    let is_kw = |s: &str| is_h(s) || is_v(s) || is_c(s);
    let eval_len = |s: &str, free: f32| -> f32 {
        css::length(s, font, free, viewport)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let eval_axis_simple = |s: &str, free: f32| -> f32 {
        if s.eq_ignore_ascii_case("left") || s.eq_ignore_ascii_case("top") {
            0.0
        } else if s.eq_ignore_ascii_case("center") {
            free * 0.5
        } else if s.eq_ignore_ascii_case("right") || s.eq_ignore_ascii_case("bottom") {
            free
        } else {
            eval_len(s, free)
        }
    };

    match toks.as_slice() {
        [a] => {
            if is_v(a) {
                vec2(free_x * 0.5, eval_axis_simple(a, free_y))
            } else {
                vec2(eval_axis_simple(a, free_x), free_y * 0.5)
            }
        }
        [a, b] => {
            // `top left`, `bottom center`, `center left`, `center right` swap axes.
            let (px, py) = if is_v(a) || is_h(b) { (b, a) } else { (a, b) };
            vec2(eval_axis_simple(px, free_x), eval_axis_simple(py, free_y))
        }
        _ => {
            // 3- or 4-value edge-offset syntax (`right 10px bottom 20px`,
            // `center bottom 20px`, `right 10px center`, `bottom 20px right 10px`).
            let mut x: Option<f32> = None;
            let mut y: Option<f32> = None;
            let mut i = 0;
            while i < toks.len() {
                let tok = toks[i];
                if tok.eq_ignore_ascii_case("left") {
                    let off = toks
                        .get(i + 1)
                        .filter(|next| !is_kw(next))
                        .map(|next| {
                            i += 1;
                            eval_len(next, free_x)
                        })
                        .unwrap_or(0.0);
                    x = Some(off);
                } else if tok.eq_ignore_ascii_case("right") {
                    let off = toks
                        .get(i + 1)
                        .filter(|next| !is_kw(next))
                        .map(|next| {
                            i += 1;
                            eval_len(next, free_x)
                        })
                        .unwrap_or(0.0);
                    x = Some(free_x - off);
                } else if tok.eq_ignore_ascii_case("top") {
                    let off = toks
                        .get(i + 1)
                        .filter(|next| !is_kw(next))
                        .map(|next| {
                            i += 1;
                            eval_len(next, free_y)
                        })
                        .unwrap_or(0.0);
                    y = Some(off);
                } else if tok.eq_ignore_ascii_case("bottom") {
                    let off = toks
                        .get(i + 1)
                        .filter(|next| !is_kw(next))
                        .map(|next| {
                            i += 1;
                            eval_len(next, free_y)
                        })
                        .unwrap_or(0.0);
                    y = Some(free_y - off);
                } else if is_c(tok) {
                    if x.is_none() && (i == 0 || y.is_some()) {
                        x = Some(free_x * 0.5);
                    } else if y.is_none() {
                        y = Some(free_y * 0.5);
                    }
                } else if x.is_none() {
                    x = Some(eval_len(tok, free_x));
                } else if y.is_none() {
                    y = Some(eval_len(tok, free_y));
                }
                i += 1;
            }
            vec2(x.unwrap_or(free_x * 0.5), y.unwrap_or(free_y * 0.5))
        }
    }
}

/// Paint a `url()` background image into `rect` at the painter slot `idx`
/// (so it sits under the element's content): `background-size`
/// (`cover`/`contain`/lengths), `background-position` (keywords, `%`, px:
/// sprite sheets), `background-repeat`, rounded clipping, nearest filtering
/// for `image-rendering: pixelated`, and the element's rotation.
fn paint_background(
    ui: &egui::Ui,
    idx: egui::layers::ShapeIdx,
    rect: Rect,
    style: &Style,
    rot: f32,
    corners: CornerRadius,
    cx: &Cx,
) {
    let Some(value) = style.background_image.as_deref() else {
        return;
    };
    let value = css::resolve_vars_cow(value, cx.vars);
    let Some(url) = background_url(&value) else {
        return;
    };
    let size_cow = style
        .background_size
        .as_deref()
        .map(|v| css::resolve_vars_cow(v, cx.vars));
    let pos_cow = style
        .background_position
        .as_deref()
        .map(|v| css::resolve_vars_cow(v, cx.vars));
    let rep_cow = style
        .background_repeat
        .as_deref()
        .map(|v| css::resolve_vars_cow(v, cx.vars));
    let nearest = style
        .image_rendering
        .as_deref()
        .is_some_and(|r| r.contains("pixel") || r.contains("crisp"));
    let blur = style
        .filter
        .as_deref()
        .map(|f| css::resolve_vars_cow(f, cx.vars))
        .and_then(|f| blur_radius(&f).and_then(|r| css::length(r, 14.0, 0.0, cx.viewport)))
        .unwrap_or(0.0);
    paint_url_into(
        ui,
        idx,
        rect,
        url,
        size_cow.as_deref(),
        pos_cow.as_deref(),
        rep_cow.as_deref(),
        nearest,
        blur,
        rot,
        corners,
        cx.viewport,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_url_into(
    ui: &egui::Ui,
    idx: egui::layers::ShapeIdx,
    rect: Rect,
    url: &str,
    size_prop: Option<&str>,
    pos_prop: Option<&str>,
    repeat_prop: Option<&str>,
    nearest: bool,
    blur: f32,
    rot: f32,
    corners: CornerRadius,
    viewport: [f32; 2],
) {
    let Some(source) = cached_bg_source(url, ui.visuals().text_color()) else {
        return;
    };
    let image = match source {
        CachedBgSource::Uri(uri) => egui::Image::new(uri),
        CachedBgSource::Bytes(uri, bytes) => {
            track_dynamic_image(ui.ctx(), &uri);
            egui::Image::from_bytes(uri, bytes)
        }
    }
    .texture_options(if nearest {
        egui::TextureOptions::NEAREST
    } else {
        egui::TextureOptions::LINEAR
    });
    let texture = match image.load_for_size(ui.ctx(), rect.size()) {
        Ok(egui::load::TexturePoll::Ready { texture }) => texture,
        Ok(egui::load::TexturePoll::Pending { .. }) => {
            if !crate::theme::unseen(ui.ctx()) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }
        Err(_) => return,
    };
    let natural = texture.size;
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return;
    }
    let font = 14.0;
    let size_v = size_prop
        .unwrap_or("auto")
        .trim()
        .trim_end_matches("!important")
        .trim();
    let size = if size_v.eq_ignore_ascii_case("cover") {
        natural * (rect.width() / natural.x).max(rect.height() / natural.y)
    } else if size_v.eq_ignore_ascii_case("contain") {
        natural * (rect.width() / natural.x).min(rect.height() / natural.y)
    } else {
        let mut parts = css::words_iter(size_v);
        let w = parts
            .next()
            .and_then(|w| css::length(w, font, rect.width(), viewport));
        let h = parts
            .next()
            .and_then(|h| css::length(h, font, rect.height(), viewport));
        match (w, h) {
            (Some(w), Some(h)) => vec2(w, h),
            (Some(w), None) => vec2(w, w * natural.y / natural.x),
            (None, Some(h)) => vec2(h * natural.x / natural.y, h),
            (None, None) => natural,
        }
    };
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let pos_off = resolve_bg_position(pos_prop, rect.size(), size, font, viewport);
    let (x, y) = (pos_off.x, pos_off.y);
    let (repeat_x, repeat_y) = parse_bg_repeat(repeat_prop);
    let tint = Color32::WHITE.gamma_multiply(ui.opacity());
    // `filter: blur()`: a copy scaled down to about one texel per blur
    // radius, drawn with linear filtering (spinny-cover's backdrop).
    let texture_id = if blur >= 1.0 {
        blurred(
            ui.ctx(),
            image.source(ui.ctx()).uri().unwrap_or_default(),
            size,
            blur,
        )
        .unwrap_or(texture.id)
    } else {
        texture.id
    };
    let mut mesh = egui::Mesh::with_texture(texture_id);
    let origin_x = rect.min.x + x;
    let origin_y = rect.min.y + y;
    let (kx0, kx1) = if repeat_x && size.x >= 1.0 {
        let first = ((rect.min.x - origin_x) / size.x).floor() as i32;
        let last = ((rect.max.x - origin_x) / size.x).ceil() as i32;
        (first, last.min(first.saturating_add(256)))
    } else {
        (0, 1)
    };
    let (ky0, ky1) = if repeat_y && size.y >= 1.0 {
        let first = ((rect.min.y - origin_y) / size.y).floor() as i32;
        let last = ((rect.max.y - origin_y) / size.y).ceil() as i32;
        (first, last.min(first.saturating_add(256)))
    } else {
        (0, 1)
    };
    let mut tiles = 0usize;
    'tiles: for ky in ky0..ky1 {
        let ty = origin_y + ky as f32 * size.y;
        for kx in kx0..kx1 {
            if tiles >= 1024 {
                break 'tiles;
            }
            let tx = origin_x + kx as f32 * size.x;
            let img = Rect::from_min_size(Pos2::new(tx, ty), size);
            let clip = img.intersect(rect);
            if clip.width() <= 0.0 || clip.height() <= 0.0 {
                continue;
            }
            let uv = Rect::from_min_max(
                Pos2::new(
                    (clip.min.x - img.min.x) / size.x,
                    (clip.min.y - img.min.y) / size.y,
                ),
                Pos2::new(
                    (clip.max.x - img.min.x) / size.x,
                    (clip.max.y - img.min.y) / size.y,
                ),
            );
            mesh.add_rect_with_uv(clip, uv, tint);
            tiles += 1;
        }
    }
    if mesh.is_empty() {
        return;
    }
    if rot != 0.0 {
        let c = rect.center();
        let rotation = egui::emath::Rot2::from_angle(rot);
        for v in &mut mesh.vertices {
            v.pos = c + rotation * (v.pos - c);
        }
    }
    if corners != CornerRadius::ZERO {
        mesh = plugin_dom::clip_mesh_rounded(&mesh, rect, corners);
    }
    if let Some((cr, cc)) = OVERFLOW_CLIP.with(|c| c.get()) {
        mesh = plugin_dom::clip_mesh_rounded(&mesh, cr, cc);
    }
    if !mesh.is_empty() {
        ui.painter().set(idx, egui::Shape::mesh(mesh));
    }
}

/// Paint a `url(...)` page background image honoring `background-size`,
/// `background-position`, `background-repeat`, and rounded corners.
pub(crate) fn paint_url_background(
    ui: &egui::Ui,
    rect: Rect,
    url: &str,
    size: Option<&str>,
    position: Option<&str>,
    repeat: Option<&str>,
    corners: CornerRadius,
) {
    let idx = ui.painter().add(egui::Shape::Noop);
    paint_url_into(
        ui,
        idx,
        rect,
        url,
        size,
        position,
        repeat,
        false,
        0.0,
        0.0,
        corners,
        plugin_dom::viewport(),
    );
}

/// Parses an SVG document's intrinsic `(width, height)` in CSS pixels from its
/// root `<svg ...>` opening tag (`width`/`height` attributes, falling back to
/// `viewBox="minX minY w h"` when omitted or percentage-based).
pub(crate) fn svg_intrinsic_size(bytes: &[u8]) -> Option<Vec2> {
    let text = std::str::from_utf8(bytes).ok()?;
    let start = text.find("<svg")?;
    let rest = &text[start..];
    let end = rest.find('>')?;
    let tag = &rest[..end];

    let attr = |name: &str| -> Option<&str> {
        let bytes = tag.as_bytes();
        let nb = name.as_bytes();
        let mut i = 0;
        while i + nb.len() < bytes.len() {
            if bytes[i..i + nb.len()].eq_ignore_ascii_case(nb)
                && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            {
                let mut j = i + nb.len();
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'=' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                        let q = bytes[j];
                        let val_start = j + 1;
                        if let Some(rel) = tag[val_start..].find(q as char) {
                            return Some(tag[val_start..val_start + rel].trim());
                        }
                    }
                }
            }
            i += 1;
        }
        None
    };

    let parse_px = |raw: &str| -> Option<f32> {
        let s = raw.trim();
        if s.ends_with('%') {
            return None;
        }
        let num = s.strip_suffix("px").unwrap_or(s).trim();
        num.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.0)
    };

    let vb = attr("viewBox").and_then(|v| {
        let nums: Vec<f32> = v
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        (nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0).then_some(Vec2::new(nums[2], nums[3]))
    });

    let w = attr("width").and_then(parse_px);
    let h = attr("height").and_then(parse_px);
    match (w, h, vb) {
        (Some(w), Some(h), _) => Some(Vec2::new(w, h)),
        (Some(w), None, Some(v)) => Some(Vec2::new(w, w * v.y / v.x)),
        (None, Some(h), Some(v)) => Some(Vec2::new(h * v.x / v.y, h)),
        (None, None, Some(v)) => Some(v),
        _ => None,
    }
}

/// Paint a `content: url(...)` pseudo-element image (such as a
/// `data:image/svg+xml,...` logo) directly onto `painter`, computing its
/// target rect from the image's intrinsic size and applying optional
/// rotation in radians. Never locks `plugin_dom::STATE`, so it is safe to
/// call while `plugin_dom` holds its state borrow.
#[expect(clippy::too_many_arguments)]
pub(crate) fn paint_content_image(
    painter: &egui::Painter,
    ctx: &egui::Context,
    url: &str,
    text_color: Color32,
    explicit_size: [Option<f32>; 2],
    scale: f32,
    rot: f32,
    place: impl FnOnce(Vec2) -> Rect,
) {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.starts_with('<') {
        return;
    }
    let Some(source) = cached_bg_source(trimmed, text_color) else {
        return;
    };
    let svg_nat = match &source {
        CachedBgSource::Bytes(_, bytes) => svg_intrinsic_size(bytes),
        CachedBgSource::Uri(_) => None,
    };
    let image = match source {
        CachedBgSource::Uri(uri) => egui::Image::new(uri),
        CachedBgSource::Bytes(uri, bytes) => {
            track_dynamic_image(ctx, &uri);
            egui::Image::from_bytes(uri, bytes)
        }
    }
    .texture_options(egui::TextureOptions::LINEAR);
    let hint_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let hint_base = match (explicit_size, svg_nat) {
        ([Some(iw), Some(ih)], _) => Vec2::new(iw, ih),
        ([Some(iw), None], Some(sn)) => Vec2::new(iw, iw * sn.y / sn.x),
        ([None, Some(ih)], Some(sn)) => Vec2::new(ih * sn.x / sn.y, ih),
        ([None, None], Some(sn)) => sn,
        ([Some(iw), None], None) => Vec2::splat(iw),
        ([None, Some(ih)], None) => Vec2::splat(ih),
        ([None, None], None) => Vec2::splat(256.0),
    };
    let hint = (hint_base * hint_scale).clamp(Vec2::splat(16.0), Vec2::splat(2048.0));
    let texture = match image.load_for_size(ctx, hint) {
        Ok(egui::load::TexturePoll::Ready { texture }) => texture,
        Ok(egui::load::TexturePoll::Pending { .. }) => {
            if !crate::theme::unseen(ctx) {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }
        Err(_) => return,
    };
    let natural = svg_nat.unwrap_or(texture.size);
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return;
    }
    let rect = place(natural);
    if !rect.is_positive() || !rect.intersects(painter.clip_rect()) {
        return;
    }
    let mut mesh = egui::Mesh::with_texture(texture.id);
    mesh.add_rect_with_uv(
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE.gamma_multiply(painter.opacity()),
    );
    if rot.abs() > 1e-4 {
        let c = rect.center();
        let rotation = egui::emath::Rot2::from_angle(rot);
        for v in &mut mesh.vertices {
            v.pos = c + rotation * (v.pos - c);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Paint the `url()` image of `style`'s background into `rect` (an anchor's
/// box or `::before` layer), sized and placed as the style says, clipped to
/// `style.border_radius` or `fallback_corners` when unset/inherited.
pub(crate) fn paint_style_image_rounded(
    ui: &egui::Ui,
    rect: Rect,
    style: &Style,
    fallback_corners: CornerRadius,
) {
    let vars = plugin_dom::vars();
    let none = BTreeMap::new();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &none,
    };
    let corners = style
        .border_radius
        .as_deref()
        .map(|r| {
            let resolved = css::resolve_vars_cow(r, cx.vars);
            let clean = resolved.trim().trim_end_matches("!important").trim();
            if clean.eq_ignore_ascii_case("inherit") {
                fallback_corners
            } else {
                corners_u8(parse_corners_f32(
                    clean,
                    rect.width(),
                    rect.height(),
                    14.0,
                    cx.viewport,
                ))
            }
        })
        .unwrap_or(fallback_corners);
    let idx = ui.painter().add(egui::Shape::Noop);
    paint_background(ui, idx, rect, style, 0.0, corners, &cx);
}

/// `filter`/`backdrop-filter` `blur(...)` radius in points.
pub(crate) fn blur_points(filter: &str, viewport: [f32; 2]) -> Option<f32> {
    let r = blur_radius(filter)?;
    css::length(r, 14.0, 0.0, viewport).filter(|r| *r >= 1.0)
}

/// A blurred copy of an image egui has loaded (see [`blurred`]).
pub(crate) fn blurred_texture(
    ctx: &egui::Context,
    uri: &str,
    size: Vec2,
    radius: f32,
) -> Option<egui::TextureId> {
    blurred(ctx, uri, size, radius)
}

/// Parse 1 to 4 CSS `border-radius` values (`px`, `em`, `%`, `calc(...)`,
/// ignoring the elliptical `/` tail) into `[nw, ne, se, sw]` radii in points.
fn parse_corners_f32(resolved: &str, w: f32, h: f32, font: f32, viewport: [f32; 2]) -> [f32; 4] {
    let v = resolved
        .trim()
        .trim_end_matches("!important")
        .trim()
        .split('/')
        .next()
        .unwrap_or("")
        .trim();
    let mut vals = [0.0f32; 4];
    let mut count = 0usize;
    let short_side = if w > 0.0 && h > 0.0 { w.min(h) } else { 0.0 };
    for tok in css::words_iter(v) {
        let r = if let Some(p) = tok.strip_suffix('%') {
            if short_side > 0.0 {
                p.trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .map_or(0.0, |n| (n / 100.0) * short_side)
            } else {
                0.0
            }
        } else {
            css::length(tok, font, short_side, viewport)
                .filter(|n| n.is_finite())
                .unwrap_or(0.0)
        };
        vals[count] = r.max(0.0);
        count += 1;
        if count == 4 {
            break;
        }
    }
    let mut four = match count {
        1 => [vals[0]; 4],
        2 => [vals[0], vals[1], vals[0], vals[1]],
        3 => [vals[0], vals[1], vals[2], vals[1]],
        4 => vals,
        _ => [0.0; 4],
    };
    if w > 0.0 && h > 0.0 {
        let mut scale = 1.0f32;
        for (sum, limit) in [
            (four[0] + four[1], w),
            (four[3] + four[2], w),
            (four[0] + four[3], h),
            (four[1] + four[2], h),
        ] {
            if sum > limit && sum > 0.0 {
                scale = scale.min(limit / sum);
            }
        }
        if scale < 1.0 {
            for r in &mut four {
                *r *= scale;
            }
        }
    }
    four
}

fn corners_u8(radii: [f32; 4]) -> CornerRadius {
    let q = |r: f32| r.round().clamp(0.0, 255.0) as u8;
    CornerRadius {
        nw: q(radii[0]),
        ne: q(radii[1]),
        se: q(radii[2]),
        sw: q(radii[3]),
    }
}

/// The length inside a `filter`'s `blur(...)`, if any (balanced parens).
fn blur_radius(filter: &str) -> Option<&str> {
    let at = css::find_ignore_ascii_case(filter, "blur(")?;
    let open = at + 4;
    let close = css::matching_paren(filter, open)?;
    Some(filter[open + 1..close].trim())
}

type BlurKey = (String, u32);

const BLURRED_CAP: usize = 32;
const DYNAMIC_IMG_CAP: usize = 256;

/// Bounded LRU cache backed by a small `Vec` (MRU at back, LRU at front).
struct BoundedLru<K, V> {
    entries: Vec<(K, V)>,
    cap: usize,
}

impl<K: PartialEq, V> BoundedLru<K, V> {
    const fn new(cap: usize) -> Self {
        Self {
            entries: Vec::new(),
            cap,
        }
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        let pos = self.entries.iter().position(|(k, _)| k == key)?;
        let last = self.entries.len() - 1;
        if pos != last {
            let entry = self.entries.remove(pos);
            self.entries.push(entry);
        }
        self.entries.last().map(|(_, v)| v)
    }

    fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        }
        self.entries.push((key, value));
        if self.entries.len() > self.cap {
            Some(self.entries.remove(0))
        } else {
            None
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Bounded LRU URI tracker for dynamic `bytes://luna-svg-*` and
/// `bytes://luna-img-*` images so evicted URIs are released via
/// `egui::Context::forget_image`.
struct DynamicImageLru {
    ticks: std::collections::HashMap<String, u64>,
    tick: u64,
    cap: usize,
}

impl DynamicImageLru {
    fn new(cap: usize) -> Self {
        Self {
            ticks: std::collections::HashMap::new(),
            tick: 0,
            cap,
        }
    }

    fn touch(&mut self, uri: &str) -> Option<String> {
        self.tick = self.tick.wrapping_add(1);
        if let Some(t) = self.ticks.get_mut(uri) {
            *t = self.tick;
            return None;
        }
        let evicted = if self.ticks.len() >= self.cap {
            self.ticks
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone())
                .inspect(|old| {
                    self.ticks.remove(old);
                })
        } else {
            None
        };
        self.ticks.insert(uri.to_string(), self.tick);
        evicted
    }
}

thread_local! {
    /// Blurred copies of background images, by URI and texel width (bounded LRU).
    static BLURRED: std::cell::RefCell<BoundedLru<BlurKey, Option<egui::TextureHandle>>> =
        const { std::cell::RefCell::new(BoundedLru::new(BLURRED_CAP)) };
    /// Dynamic `bytes://luna-svg-*` and `bytes://luna-img-*` URIs registered in egui.
    static DYNAMIC_IMAGES: std::cell::RefCell<DynamicImageLru> =
        std::cell::RefCell::new(DynamicImageLru::new(DYNAMIC_IMG_CAP));
}

/// Drops cached blurred `egui::TextureHandle` entries and dynamic image tracking
/// when the `eframe` window and its `egui::Context` are recreated.
pub fn forget_textures() {
    BLURRED.with(|c| c.borrow_mut().clear());
    DYNAMIC_IMAGES.with(|lru| lru.borrow_mut().ticks.clear());
    if let Ok(mut done) = BLUR_DONE.lock() {
        done.clear();
    }
}

fn track_dynamic_image(ctx: &egui::Context, uri: &str) {
    if !uri.starts_with("bytes://luna-svg-") && !uri.starts_with("bytes://luna-img-") {
        return;
    }
    let evicted = DYNAMIC_IMAGES.with(|lru| lru.borrow_mut().touch(uri));
    if let Some(old_uri) = evicted {
        ctx.forget_image(&old_uri);
    }
}

/// Blurred images made off the UI thread, waiting to become textures.
static BLUR_DONE: std::sync::Mutex<Vec<(BlurKey, Option<egui::ColorImage>)>> =
    std::sync::Mutex::new(Vec::new());

/// A copy of image `uri` blurred by `radius` points when drawn at `size`:
/// scaled to about one texel per radius and smoothed, made on a worker
/// thread from the bytes egui already loaded. `None` until it is ready.
fn blurred(ctx: &egui::Context, uri: &str, size: Vec2, radius: f32) -> Option<egui::TextureId> {
    if uri.is_empty() {
        return None;
    }
    let texels = (size.x.max(size.y) / radius).clamp(8.0, 256.0);
    let key: BlurKey = (uri.to_string(), texels.log2().round().exp2() as u32);
    let done: Vec<_> = std::mem::take(&mut *BLUR_DONE.lock().unwrap_or_else(|p| p.into_inner()));
    BLURRED.with(|cache| {
        let mut cache = cache.borrow_mut();
        for (k, img) in done {
            let tex = img.map(|img| {
                ctx.load_texture(
                    format!("luna-blur-{}-{}", k.0, k.1),
                    img,
                    egui::TextureOptions::LINEAR,
                )
            });
            cache.insert(k, tex);
        }
        if let Some(entry) = cache.get(&key) {
            return entry.as_ref().map(egui::TextureHandle::id);
        }
        let Ok(egui::load::BytesPoll::Ready { bytes, .. }) = ctx.try_load_bytes(uri) else {
            return None;
        };
        // Pending: a `None` entry until the worker hands its result over.
        cache.insert(key.clone(), None);
        let bytes = bytes.to_vec();
        let ctx = ctx.clone();
        let side = key.1;
        let spawned = std::thread::Builder::new()
            .name("luna-blur".into())
            .spawn(move || {
                let img = image::load_from_memory(&bytes).ok().map(|img| {
                    let (w, h) = (img.width().max(1), img.height().max(1));
                    let scale = side as f32 / w.max(h) as f32;
                    let small = img.resize_exact(
                        ((w as f32 * scale).round() as u32).max(2),
                        ((h as f32 * scale).round() as u32).max(2),
                        image::imageops::FilterType::Triangle,
                    );
                    let soft = image::imageops::blur(&small.to_rgba8(), 1.0);
                    egui::ColorImage::from_rgba_unmultiplied(
                        [soft.width() as usize, soft.height() as usize],
                        soft.as_raw(),
                    )
                });
                BLUR_DONE
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((key, img));
                ctx.request_repaint();
            });
        if spawned.is_err() {
            return None;
        }
        // Until then the sharp image stands in.
        None
    })
}

/// Set on the id of the copy of an element drawn only to measure it: events,
/// hover and measure reports for such an id are dropped.
pub const MEASURE_ID: u64 = 1 << 62;

/// Some element below has a `width` that is a share of its parent.
fn has_percent_width<'a>(mut nodes: impl Iterator<Item = &'a VNode>) -> bool {
    nodes.any(|n| {
        n.style
            .width
            .as_deref()
            .is_some_and(|w| w.trim().ends_with('%'))
            || has_percent_width(n.children.iter())
    })
}

/// `node` with the shares of the parent's width taken out and ids marked as
/// a measuring copy.
fn without_percent_widths(node: &VNode) -> VNode {
    let mut copy = node.clone();
    copy.id |= MEASURE_ID;
    if copy
        .style
        .width
        .as_deref()
        .is_some_and(|w| w.trim().ends_with('%'))
    {
        copy.style.width = None;
    }
    copy.children = node.children.iter().map(without_percent_widths).collect();
    copy
}

/// The width a box with no width of its own takes: its content's, a child's
/// share of the box's width counting as `auto` (a cycle otherwise), at most
/// the room there is. Drawn once, unseen, in `room`.
fn preferred_width(ui: &mut egui::Ui, node: &VNode, room: Rect, inherit: Inherit, cx: &Cx) -> f32 {
    let copy = without_percent_widths(node);
    let mut probe = ui.new_child(
        UiBuilder::new()
            .id_salt(("luna-probe", node.id))
            .max_rect(room)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    draw(&mut probe, &copy, inherit, cx);
    probe.min_rect().width().min(room.width())
}

/// Which of `[top, right, bottom, left]` margins are explicitly `auto`.
fn margin_sides_auto(style: &Style) -> [bool; 4] {
    let mut auto = [false; 4];
    if let Some(m) = style.margin.as_deref() {
        let words: Vec<&str> = css::words(m);
        let is_auto = |s: &str| s.trim().eq_ignore_ascii_case("auto");
        match words.as_slice() {
            [a] => auto = [is_auto(a); 4],
            [v, h] => auto = [is_auto(v), is_auto(h), is_auto(v), is_auto(h)],
            [t, h, b] => auto = [is_auto(t), is_auto(h), is_auto(b), is_auto(h)],
            [t, r, b, l, ..] => auto = [is_auto(t), is_auto(r), is_auto(b), is_auto(l)],
            [] => {}
        }
    }
    for (idx, side) in [
        &style.margin_top,
        &style.margin_right,
        &style.margin_bottom,
        &style.margin_left,
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(v) = side.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            auto[idx] = v.eq_ignore_ascii_case("auto");
        }
    }
    auto
}

/// Draw an `absolute`/`fixed` element inside `container` at its
/// `top/right/bottom/left` (both of a pair give the size), offset by its
/// transform's translation. Sizes from the last frame place right/bottom
/// anchored, `margin: auto` centred, and percentage-translated elements.
fn positioned(ui: &mut egui::Ui, node: &VNode, container: Rect, inherit: Inherit, cx: &Cx) -> Rect {
    // Animate here so an animated translation moves the box once.
    let animated = moved(ui.ctx(), node, &node.style, inherit.color, cx);
    let style = animated.as_ref().unwrap_or(&node.style);
    let id = egui::Id::new(("luna-pos", node.id));
    let last: Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or(Vec2::ZERO);
    let (w, h) = (container.width(), container.height());
    let font = inherit.size;
    let left = cx.len(&style.left, font, w);
    let right = cx.len(&style.right, font, w);
    let top = cx.len(&style.top, font, h);
    let bottom = cx.len(&style.bottom, font, h);
    let [mt_auto, mr_auto, mb_auto, ml_auto] = margin_sides_auto(style);
    let width = cx.len(&style.width, font, w).or(match (left, right) {
        (Some(l), Some(r)) if !ml_auto && !mr_auto => Some((w - l - r).max(0.0)),
        _ => None,
    });
    let height = cx.len(&style.height, font, h).or(match (top, bottom) {
        (Some(t), Some(b)) if !mt_auto && !mb_auto => Some((h - t - b).max(0.0)),
        _ => None,
    });
    // A `border-box` is never smaller than its padding and border (a CSS
    // triangle: `width: 0; height: 0` with a 10 px border is 20 by 10).
    let least = frame_extent(style, font, cx);
    let width = width.map(|w| w.max(least.x));
    let height = height.map(|h| h.max(least.y));
    let size = vec2(width.unwrap_or(last.x), height.unwrap_or(last.y));
    let x = match (left, right) {
        (Some(l), Some(r)) => {
            let span = (w - l - r).max(0.0);
            if ml_auto && mr_auto {
                container.left() + l + ((span - size.x) * 0.5).max(0.0)
            } else if ml_auto {
                container.right() - r - size.x
            } else {
                container.left() + l
            }
        }
        (Some(l), None) => container.left() + l,
        (None, Some(r)) => container.right() - r - size.x,
        (None, None) if node.top_layer => container.left() + ((w - size.x) * 0.5).max(0.0),
        _ => container.left(),
    };
    let y = match (top, bottom) {
        (Some(t), Some(b)) => {
            let span = (h - t - b).max(0.0);
            if mt_auto && mb_auto {
                container.top() + t + ((span - size.y) * 0.5).max(0.0)
            } else if mt_auto {
                container.bottom() - b - size.y
            } else {
                container.top() + t
            }
        }
        (Some(t), None) => container.top() + t,
        (None, Some(b)) => container.bottom() - b - size.y,
        (None, None) if node.top_layer => container.top() + ((h - size.y) * 0.5).max(0.0),
        _ => container.top(),
    };
    let xf = style
        .transform
        .as_deref()
        .map(|t| Xf::parse(t, font))
        .unwrap_or_default();
    let min = Pos2::new(x, y) + xf.offset(size);
    let mut styled = node.clone();
    styled.style = style.clone();
    // Moved once, here.
    styled.style.animation = None;
    styled.style.transition = None;
    styled.from = None;
    // No width of its own: the box is as wide as its content wants (CSS 2.1
    // 10.3.7, shrink-to-fit), and a child's `width: 100%` is a share of that,
    // not of the window (element-hider's menu items made the menu as wide
    // as the window).
    let width = width.or_else(|| {
        has_percent_width(node.children.iter()).then(|| {
            let room = vec2(w.max(last.x).max(1.0), h.max(last.y).max(1.0));
            preferred_width(ui, &styled, Rect::from_min_size(min, room), inherit, cx)
        })
    });
    if let Some(w) = width {
        styled.style.width = Some(format!("{w}px"));
    }
    if let Some(h) = height {
        styled.style.height = Some(format!("{h}px"));
    }
    // The translation is applied here; draw() only rotates/scales/flips.
    styled.style.transform =
        (xf.rot != 0.0 || xf.scale != 1.0 || xf.flip_x || xf.flip_y).then(|| {
            Xf {
                scale: xf.scale,
                rot: xf.rot,
                flip_x: xf.flip_x,
                flip_y: xf.flip_y,
                ..Xf::default()
            }
            .css()
        });
    // Its position and translation are worked out here and taken off the
    // style below; whether it forms a stacking context goes with it.
    let context = stacking_context(style);
    styled.style.position = None;
    let max = vec2(
        width.unwrap_or(w.max(last.x).max(1.0)),
        height.unwrap_or(h.max(last.y).max(1.0)),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(Rect::from_min_size(min, max))
            .layout(Layout::top_down(Align::Min)),
    );
    // `draw_styled` does not re-run `moved`, so keeping the original
    // `animation` here lets `@property` gradient angle animations (`--spin`)
    // evaluate inside `draw_box` on positioned pseudo-elements.
    styled.style.animation = style.animation.clone();
    OWN_CONTEXT.with(|c| c.set(context));
    draw_styled(&mut child, &styled, &styled.style, inherit, cx);
    OWN_CONTEXT.with(|c| c.set(false));
    let used = child.min_rect();
    if (used.size() - last).length() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, used.size()));
        plugin_dom::request_frame(ui.ctx());
    }
    used
}

/// The room a box's padding and border take, across and down.
fn frame_extent(style: &Style, font: f32, cx: &Cx) -> Vec2 {
    let mut pad = style.padding.as_deref().map_or([0.0; 4], |p| {
        css::sides(&css::resolve_vars(p, cx.vars), font)
    });
    for (i, side) in [
        &style.padding_top,
        &style.padding_right,
        &style.padding_bottom,
        &style.padding_left,
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(v) = cx.len(side, font, 0.0) {
            pad[i] = v;
        }
    }
    let border = style
        .border
        .as_deref()
        .and_then(|b| css::border(&css::resolve_vars(b, cx.vars)))
        .map_or(0.0, |(w, _)| w);
    let mut bw = [border; 4];
    if border > 0.0
        && let Some(v) = style.border_width.as_deref()
    {
        let w: Vec<f32> = css::words(&css::resolve_vars(v, cx.vars))
            .iter()
            .map(|w| css::border_length(w, font, cx.viewport).unwrap_or(0.0))
            .collect();
        if let [t, r, b, l] = w.as_slice() {
            bw = [*t, *r, *b, *l];
        }
    }
    vec2(
        pad[1] + pad[3] + bw[1] + bw[3],
        pad[0] + pad[2] + bw[0] + bw[2],
    )
}

/// Fixed/absolute elements plugins put in `body` with a negative `z-index`
/// (spinny-cover's spinning cover, StarryNight's sky): drawn under the
/// panels, which turn see-through while one shows.
pub fn backdrop(ui: &egui::Ui) {
    let Some(overlay) = plugin_dom::overlay() else {
        return;
    };
    if overlay.behind().next().is_none() {
        return;
    }
    let vars = plugin_dom::vars();
    let cx = Cx {
        vars: &vars,
        viewport: plugin_dom::viewport(),
        keyframes: &overlay.keyframes,
    };
    let screen = ui.ctx().content_rect();
    let inherit = Inherit::root(ui);
    let mut layer = egui::Ui::new(
        ui.ctx().clone(),
        egui::Id::new("luna-backdrop"),
        UiBuilder::new().layer_id(ui.layer_id()).max_rect(screen),
    );
    for node in overlay.behind() {
        positioned(&mut layer, node, screen, inherit, &cx);
    }
}

/// Whether a positioned box of the window covers all of it.
pub(crate) fn covers_window(
    style: &Style,
    vars: &BTreeMap<String, String>,
    window: [f32; 2],
) -> bool {
    let along = |start: &Option<String>, end: &Option<String>, size: &Option<String>, full: f32| {
        let len = |v: &Option<String>| {
            css::length(
                &css::resolve_vars_cow(v.as_deref()?, vars),
                14.0,
                full,
                window,
            )
        };
        let (start, end) = (len(start), len(end));
        let size = len(size).or_else(|| Some(full - start? - end?));
        let from = match (start, end) {
            (Some(start), _) => start,
            (None, Some(end)) => full - end - size.unwrap_or(0.0),
            (None, None) => 0.0,
        };
        from <= 0.5 && from + size.unwrap_or(0.0) >= full - 0.5
    };
    along(&style.left, &style.right, &style.width, window[0])
        && along(&style.top, &style.bottom, &style.height, window[1])
}

/// Whether an element forms a stacking context (CSS 2.1 9.9.1, CSS
/// Positioned Layout 3): positioned with an integer `z-index`, or with an
/// `opacity` under 1, a `transform`, a `filter` or a `backdrop-filter`. Its
/// children with a negative `z-index` paint over its own background.
fn stacking_context(style: &Style) -> bool {
    let set = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("none"))
    };
    let z = style
        .z_index
        .as_deref()
        .is_some_and(|z| z.trim().parse::<i64>().is_ok());
    (positioned_kind(style).is_some() && z)
        || style
            .opacity
            .as_deref()
            .and_then(|o| o.trim().parse::<f32>().ok())
            .is_some_and(|o| o < 1.0)
        || set(&style.transform)
        || set(&style.filter)
        || set(&style.backdrop_filter)
}

/// Some body element is drawn under the panels.
pub fn has_backdrop() -> bool {
    plugin_dom::overlay().is_some_and(|o| o.behind().next().is_some())
}

/// Whether anything is injected at `key` in `position`.
pub fn any_at(key: &str, position: Position) -> bool {
    plugin_dom::overlay().is_some_and(|o| {
        o.injected
            .iter()
            .any(|i| i.anchor == key && i.position == position && !i.nodes.is_empty())
    })
}

/// Whether anything is injected at `key` in any position.
pub fn any(key: &str) -> bool {
    plugin_dom::overlay().is_some_and(|o| o.injected.iter().any(|i| i.anchor == key))
}

fn block(tag: &str) -> bool {
    matches!(
        tag,
        "html"
            | "body"
            | "div"
            | "p"
            | "ul"
            | "ol"
            | "li"
            | "section"
            | "header"
            | "footer"
            | "nav"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "form"
            | "table"
            | "tr"
            | "hr"
            | "menu"
            | "details"
            | "summary"
    )
}

/// CSS `font-weight: bolder` from the parent's weight.
fn bolder(weight: u16) -> u16 {
    match weight {
        0..350 => 400,
        350..550 => 700,
        _ => 900,
    }
}

/// Draw `add` in a scroll area when `scroll_x` or `scroll_y` gives a scrolled
/// axis (`true`: fixed extent; `false`: `max-*` extent), else as it is.
fn scroll_box<R>(
    ui: &mut egui::Ui,
    id: u64,
    [scroll_x, scroll_y]: [Option<(f32, bool)>; 2],
    style: &Style,
    offset: Option<f32>,
    cx: &Cx,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    if scroll_x.is_none() && scroll_y.is_none() {
        return add(ui);
    }
    let mut area = match (scroll_x, scroll_y) {
        (Some(_), Some(_)) => egui::ScrollArea::both(),
        (Some(_), None) => egui::ScrollArea::horizontal(),
        (None, Some(_)) => egui::ScrollArea::vertical(),
        (None, None) => unreachable!(),
    }
    .id_salt(("luna-scroll", id));
    if let Some((width, _fixed_x)) = scroll_x {
        area = area.max_width(width.max(1.0));
    }
    if let Some((height, fixed_y)) = scroll_y {
        area = area
            .max_height(height.max(1.0))
            // egui's 64-point least height for a scroll area: a box of a
            // definite height is that tall, and one held to a smaller
            // `max-height` is at most that.
            .min_scrolled_height(if fixed_y {
                height.max(0.0)
            } else {
                height.clamp(0.0, 64.0)
            });
    }
    let shrink_x = match scroll_x {
        Some((_, fixed_x)) => !fixed_x,
        None => false,
    };
    let shrink_y = match scroll_y {
        Some((_, fixed_y)) => !fixed_y,
        None => true,
    };
    area = area.auto_shrink([shrink_x, shrink_y]);
    // `scrollbar-width: none` scrolls with no bar.
    if style
        .scrollbar_width
        .as_deref()
        .is_some_and(|w| w.trim() == "none")
    {
        area = area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    }
    // `scrollTop =`, `scrollTo()`, `scrollBy()` from the page.
    if let Some(top) = offset
        && scroll_y.is_some()
    {
        area = area.vertical_scroll_offset(top.max(0.0));
    }
    let plain = box_effects::bar_colours(ui, style, cx);
    let out = area.show(ui, |ui| {
        if let Some(plain) = &plain {
            ui.set_style(std::sync::Arc::clone(plain));
        }
        add(ui)
    });
    if let Some(plain) = plain {
        ui.set_style(plain);
    }
    // The page reads where the box is (`scrollTop`, `scrollHeight`,
    // `scrollLeft`, `scrollWidth`) and hears `scroll` when moved.
    let top = out.state.offset.y;
    let held_y = out.content_size.y;
    let left = out.state.offset.x;
    let held_x = out.content_size.x;
    let sent_id = egui::Id::new(("luna-scroll-sent", id));
    let last: Option<[f32; 4]> = ui.data(|d| d.get_temp(sent_id));
    let moved = last.is_some_and(|l| (l[0] - top).abs() > 0.5 || (l[2] - left).abs() > 0.5);
    if moved || last.is_none_or(|l| (l[1] - held_y).abs() > 0.5 || (l[3] - held_x).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(sent_id, [top, held_y, left, held_x]));
        plugin_dom::send(
            DomTarget::Node(id),
            "scroll",
            json!({
                "scrollTop": top,
                "scrollHeight": held_y.max(out.inner_rect.height()),
                "scrollLeft": left,
                "scrollWidth": held_x.max(out.inner_rect.width()),
                "quiet": !moved,
            }),
        );
    }
    out.inner
}

/// Whether a child sits on a line of text: a text node, an element with
/// `display: inline*`, or a phrasing tag with no `display` of its own.
fn inline_level(n: &VNode) -> bool {
    let d = n.style.display.as_deref().map_or("", str::trim);
    if d.starts_with("inline") {
        return true;
    }
    d.is_empty()
        && matches!(
            n.tag.as_str(),
            "#text"
                | "span"
                | "a"
                | "b"
                | "i"
                | "em"
                | "strong"
                | "small"
                | "label"
                | "code"
                | "mark"
                | "u"
                | "s"
                | "sub"
                | "sup"
                | "abbr"
        )
}

/// A block box whose children are all inline-level and either at least one
/// asks for `display: inline*` explicitly (radiant-lyrics' words are
/// `inline-block` spans in a `<p>`) or words sit beside a phrasing element
/// (DownloadManager's About text: `as <strong>FLAC</strong>, with`): its
/// children flow in lines and wrap, as a browser sets them. A block of
/// phrasing tags alone keeps its column.
fn inline_flow(tag: &str, display: &str, flow: &[&VNode]) -> bool {
    let shown = |c: &&&VNode| !c.style.hidden();
    let words = flow
        .iter()
        .filter(shown)
        .any(|c| c.tag == "#text" && c.text.as_deref().is_some_and(|t| !t.trim().is_empty()));
    let elements = flow.iter().filter(shown).any(|c| c.tag != "#text");
    block(tag)
        && !display.contains("flex")
        && !display.contains("grid")
        && flow.iter().all(|c| c.style.hidden() || inline_level(c))
        && ((words && elements)
            || flow.iter().filter(shown).any(|c| {
                c.style
                    .display
                    .as_deref()
                    .is_some_and(|d| d.trim().starts_with("inline"))
            }))
}

/// Break inline children into lines that wrap at `avail`: `widths` are the
/// children's widths (`None` before they were drawn once), `space` the width
/// of a gap where the source has white space, `spaced[i]` whether one comes
/// before child `i`. Returns the indexes on each line.
fn inline_lines(
    widths: &[Option<f32>],
    spaced: &[bool],
    space: f32,
    avail: f32,
) -> Vec<Vec<usize>> {
    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
    let mut x = 0.0;
    let known = widths.iter().all(Option::is_some);
    for (i, w) in widths.iter().enumerate() {
        let w = w.unwrap_or(0.0);
        let first = lines.last().is_some_and(Vec::is_empty);
        let gap = if spaced[i] && !first { space } else { 0.0 };
        if known && !first && x + gap + w > avail + 0.5 {
            lines.push(Vec::new());
            x = w;
        } else {
            x += gap + w;
        }
        if let Some(line) = lines.last_mut() {
            line.push(i);
        }
    }
    lines
}

/// Draw `flow` as lines of inline boxes inside the block `owner` (see
/// [`inline_flow`]). A child is measured as it is drawn and placed from the
/// width it had last frame; until every width is known the first pass is
/// drawn invisible, on one line.
fn draw_inline_flow(
    ui: &mut egui::Ui,
    owner: u64,
    flow: &[&VNode],
    align: &str,
    inherit: Inherit,
    cx: &Cx,
) -> bool {
    use std::borrow::Cow;
    let mut units: Vec<Cow<VNode>> = Vec::new();
    let mut spaced: Vec<bool> = Vec::new();
    let mut gap = false;
    for &child in flow {
        if child.tag == "#text" {
            let text = child.text.as_deref().unwrap_or("");
            gap |= text.starts_with(char::is_whitespace);
            for (n, word) in text.split_whitespace().enumerate() {
                gap |= n > 0;
                let mut piece = child.clone();
                piece.text = Some(word.to_owned());
                spaced.push(std::mem::take(&mut gap) && !units.is_empty());
                units.push(Cow::Owned(piece));
            }
            gap |= text.ends_with(char::is_whitespace);
        } else {
            spaced.push(std::mem::take(&mut gap) && !units.is_empty());
            units.push(Cow::Borrowed(child));
        }
    }
    let space = inherit.size * 0.28;
    let key = |i: usize| egui::Id::new(("luna-inline-w", owner, i));
    let widths: Vec<Option<f32>> = (0..units.len())
        .map(|i| ui.data(|d| d.get_temp::<f32>(key(i))))
        .collect();
    let known = widths.iter().all(Option::is_some);
    let avail = ui.available_width();
    let lines = inline_lines(&widths, &spaced, space, avail);
    // Each line is at least the block's own line box tall (its strut:
    // `line-height`, else the face's row), and lines follow one another with
    // no room between, as in CSS. egui's own rows are 28 points tall
    // (DownloadManager's 18.6-point About lines were 30 apart).
    let strut = inherit.line_height.map_or_else(
        || {
            let font = font_of(ui.ctx(), inherit, &Style::default());
            ui.ctx().fonts_mut(|f| f.row_height(&font))
        },
        |l| l.points(inherit.size),
    );
    let mut drawn = false;
    ui.scope(|ui| {
        if !known {
            ui.set_invisible();
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for line in &lines {
            let used: f32 = line
                .iter()
                .enumerate()
                .map(|(n, &i)| {
                    widths[i].unwrap_or(0.0) + if n > 0 && spaced[i] { space } else { 0.0 }
                })
                .sum();
            ui.allocate_ui_with_layout(
                vec2(avail, strut),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_height(strut);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if known {
                        match align {
                            "center" => ui.add_space(((avail - used) / 2.0).max(0.0)),
                            "right" | "end" => ui.add_space((avail - used).max(0.0)),
                            _ => {}
                        }
                    }
                    for (n, &i) in line.iter().enumerate() {
                        if n > 0 && spaced[i] {
                            ui.add_space(space);
                        }
                        // A box wider than the line is alone on it and wraps
                        // its own text at the line's width (as a block of text
                        // does); its natural width stays as measured.
                        let too_wide = widths[i].is_some_and(|w| w > avail + 0.5);
                        let r = ui.scope(|ui| {
                            if too_wide {
                                ui.set_max_width(avail);
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            } else {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            }
                            draw(ui, &units[i], inherit, cx)
                        });
                        drawn |= r.inner;
                        let w = r.response.rect.width().max(0.0);
                        if !too_wide && widths[i].is_none_or(|l| (l - w).abs() > 0.5) {
                            ui.data_mut(|d| d.insert_temp(key(i), w));
                            plugin_dom::request_frame(ui.ctx());
                        }
                    }
                },
            );
        }
    });
    drawn
}

/// Join sibling `#text` children into one inline text run, collapsing ASCII
/// whitespace runs unless `preserve_ws` (`white-space: pre` / `pre-wrap`).
fn join_text_nodes(flow: &[&VNode], preserve_ws: bool) -> Option<String> {
    let mut raw = String::new();
    for c in flow {
        if let Some(t) = c.text.as_deref() {
            raw.push_str(t);
        }
    }
    if preserve_ws {
        return (!raw.is_empty()).then_some(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_ascii_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn heading_size(tag: &str) -> Option<f32> {
    Some(match tag {
        "h1" => 28.0,
        "h2" => 22.0,
        "h3" => 18.0,
        "h4" => 16.0,
        "h5" | "h6" => 14.0,
        _ => return None,
    })
}

fn attr<'a>(node: &'a VNode, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// `scaleX()`/`scaleY()` in a transform, as factors on the box's own width
/// and height (the renderer's visual transform scales both axes alike).
/// The audiovisualiser's bars are `scaleY()` of full-height boxes.
fn axis_scale(transform: &str) -> Vec2 {
    let mut s = Vec2::ONE;
    let lower = transform.to_ascii_lowercase();
    for (name, axis) in [("scalex(", 0), ("scaley(", 1)] {
        let mut rest = lower.as_str();
        while let Some(at) = rest.find(name) {
            rest = &rest[at + name.len()..];
            let arg = rest.split(')').next().unwrap_or("").trim();
            let v = match arg.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok().map(|n| n / 100.0),
                None => arg.parse::<f32>().ok(),
            };
            if let Some(v) = v.filter(|v| v.is_finite()) {
                s[axis] *= v.abs().min(16.0);
            }
        }
    }
    s
}

/// Upper bound of a `minmax(min, max)` CSS Grid track.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TrackMax {
    Fixed(f32),
    Share(f32),
    Auto,
}

/// A track of `grid-template-columns`/`grid-template-rows`: a fixed length,
/// a share of the free room (`fr`), content-sized (`auto`/`max-content`), or
/// `minmax(min, max)` preserving its minimum size.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Track {
    Fixed(f32),
    Share(f32),
    Auto,
    MinMax { min: f32, max: TrackMax },
}

impl Track {
    fn min_size(self) -> f32 {
        match self {
            Track::Fixed(w) => w,
            Track::MinMax { min, .. } => min,
            Track::Share(_) | Track::Auto => 0.0,
        }
    }

    fn is_auto(self) -> bool {
        matches!(
            self,
            Track::Auto
                | Track::MinMax {
                    max: TrackMax::Auto,
                    ..
                }
        )
    }
}

/// The widths of `grid-template-columns` in `room` (lengths, `fr`
/// shares of what the other tracks and the gaps leave, `minmax(min, max)`
/// respecting `min`, `repeat(n | auto-fill | auto-fit, ...)`, `auto` as wide
/// as its items' content); `None` for what it cannot read.
#[cfg(test)]
fn grid_columns(
    template: &str,
    room: f32,
    gap: f32,
    font: f32,
    viewport: [f32; 2],
    content: &[f32],
) -> Option<Vec<f32>> {
    Some(track_widths(
        &grid_tracks(template, room, gap, font, viewport)?,
        room,
        gap,
        content,
    ))
}

/// The widths of `tracks` in `room`, `gap` apart; enforces `minmax` minimums
/// and distributes free space across `fr` (or `auto` when no `fr` exists).
fn track_widths(tracks: &[Track], room: f32, gap: f32, content: &[f32]) -> Vec<f32> {
    let content_of = |i: usize| content.get(i).copied().unwrap_or(0.0).max(0.0);
    let mut fixed = 0.0;
    let mut shares = 0.0;
    let mut autos = 0;
    let mut widths = vec![0.0f32; tracks.len()];
    let mut flex_idx: Vec<(usize, f32, f32)> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        match *t {
            Track::Fixed(w) => {
                widths[i] = w;
                fixed += w;
            }
            Track::Share(f) => {
                shares += f;
                flex_idx.push((i, 0.0, f));
            }
            Track::Auto => {
                let c = content_of(i);
                widths[i] = c;
                fixed += c;
                autos += 1;
            }
            Track::MinMax { min, max } => match max {
                TrackMax::Fixed(hi) => {
                    let w = hi.max(min);
                    widths[i] = w;
                    fixed += w;
                }
                TrackMax::Share(f) => {
                    shares += f;
                    flex_idx.push((i, min, f));
                }
                TrackMax::Auto => {
                    let c = content_of(i).max(min);
                    widths[i] = c;
                    fixed += c;
                    autos += 1;
                }
            },
        }
    }
    let total_gap = gap * tracks.len().saturating_sub(1) as f32;
    let mut free = (room - fixed - total_gap).max(0.0);
    if shares > 0.0 {
        // Iteratively freeze any flexible `minmax(min, Xfr)` track whose
        // proportional share falls below its minimum, redistributing what is left.
        let mut active = flex_idx;
        let mut rem_shares = shares;
        loop {
            let mut froze = false;
            let mut next = Vec::with_capacity(active.len());
            for (i, min, f) in active {
                let share_w = if rem_shares > 0.0 {
                    free * f / rem_shares
                } else {
                    0.0
                };
                if min > 0.0 && share_w < min {
                    widths[i] = min;
                    free = (free - min).max(0.0);
                    rem_shares = (rem_shares - f).max(0.0);
                    froze = true;
                } else {
                    next.push((i, min, f));
                }
            }
            if !froze {
                for (i, min, f) in next {
                    widths[i] = if rem_shares > 0.0 {
                        (free * f / rem_shares).max(min)
                    } else {
                        min
                    };
                }
                break;
            }
            active = next;
        }
    } else if autos > 0 && free > 0.0 {
        let extra = free / autos as f32;
        for (i, t) in tracks.iter().enumerate() {
            if t.is_auto() {
                widths[i] += extra;
            }
        }
    }
    widths
}

/// The tracks of `grid-template-columns` / `grid-template-rows`, plus whether
/// `repeat(auto-fit, ...)` was used.
fn grid_tracks_info(
    template: &str,
    room: f32,
    gap: f32,
    font: f32,
    viewport: [f32; 2],
) -> Option<(Vec<Track>, bool)> {
    fn parse_min(t: &str, room: f32, font: f32, viewport: [f32; 2]) -> f32 {
        let t = t.trim();
        if matches!(t, "auto" | "min-content" | "max-content") {
            return 0.0;
        }
        css::length(t, font, room, viewport).unwrap_or(0.0).max(0.0)
    }
    fn track(t: &str, room: f32, font: f32, viewport: [f32; 2]) -> Option<Track> {
        let t = t.trim();
        if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
            let parts = css::split_top(inner, ',');
            let lo = parse_min(parts.first()?, room, font, viewport);
            let hi = match track(parts.get(1)?, room, font, viewport)? {
                Track::Fixed(w) => TrackMax::Fixed(w),
                Track::Share(f) => TrackMax::Share(f),
                Track::Auto => TrackMax::Auto,
                Track::MinMax { max, .. } => max,
            };
            return Some(Track::MinMax { min: lo, max: hi });
        }
        if matches!(t, "auto" | "max-content" | "min-content" | "fit-content")
            || t.starts_with("fit-content(")
        {
            return Some(Track::Auto);
        }
        if let Some(n) = t.strip_suffix("fr") {
            return n
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(Track::Share);
        }
        css::length(t, font, room, viewport).map(|w| Track::Fixed(w.max(0.0)))
    }
    let mut tracks = Vec::new();
    let mut auto_fit = false;
    for tok in css::split_top(template.trim(), ' ')
        .into_iter()
        .filter(|t| !t.trim().is_empty())
    {
        if let Some(inner) = tok
            .trim()
            .strip_prefix("repeat(")
            .and_then(|r| r.strip_suffix(')'))
        {
            let (n_raw, what) = inner.split_once(',')?;
            let pattern: Option<Vec<Track>> = css::split_top(what.trim(), ' ')
                .into_iter()
                .filter(|t| !t.trim().is_empty())
                .map(|t| track(t, room, font, viewport))
                .collect();
            let pattern = pattern?;
            if pattern.is_empty() {
                return None;
            }
            let n_str = n_raw.trim();
            let reps = if n_str.eq_ignore_ascii_case("auto-fill")
                || n_str.eq_ignore_ascii_case("auto-fit")
            {
                if n_str.eq_ignore_ascii_case("auto-fit") {
                    auto_fit = true;
                }
                let pat_min: f32 = pattern.iter().map(|t| t.min_size()).sum::<f32>()
                    + gap * pattern.len().saturating_sub(1) as f32;
                let max_reps = (64 / pattern.len()).max(1);
                if pat_min > 0.0 && room.is_finite() && room > 0.0 {
                    (((room + gap) / (pat_min + gap)).floor() as usize).clamp(1, max_reps)
                } else {
                    1
                }
            } else {
                n_str
                    .parse::<usize>()
                    .ok()?
                    .min((64 / pattern.len()).max(1))
            };
            for _ in 0..reps {
                tracks.extend(pattern.iter().copied());
            }
        } else {
            tracks.push(track(tok, room, font, viewport)?);
        }
    }
    if tracks.is_empty() || tracks.len() > 64 {
        return None;
    }
    Some((tracks, auto_fit))
}

/// The tracks of `grid-template-columns`; `None` for what it cannot read.
fn grid_tracks(
    template: &str,
    room: f32,
    gap: f32,
    font: f32,
    viewport: [f32; 2],
) -> Option<Vec<Track>> {
    grid_tracks_info(template, room, gap, font, viewport).map(|(t, _)| t)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GridPlacement {
    start: Option<usize>,
    span: usize,
}

fn parse_grid_placement(raw: Option<&str>, track_count: usize) -> GridPlacement {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return GridPlacement {
            start: None,
            span: 1,
        };
    };
    let line_idx = |tok: &str| -> Option<usize> {
        let n: isize = tok.trim().parse().ok()?;
        if n > 0 {
            Some((n - 1) as usize)
        } else if n < 0 {
            Some((track_count as isize + 1 + n).max(0) as usize)
        } else {
            None
        }
    };
    let parse_span = |tok: &str| -> Option<usize> {
        let rest = tok.trim().strip_prefix("span")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest.trim().parse::<usize>().ok().filter(|&n| n >= 1)
    };
    if let Some((lhs, rhs)) = raw.split_once('/') {
        let lhs = lhs.trim();
        let rhs = rhs.trim();
        if let Some(s) = parse_span(lhs) {
            let start = line_idx(rhs).map(|e| e.saturating_sub(s));
            return GridPlacement { start, span: s };
        }
        if let Some(s) = parse_span(rhs) {
            return GridPlacement {
                start: line_idx(lhs),
                span: s,
            };
        }
        let start = line_idx(lhs);
        let end = line_idx(rhs);
        let span = match (start, end) {
            (Some(s), Some(e)) => e.saturating_sub(s).max(1),
            _ => 1,
        };
        return GridPlacement { start, span };
    }
    if let Some(s) = parse_span(raw) {
        return GridPlacement {
            start: None,
            span: s,
        };
    }
    GridPlacement {
        start: line_idx(raw),
        span: 1,
    }
}

/// `display: grid` items in rows of `tracks`, `gaps` (`[row, column]`)
/// apart. An item in an `auto` track is as wide as what it holds, on one
/// line (its max-content width, measured: the track is the widest of its
/// items last frame); any other is stretched over its cell's width, as
/// `justify-items: stretch` places it. Supports `grid-column` / `grid-row`
/// placement and spans (`span N`, `start / end`, `1 / -1`).
struct GridSpec<'a> {
    tracks: &'a [Track],
    auto_fit: bool,
    row_tracks: Option<&'a [Track]>,
    gaps: [f32; 2],
    align: Align,
    align_stretch: bool,
    justify: Align,
    definite_height: Option<f32>,
}

fn draw_grid(
    ui: &mut egui::Ui,
    items: &[&VNode],
    spec: GridSpec<'_>,
    inherit: Inherit,
    cx: &Cx,
) -> bool {
    let GridSpec {
        tracks,
        auto_fit,
        row_tracks,
        gaps,
        align,
        align_stretch,
        justify,
        definite_height,
    } = spec;
    let width_id = |c: &VNode| egui::Id::new(("luna-grid-w", c.id));
    let height_id = |c: &VNode| egui::Id::new(("luna-grid-h", c.id));
    let has_explicit_placement = items
        .iter()
        .any(|c| c.style.grid_column.is_some() || c.style.grid_row.is_some());
    let eff_tracks =
        if auto_fit && !has_explicit_placement && !items.is_empty() && items.len() < tracks.len() {
            &tracks[..items.len()]
        } else {
            tracks
        };
    let n = eff_tracks.len().max(1);
    if has_explicit_placement {
        let mut occupied: Vec<Vec<bool>> = Vec::new();
        let ensure_rows = |occ: &mut Vec<Vec<bool>>, upto: usize| {
            while occ.len() < upto {
                occ.push(vec![false; n]);
            }
        };
        let is_free = |occ: &[Vec<bool>], r: usize, c: usize, rs: usize, cs: usize| -> bool {
            for rr in r..r + rs {
                if let Some(row) = occ.get(rr) {
                    for cc in c..c + cs {
                        if row.get(cc).copied().unwrap_or(false) {
                            return false;
                        }
                    }
                }
            }
            true
        };
        let mut placements: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(items.len());
        let mut cur_r = 0usize;
        let mut cur_c = 0usize;
        let explicit_row_count = row_tracks.map_or(0, |rt| rt.len());
        for c in items {
            let cp = parse_grid_placement(c.style.grid_column.as_deref(), n);
            let rp = parse_grid_placement(c.style.grid_row.as_deref(), explicit_row_count.max(1));
            let col_span = cp.span.clamp(1, n);
            let row_span = rp.span.clamp(1, 64);
            let (row, col) = match (rp.start, cp.start) {
                (Some(r), Some(col)) => {
                    let col = col.min(n - 1);
                    (r.min(256), col)
                }
                (None, Some(col)) => {
                    let col = col.min(n - 1);
                    let cs = col_span.min(n - col);
                    let mut r = 0;
                    while r < 256 && !is_free(&occupied, r, col, row_span, cs) {
                        r += 1;
                    }
                    (r, col)
                }
                (Some(r), None) => {
                    let r = r.min(256);
                    let mut col = 0;
                    while col + col_span <= n && !is_free(&occupied, r, col, row_span, col_span) {
                        col += 1;
                    }
                    if col + col_span > n {
                        col = 0;
                    }
                    (r, col)
                }
                (None, None) => {
                    loop {
                        if cur_c + col_span > n {
                            cur_r += 1;
                            cur_c = 0;
                        }
                        if cur_r >= 256 || is_free(&occupied, cur_r, cur_c, row_span, col_span) {
                            break;
                        }
                        cur_c += 1;
                    }
                    let pos = (cur_r.min(256), cur_c);
                    cur_c += col_span;
                    pos
                }
            };
            let eff_cs = col_span.min(n - col).max(1);
            ensure_rows(&mut occupied, row + row_span);
            for occ_row in &mut occupied[row..row + row_span] {
                for cell in &mut occ_row[col..col + eff_cs] {
                    *cell = true;
                }
            }
            placements.push((row, col, row_span, eff_cs));
        }
        let num_rows = occupied.len().max(1);
        let mut content = vec![0.0f32; n];
        for (c, &(_, col, _, cs)) in items.iter().zip(&placements) {
            if cs == 1
                && let Some(w) = ui.data(|d| d.get_temp::<f32>(width_id(c)))
            {
                content[col] = content[col].max(w);
            }
        }
        let cols = track_widths(eff_tracks, ui.available_width(), gaps[1], &content);
        let mut col_x = vec![0.0f32; n];
        for i in 1..n {
            col_x[i] = col_x[i - 1] + cols[i - 1] + gaps[1];
        }
        let mut row_content = vec![0.0f32; num_rows];
        for (c, &(row, _, rs, _)) in items.iter().zip(&placements) {
            if let Some(h) = ui.data(|d| d.get_temp::<f32>(height_id(c))) {
                if rs == 1 {
                    row_content[row] = row_content[row].max(h);
                } else {
                    let per = ((h - gaps[0] * (rs - 1) as f32).max(0.0)) / rs as f32;
                    for cell in &mut row_content[row..row + rs] {
                        *cell = cell.max(per);
                    }
                }
            }
        }
        let row_heights = if let Some(rt) = row_tracks {
            let explicit: Vec<Track> = (0..num_rows)
                .map(|ri| rt.get(ri).copied().unwrap_or(Track::Auto))
                .collect();
            let avail_h = definite_height
                .unwrap_or_else(|| ui.available_height())
                .max(0.0);
            track_widths(&explicit, avail_h, gaps[0], &row_content)
        } else {
            let mut hs = row_content;
            if num_rows == 1
                && let Some(dh) = definite_height
            {
                hs[0] = hs[0].max(dh);
            }
            hs
        };
        let mut row_y = vec![0.0f32; num_rows];
        for i in 1..num_rows {
            row_y[i] = row_y[i - 1] + row_heights[i - 1] + gaps[0];
        }
        let total_w = cols.iter().sum::<f32>() + gaps[1] * n.saturating_sub(1) as f32;
        let total_h = row_heights.iter().sum::<f32>() + gaps[0] * num_rows.saturating_sub(1) as f32;
        let origin = ui.cursor().min;
        let mut drawn = false;
        let mut max_bottom = origin.y + total_h;
        for (child, &(row, col, rs, cs)) in items.iter().zip(&placements) {
            let span_w = cols[col..col + cs].iter().sum::<f32>() + gaps[1] * (cs - 1) as f32;
            let span_h = row_heights[row..row + rs].iter().sum::<f32>() + gaps[0] * (rs - 1) as f32;
            let own_w: Option<f32> = ui.data(|d| d.get_temp(width_id(child)));
            let own_h: Option<f32> = ui.data(|d| d.get_temp(height_id(child)));
            let stretch_child = row_tracks.is_some()
                && span_h > 0.0
                && align_stretch
                && child
                    .style
                    .align_self
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(|a| matches!(a, "" | "auto" | "normal" | "stretch"));
            let child_given = stretch_child.then_some(span_h);
            let skip_y = if stretch_child {
                0.0
            } else {
                own_h.map_or(0.0, |oh| match align {
                    Align::Center => ((span_h - oh) / 2.0).max(0.0),
                    Align::Max => (span_h - oh).max(0.0),
                    Align::Min => 0.0,
                })
            };
            let skip_x = own_w.map_or(0.0, |ow| match justify {
                Align::Center => ((span_w - ow) / 2.0).max(0.0),
                Align::Max => (span_w - ow).max(0.0),
                Align::Min => 0.0,
            });
            let cell_h = if span_h > 0.0 {
                span_h
            } else {
                ui.available_height().max(1.0)
            };
            let cell_rect = Rect::from_min_size(
                egui::pos2(
                    origin.x + col_x[col] + skip_x,
                    origin.y + row_y[row] + skip_y,
                ),
                vec2((span_w - skip_x).max(1.0), (cell_h - skip_y).max(1.0)),
            );
            let prev_shrink = SHRINK.with(|s| s.get());
            let prev_fit = FIT_ITEM.with(|s| s.get());
            let prev_col = IN_COLUMN.with(|s| s.get());
            let mut cell = ui.new_child(
                UiBuilder::new()
                    .id_salt(("luna-grid-cell", child.id))
                    .max_rect(cell_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            cell.spacing_mut().item_spacing.y = 0.0;
            let auto = cs == 1 && eff_tracks.get(col).is_some_and(|t| t.is_auto());
            if auto {
                cell.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                IN_COLUMN.with(|s| s.set(false));
            } else if justify == Align::Min {
                cell.set_width(span_w);
                IN_COLUMN.with(|s| s.set(true));
            } else {
                SHRINK.with(|s| s.set(true));
                FIT_ITEM.with(|s| s.set(true));
                IN_COLUMN.with(|s| s.set(false));
            }
            let r = cell.scope(|ui| draw_given(ui, child, child_given, inherit, cx));
            drawn |= r.inner;
            let used = r.response.rect.size();
            max_bottom = max_bottom.max(cell_rect.min.y + used.y);
            SHRINK.with(|s| s.set(prev_shrink));
            FIT_ITEM.with(|s| s.set(prev_fit));
            IN_COLUMN.with(|s| s.set(prev_col));
            if (auto || justify != Align::Min) && own_w.is_none_or(|l| (l - used.x).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(width_id(child), used.x));
                plugin_dom::request_frame(ui.ctx());
            }
            if !stretch_child && own_h.is_none_or(|l| (l - used.y).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(height_id(child), used.y));
                plugin_dom::request_frame(ui.ctx());
            }
        }
        ui.allocate_space(vec2(total_w.max(1.0), (max_bottom - origin.y).max(0.0)));
        return drawn;
    }
    let mut content = vec![0.0f32; n];
    for (i, c) in items.iter().enumerate() {
        if let Some(w) = ui.data(|d| d.get_temp::<f32>(width_id(c))) {
            content[i % n] = content[i % n].max(w);
        }
    }
    let cols = track_widths(eff_tracks, ui.available_width(), gaps[1], &content);
    let num_rows = items.len().div_ceil(n);
    let resolved_rows: Option<(Vec<Track>, Vec<f32>)> = row_tracks.map(|rt| {
        let mut explicit = Vec::with_capacity(num_rows);
        let mut row_content = vec![0.0f32; num_rows];
        for (ri, row) in items.chunks(n).enumerate() {
            explicit.push(rt.get(ri).copied().unwrap_or(Track::Auto));
            for c in row {
                if let Some(h) = ui.data(|d| d.get_temp::<f32>(height_id(c))) {
                    row_content[ri] = row_content[ri].max(h);
                }
            }
        }
        let avail_h = definite_height
            .unwrap_or_else(|| ui.available_height())
            .max(0.0);
        let heights = track_widths(&explicit, avail_h, gaps[0], &row_content);
        (explicit, heights)
    });
    let mut drawn = false;
    let room = vec2(ui.available_width(), ui.available_height());
    ui.allocate_ui_with_layout(room, Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = gaps[0];
        for (row_idx, row) in items.chunks(n).enumerate() {
            let heights: Vec<Option<f32>> = row
                .iter()
                .map(|c| ui.data(|d| d.get_temp::<f32>(height_id(c))))
                .collect();
            let row_track = resolved_rows
                .as_ref()
                .and_then(|(tr, _)| tr.get(row_idx).copied());
            let explicit_h = resolved_rows
                .as_ref()
                .and_then(|(_, hs)| hs.get(row_idx).copied());
            if let Some(h) = explicit_h
                && h <= 0.0
                && row_track == Some(Track::Fixed(0.0))
            {
                let all_clipped = row.iter().all(|c| {
                    c.style
                        .overflow
                        .as_deref()
                        .is_some_and(|o| o.contains("hidden") || o.contains("clip"))
                        || c.style
                            .overflow_y
                            .as_deref()
                            .is_some_and(|o| o.contains("hidden") || o.contains("clip"))
                        || c.children.is_empty() && c.text.as_deref().is_none_or(str::is_empty)
                });
                if all_clipped {
                    ui.allocate_exact_size(vec2(ui.available_width(), 0.0), Sense::hover());
                    continue;
                }
            }
            let mut row_h = explicit_h
                .unwrap_or_else(|| heights.iter().flatten().fold(0.0f32, |a, h| a.max(*h)));
            // A single-row grid inside a definite height stretches its track
            // to the container height (CSS Grid `align-content: normal`), so
            // `align-items: center` / `place-items: center` centres the item
            // vertically inside the box.
            if explicit_h.is_none()
                && num_rows == 1
                && let Some(dh) = definite_height
            {
                row_h = row_h.max(dh);
            }
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = gaps[1];
                for (((child, w), track), own) in
                    row.iter().zip(&cols).zip(eff_tracks).zip(&heights)
                {
                    let own_w: Option<f32> = ui.data(|d| d.get_temp(width_id(child)));
                    let stretch_child = explicit_h.is_some()
                        && row_h > 0.0
                        && align_stretch
                        && child
                            .style
                            .align_self
                            .as_deref()
                            .map(str::trim)
                            .is_none_or(|a| matches!(a, "" | "auto" | "normal" | "stretch"));
                    let child_given = stretch_child.then_some(row_h);
                    let skip_y = if stretch_child {
                        0.0
                    } else {
                        own.map_or(0.0, |own| match align {
                            Align::Center => ((row_h - own) / 2.0).max(0.0),
                            Align::Max => (row_h - own).max(0.0),
                            Align::Min => 0.0,
                        })
                    };
                    let skip_x = own_w.map_or(0.0, |ow| match justify {
                        Align::Center => ((*w - ow) / 2.0).max(0.0),
                        Align::Max => (*w - ow).max(0.0),
                        Align::Min => 0.0,
                    });
                    let cell_h = if explicit_h.is_some() {
                        row_h.max(0.0)
                    } else {
                        row_h.max(ui.available_height())
                    };
                    ui.allocate_ui_with_layout(
                        vec2(*w, cell_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let auto = track.is_auto();
                            let prev_shrink = SHRINK.with(|s| s.get());
                            let prev_fit = FIT_ITEM.with(|s| s.get());
                            let prev_col = IN_COLUMN.with(|s| s.get());
                            let used = if justify == Align::Min {
                                let origin = ui.cursor().min;
                                if skip_y > 0.0 {
                                    ui.add_space(skip_y);
                                }
                                if auto {
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                    IN_COLUMN.with(|s| s.set(false));
                                } else {
                                    ui.set_width(*w);
                                    IN_COLUMN.with(|s| s.set(true));
                                }
                                let r =
                                    ui.scope(|ui| draw_given(ui, child, child_given, inherit, cx));
                                drawn |= r.inner;
                                let used = r.response.rect.size();
                                if explicit_h.is_some() && row_h > 0.0 {
                                    ui.expand_to_include_rect(Rect::from_min_size(
                                        origin,
                                        vec2(if auto { used.x } else { *w }, row_h),
                                    ));
                                }
                                used
                            } else {
                                let origin = ui.cursor().min;
                                let content_rect = Rect::from_min_size(
                                    origin + vec2(skip_x, skip_y),
                                    vec2((*w - skip_x).max(1.0), (cell_h - skip_y).max(1.0)),
                                );
                                let mut cell = ui.new_child(
                                    UiBuilder::new()
                                        .max_rect(content_rect)
                                        .layout(Layout::top_down(Align::Min)),
                                );
                                cell.spacing_mut().item_spacing.y = 0.0;
                                if auto {
                                    cell.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                    IN_COLUMN.with(|s| s.set(false));
                                } else {
                                    SHRINK.with(|s| s.set(true));
                                    FIT_ITEM.with(|s| s.set(true));
                                    IN_COLUMN.with(|s| s.set(false));
                                }
                                let r = cell
                                    .scope(|ui| draw_given(ui, child, child_given, inherit, cx));
                                drawn |= r.inner;
                                let used = r.response.rect.size();
                                let claim_w = if auto { used.x + skip_x } else { *w };
                                let claim_h = (skip_y + used.y).max(row_h);
                                ui.expand_to_include_rect(Rect::from_min_size(
                                    origin,
                                    vec2(claim_w, claim_h),
                                ));
                                used
                            };
                            SHRINK.with(|s| s.set(prev_shrink));
                            FIT_ITEM.with(|s| s.set(prev_fit));
                            IN_COLUMN.with(|s| s.set(prev_col));
                            if (auto || justify != Align::Min)
                                && own_w.is_none_or(|l| (l - used.x).abs() > 0.5)
                            {
                                ui.data_mut(|d| d.insert_temp(width_id(child), used.x));
                                plugin_dom::request_frame(ui.ctx());
                            }
                            if !stretch_child && own.is_none_or(|l| (l - used.y).abs() > 0.5) {
                                ui.data_mut(|d| d.insert_temp(height_id(child), used.y));
                                plugin_dom::request_frame(ui.ctx());
                            }
                        },
                    );
                }
            });
        }
    });
    drawn
}

/// A flex row with `flex-wrap: wrap`: its items in lines as wide as the
/// row, `gap` apart both ways. Each item is as wide as it was last frame
/// (its own `width` before it was drawn), so a line ends where the next
/// item would not fit (DownloadManager's 104-point tiles, two to a line in
/// the 188 points beside its app list).
fn draw_wrapped(
    ui: &mut egui::Ui,
    items: &[&VNode],
    gap: f32,
    font: f32,
    inherit: Inherit,
    cx: &Cx,
) -> bool {
    let width_id = |c: &VNode| egui::Id::new(("luna-flex-w", c.id));
    let room = ui.available_width();
    let widths: Vec<f32> = items
        .iter()
        .map(|c| {
            ui.data(|d| d.get_temp::<f32>(width_id(c)))
                .or_else(|| {
                    let own = cx.len(&c.style.width, font, room)?;
                    let m = c.style.margin.as_deref().map_or([0.0; 4], |m| {
                        css::sides(&css::resolve_vars(m, cx.vars), font)
                    });
                    Some(own + m[1] + m[3])
                })
                .unwrap_or(0.0)
        })
        .collect();
    let mut drawn = false;
    ui.allocate_ui_with_layout(
        vec2(room, ui.available_height()),
        Layout::top_down(Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing.y = gap;
            for line in wrap_lines(&widths, room, gap) {
                // Items hang from the line's top: a line that centred them
                // in all the height left made a box's own height (set
                // from the middle) run from the top to past the middle.
                ui.allocate_ui_with_layout(
                    vec2(room, ui.available_height()),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for child in &items[line] {
                            let r = ui.scope(|ui| draw(ui, child, inherit, cx));
                            drawn |= r.inner;
                            let used = r.response.rect.width();
                            let last: Option<f32> = ui.data(|d| d.get_temp(width_id(child)));
                            if last.is_none_or(|l| (l - used).abs() > 0.5) {
                                ui.data_mut(|d| d.insert_temp(width_id(child), used));
                                plugin_dom::request_frame(ui.ctx());
                            }
                        }
                    },
                );
            }
        },
    );
    drawn
}

/// An element's `flex-grow` (explicit `flex-grow` longhand, or first number of `flex`).
fn flex_grow(style: &Style) -> f32 {
    if let Some(fg) = style.flex_grow.as_deref()
        && let Ok(n) = fg.trim().parse::<f32>()
        && n.is_finite()
        && n >= 0.0
    {
        return n;
    }
    let Some(flex) = style.flex.as_deref() else {
        return 0.0;
    };
    match flex.trim() {
        "auto" => 1.0,
        "none" | "initial" => 0.0,
        f => f
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<f32>().ok())
            .filter(|n| n.is_finite() && *n > 0.0)
            .unwrap_or(0.0),
    }
}

/// An element's `flex-shrink` (explicit `flex-shrink` longhand, or from `flex`; default `1.0`).
fn flex_shrink(style: &Style) -> f32 {
    if let Some(fs) = style.flex_shrink.as_deref()
        && let Ok(n) = fs.trim().parse::<f32>()
        && n.is_finite()
        && n >= 0.0
    {
        return n;
    }
    let Some(flex) = style.flex.as_deref() else {
        return 1.0;
    };
    match flex.trim() {
        "none" => 0.0,
        "auto" | "initial" => 1.0,
        f => {
            let mut toks = f.split_whitespace();
            let _grow = toks.next();
            if let Some(second) = toks.next()
                && let Ok(n) = second.parse::<f32>()
                && n.is_finite()
                && n >= 0.0
            {
                return n;
            }
            1.0
        }
    }
}

/// Resolves `flex-basis` against an optionally definite container main size.
/// Per CSS Flexbox §9.2.3.A, percentage bases (including `flex: <number>`'s
/// `0%`) resolve to `content` (`None`) when the container's main size is
/// indefinite.
fn flex_basis_definite(
    style: &Style,
    font: f32,
    definite_room: Option<f32>,
    cx: &Cx,
) -> Option<f32> {
    if let Some(room) = definite_room {
        return flex_basis(style, font, room, cx);
    }
    if let Some(fb) = style.flex_basis.as_deref() {
        let t = fb.trim();
        if t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("content") || t.contains('%') {
            return None;
        }
        return cx.len(&style.flex_basis, font, 0.0).map(|v| v.max(0.0));
    }
    let flex = style.flex.as_deref()?.trim();
    if matches!(flex, "auto" | "none" | "initial") {
        return None;
    }
    let toks: Vec<&str> = css::words(flex);
    let basis_tok = match toks.as_slice() {
        [only] if only.parse::<f32>().is_ok() => return None,
        [only] => *only,
        [_, last] if last.parse::<f32>().is_ok() => return None,
        [_, last] => *last,
        [_, _, basis, ..] => *basis,
        [] => return None,
    };
    if basis_tok.eq_ignore_ascii_case("auto")
        || basis_tok.eq_ignore_ascii_case("content")
        || basis_tok.contains('%')
    {
        return None;
    }
    css::length(basis_tok, font, 0.0, cx.viewport).map(|v| v.max(0.0))
}

/// An element's definite `flex-basis` length, if specified (`flex-basis` longhand
/// or the length component of `flex`). `None` for `auto`/`content`/unset.
fn flex_basis(style: &Style, font: f32, room: f32, cx: &Cx) -> Option<f32> {
    if let Some(fb) = style.flex_basis.as_deref() {
        let t = fb.trim();
        if t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("content") {
            return None;
        }
        return cx.len(&style.flex_basis, font, room).map(|v| v.max(0.0));
    }
    let flex = style.flex.as_deref()?.trim();
    if matches!(flex, "auto" | "none" | "initial") {
        return None;
    }
    let toks: Vec<&str> = css::words(flex);
    match toks.as_slice() {
        [only] => {
            if only.parse::<f32>().is_ok() {
                // `flex: <number>` sets `flex-basis: 0%` per CSS Flexbox.
                Some(0.0)
            } else {
                css::length(only, font, room, cx.viewport).map(|v| v.max(0.0))
            }
        }
        [_, last] => {
            if last.parse::<f32>().is_ok()
                || last.eq_ignore_ascii_case("auto")
                || last.eq_ignore_ascii_case("content")
            {
                None
            } else {
                css::length(last, font, room, cx.viewport).map(|v| v.max(0.0))
            }
        }
        [_, _, basis, ..] => {
            if basis.eq_ignore_ascii_case("auto") || basis.eq_ignore_ascii_case("content") {
                None
            } else {
                css::length(basis, font, room, cx.viewport).map(|v| v.max(0.0))
            }
        }
        [] => None,
    }
}

thread_local! {
    /// Where what is drawn now in a layer is shown, inside an element that a
    /// transform or a `position: relative` offset moves: the drawing alone
    /// moves there, and the pointer has to be looked for where it went.
    static SHOWN_AT: std::cell::Cell<Option<(egui::LayerId, egui::emath::TSTransform)>> =
        const { std::cell::Cell::new(None) };
    /// Active while painting inside a `pointer-events: none` floating/above
    /// `Area` so the first non-inert descendant gets its own bounded
    /// interactive `Area` at the same `Order` instead of making the
    /// full-window wrapper interactable.
    static INERT_AREA: std::cell::Cell<Option<egui::Order>> = const { std::cell::Cell::new(None) };
    /// Set if a non-inert descendant inside an inert `Area` could not be
    /// detached (e.g. under an active `SHOWN_AT` transform), signalling the
    /// wrapper to fall back to [`takes_pointer`].
    static INERT_FALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Draw one element and its children; `true` when something showed.
fn draw(ui: &mut egui::Ui, node: &VNode, parent: Inherit, cx: &Cx) -> bool {
    let animated = moved(ui.ctx(), node, &node.style, parent.color, cx);
    let style = animated.as_ref().unwrap_or(&node.style);
    draw_styled(ui, node, style, parent, cx)
}

/// [`draw`] with transitions and animations worked out (`style`).
fn draw_styled(ui: &mut egui::Ui, node: &VNode, style: &Style, parent: Inherit, cx: &Cx) -> bool {
    let xf = style
        .transform
        .as_deref()
        .map(|t| Xf::parse(t, parent.size))
        .unwrap_or_default();
    if !xf.scale.is_finite() || xf.scale <= 1e-4 {
        return false;
    }
    let stretch = style.transform.as_deref().map_or(Vec2::ONE, axis_scale);
    // Inside a `pointer-events: none` floating/above layer, only detach when
    // a descendant explicitly re-enables `pointer-events` (e.g. `auto`), since
    // `css.js` does not inherit `pointer-events` onto children.
    if node.id & MEASURE_ID == 0
        && (ui.is_visible() || ui.is_sizing_pass())
        && !node.tag.starts_with('#')
        && pointer_events_re_enabled(style)
        && let Some(order) = INERT_AREA.get()
    {
        if SHOWN_AT.get().is_some_and(|(l, _)| l == ui.layer_id()) {
            INERT_FALLBACK.set(true);
        } else {
            let avail = ui.available_rect_before_wrap();
            let layout = *ui.layout();
            let spacing = ui.spacing().clone();
            let clip = ui.clip_rect();
            let opacity = ui.opacity();
            let key = ("luna-auto", ui.ctx().viewport_id(), node.id);
            let (pos, placed) = layer_origin(ui.ctx(), key, avail.min);
            let mut shown = false;
            let mut used = Rect::NOTHING;
            let suspend = InertAreaGuard::suspend();
            egui::Area::new(egui::Id::new(key))
                .order(order)
                .fixed_pos(pos)
                .constrain(false)
                .interactable(placed)
                .show(ui.ctx(), |area_ui| {
                    area_ui.set_clip_rect(clip);
                    area_ui.multiply_opacity(opacity);
                    let mut child = area_ui.new_child(
                        UiBuilder::new()
                            .id_salt(("luna-auto-inner", node.id))
                            .max_rect(avail)
                            .layout(layout),
                    );
                    *child.spacing_mut() = spacing;
                    shown = draw_styled(&mut child, node, style, parent, cx);
                    used = child.min_rect();
                    let visible = used.intersect(clip);
                    if visible.is_positive() {
                        area_ui.expand_to_include_rect(visible);
                        place_layer(ui.ctx(), key, visible);
                    }
                });
            drop(suspend);
            if used.is_positive() {
                ui.allocate_rect(used, Sense::hover());
            }
            return shown;
        }
    }
    // `position: relative` offsets and the transform's translation/scale
    // move the drawing, not the layout.
    let mut shift = Vec2::ZERO;
    if style
        .position
        .as_deref()
        .is_some_and(|p| p.trim() == "relative")
    {
        let len = |v: &Option<String>| cx.len(v, parent.size, 0.0);
        shift.x = len(&style.left)
            .or(len(&style.right).map(|r| -r))
            .unwrap_or(0.0);
        shift.y = len(&style.top)
            .or(len(&style.bottom).map(|b| -b))
            .unwrap_or(0.0);
    }
    let size_id = egui::Id::new(("luna-size", node.id));
    let moved = shift != Vec2::ZERO || xf.offset(Vec2::ONE) != Vec2::ZERO || xf.scale != 1.0;
    if moved {
        let last: Rect = ui
            .data(|d| d.get_temp(size_id))
            .unwrap_or(Rect::from_min_size(ui.cursor().min, Vec2::ZERO));
        let offset = shift + xf.offset(last.size());
        let c = last.center();
        let t = egui::emath::TSTransform::from_translation(offset + c.to_vec2())
            * egui::emath::TSTransform::from_scaling(xf.scale)
            * egui::emath::TSTransform::from_translation(-c.to_vec2());
        let mut shown = false;
        // The clip stays where it is on the screen, as an ancestor's clip
        // does for a moved box: egui moves a clip with the shapes, which
        // cut CatJam's cat, lifted 52 points from under the cover, to the
        // strip that had been inside the window before the move.
        let clip = t.inverse().mul_rect(ui.clip_rect());
        let layer = ui.layer_id();
        let outer = SHOWN_AT.get();
        let at = outer.filter(|(l, _)| *l == layer).map_or(t, |(_, o)| o * t);
        SHOWN_AT.set(Some((layer, at)));
        let r = ui
            .with_visual_transform(t, |ui| {
                ui.set_clip_rect(clip);
                shown = draw_turned(
                    ui,
                    node,
                    style,
                    xf.rot,
                    [xf.flip_x, xf.flip_y],
                    stretch,
                    parent,
                    cx,
                );
            })
            .response
            .rect;
        SHOWN_AT.set(outer);
        if (last.min - r.min).length() > 0.5 || (last.size() - r.size()).length() > 0.5 {
            ui.data_mut(|d| d.insert_temp(size_id, r));
            plugin_dom::request_frame(ui.ctx());
        }
        return shown;
    }
    draw_turned(
        ui,
        node,
        style,
        xf.rot,
        [xf.flip_x, xf.flip_y],
        stretch,
        parent,
        cx,
    )
}

/// [`draw_box`] for a box its transform turns or mirrors. A box holding words
/// or other elements (custom-fonts' tilted Comic Sans tag) is drawn upright,
/// then everything it painted is turned/flipped about its centre, words
/// included, as a browser transforms the whole box; its place in the layout
/// stays upright. A picture or an empty box (a spinner's ring) turns itself.
#[allow(clippy::too_many_arguments)]
fn draw_turned(
    ui: &mut egui::Ui,
    node: &VNode,
    style: &Style,
    rot: f32,
    flip: [bool; 2],
    stretch: Vec2,
    parent: Inherit,
    cx: &Cx,
) -> bool {
    // `mask-image`: the box is drawn as it is, then faded by its mask.
    if let Some(mask) = style
        .mask_image
        .as_deref()
        .map(|m| css::resolve_vars(m, cx.vars))
        .filter(|m| mask_gradient(m).is_some())
    {
        let plain = Style {
            mask_image: None,
            ..style.clone()
        };
        let layer = ui.layer_id();
        let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
        let r = ui.scope(|ui| draw_turned(ui, node, &plain, rot, flip, stretch, parent, cx));
        apply_mask(ui.ctx(), layer, from, r.response.rect, &mask);
        return r.inner;
    }
    let holds = node.children.iter().any(|c| !c.tag.starts_with("::"))
        || node.text.as_deref().is_some_and(|t| !t.trim().is_empty());
    if holds && clips_to_text(style) {
        return draw_clipped_to_text(ui, node, style, stretch, parent, cx);
    }
    let replaced = matches!(
        node.tag.as_str(),
        "img" | "svg" | "canvas" | "video" | "input" | "textarea" | "select"
    );
    let post_turn = rot != 0.0 && holds && !replaced;
    let post_flip = flip[0] || flip[1];
    if !post_turn && !post_flip {
        return draw_box(ui, node, style, rot, stretch, parent, cx);
    }
    let layer = ui.layer_id();
    let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let inner_rot = if post_turn { 0.0 } else { rot };
    let r = ui.scope(|ui| draw_box(ui, node, style, inner_rot, stretch, parent, cx));
    let to = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let centre = r.response.rect.center();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in from..to {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                if post_turn {
                    turn_shape(&mut c.shape, centre, rot);
                }
                if post_flip {
                    flip_shape(&mut c.shape, centre, flip[0], flip[1]);
                }
            });
        }
    });
    r.inner
}

/// [`draw_box`] for a box whose background shows only through its words
/// (`background-clip: text`, usually with `color: transparent`): the box is
/// drawn without its background, then each of its words is painted in
/// narrow upright strips, each strip in the colour its background layers
/// (`linear-gradient()`s, each with its own `background-size` and
/// `background-position`, no repeat) have there. A wipe across a sung word
/// (a gradient whose width an animation grows) moves through the letters.
fn draw_clipped_to_text(
    ui: &mut egui::Ui,
    node: &VNode,
    style: &Style,
    stretch: Vec2,
    parent: Inherit,
    cx: &Cx,
) -> bool {
    let mut plain = style.clone();
    plain.background_image = None;
    plain.background_color = None;
    plain.background_clip = None;
    // The words are painted, whatever colour hides them otherwise.
    plain.color = Some("#ffffff".into());
    // The words' own colour lies over the background they show: only where
    // it lets it through (`transparent`) is the background seen. One this
    // box has from a box around it that is clipped too was hidden there.
    let around = CLIPPED.get();
    let own = cx.color(&style.color).unwrap_or(match around {
        Some(own) if parent.color == Color32::WHITE => own,
        _ => parent.color,
    });
    let layer = ui.layer_id();
    let from = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let before = STRIPS.with_borrow(Vec::len);
    CLIPPED.set(Some(own));
    let r = ui.scope(|ui| draw_box(ui, node, &plain, 0.0, stretch, parent, cx));
    CLIPPED.set(around);
    let to = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
    let rect = r.response.rect;
    let font = cx
        .len(&style.font_size, parent.size, parent.size)
        .unwrap_or(parent.size);
    let layers = clip_layers(style, rect, font, cx);
    let mut inside = STRIPS.with_borrow_mut(|all| all.split_off(before));
    inside.retain(|(l, _)| *l == layer);
    let mut strips_in = inside.iter().map(|(_, r)| r).peekable();
    let opacity = ui.opacity();
    let mut words = Vec::new();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in from..to {
            while strips_in.next_if(|r| r.end <= i).is_some() {}
            let strip = strips_in.peek().is_some_and(|r| r.contains(&i));
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                let egui::Shape::Text(t) = &mut c.shape else {
                    return;
                };
                if strip {
                    // Painted by a box inside: this box's background shows
                    // where that one's lets it through.
                    let at = c.clip_rect.center().x - rect.left();
                    let over = t.override_text_color.unwrap_or(Color32::TRANSPARENT);
                    let colour = over_faded(over, clip_colour(&layers, at), opacity);
                    t.override_text_color = Some(colour);
                    if colour.a() == 0 && around.is_none() {
                        c.shape = egui::Shape::Noop;
                    }
                } else {
                    words.push((c.clip_rect, t.clone()));
                    c.shape = egui::Shape::Noop;
                }
            });
        }
    });
    if rect.width() <= 0.0 {
        return r.inner;
    }
    // Strips of about two points, at most 128 across the box.
    let strips = (rect.width() / 2.0).ceil().clamp(1.0, 128.0) as usize;
    let step = rect.width() / strips as f32;
    let paint = ui.painter().clone();
    for (clip, text) in words {
        let seen = text.visual_bounding_rect().intersect(clip);
        let strip_at = |x: f32| ((x - rect.left()) / step).clamp(0.0, strips as f32);
        let across = strip_at(seen.left()).floor() as usize..strip_at(seen.right()).ceil() as usize;
        for k in across {
            let x0 = rect.left() + step * k as f32;
            let colour =
                over_premultiplied(own, clip_colour(&layers, x0 + step / 2.0 - rect.left()));
            if colour.a() == 0 && around.is_none() {
                continue;
            }
            // A hair wider than the strip, so no seam shows between two.
            let band = Rect::from_x_y_ranges(x0 - 0.25..=x0 + step + 0.25, clip.y_range());
            let mut t = text.clone();
            t.override_text_color = Some(colour);
            paint
                .with_clip_rect(band.intersect(clip))
                .add(egui::Shape::Text(t));
        }
    }
    if around.is_some() {
        // Every strip of these words, for the box around: this box's own and
        // those of the boxes in it.
        let end = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
        STRIPS.with_borrow_mut(|all| {
            all.append(&mut inside);
            all.push((layer, to..end));
        });
    }
    r.inner
}

thread_local! {
    /// The words' own colour in the box around the one being drawn, when
    /// that box is clipped to its words ([`draw_clipped_to_text`]).
    static CLIPPED: std::cell::Cell<Option<Color32>> = const { std::cell::Cell::new(None) };
    /// The shapes such boxes painted words as strips with, in the order
    /// painted, while a box around them is still being drawn.
    static STRIPS: std::cell::RefCell<Vec<(egui::LayerId, std::ops::Range<usize>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A `mask-image` this renderer can apply: one `linear-gradient()` running
/// straight down, up, right or left (`to bottom`, `180deg`, none), with
/// whether it runs across (`true`) and backwards. Anything else (a picture,
/// a slanted or radial gradient, `none`) leaves the box unmasked.
fn mask_gradient(value: &str) -> Option<(super::theme_gradient::Angled, bool, bool)> {
    let value = value.trim();
    if !css::starts_with_ignore_ascii_case(value, "linear-gradient(")
        || css::split_top_iter(value, ',').nth(1).is_some()
    {
        return None;
    }
    let g = super::theme_gradient::parse_any(value)?;
    let angle = g.angle.rem_euclid(360.0);
    let near = |a: f32| (angle - a).abs() < 0.01;
    let (across, back) = if near(180.0) {
        (false, false)
    } else if near(0.0) {
        (false, true)
    } else if near(90.0) {
        (true, false)
    } else if near(270.0) {
        (true, true)
    } else {
        return None;
    };
    Some((g, across, back))
}

/// The strips of `rect` a `mask-image` gradient lets through, each with the
/// mask's alpha there: strips of about two points (at most 256 along the
/// box) where the alpha changes, one strip for a run of the same alpha, none
/// where it is 0.
pub(crate) fn mask_bands(
    rect: Rect,
    pixels_per_point: f32,
    value: &str,
) -> Option<Vec<(Rect, f32)>> {
    let (g, across, back) = mask_gradient(value)?;
    let length = if across { rect.width() } else { rect.height() };
    if length.is_nan() || length <= 0.0 {
        return Some(Vec::new());
    }
    let g = super::theme_gradient::for_line(&g, length);
    let strips = (length / 2.0).ceil().clamp(1.0, 256.0) as usize;
    let step = length / strips as f32;
    let mut runs: Vec<(f32, f32, u8)> = Vec::new();
    for k in 0..strips {
        let t = (k as f32 + 0.5) / strips as f32;
        let along = if back { 1.0 - t } else { t };
        let alpha = super::theme_gradient::color_at(&g, along).a();
        let (a, b) = (step * k as f32, step * (k + 1) as f32);
        match runs.last_mut() {
            Some(run) if run.2 == alpha => run.1 = b,
            _ => runs.push((a, b, alpha)),
        }
    }
    let start = if across { rect.left() } else { rect.top() };
    Some(
        runs.into_iter()
            .filter(|run| run.2 > 0)
            .map(|(a, b, alpha)| {
                // Strip edges on whole pixels, as the clip is cut: two
                // strips meet with no gap and no overlap (an overlap drew
                // a brighter line across faded words).
                let snap = |x: f32| (x * pixels_per_point).round() / pixels_per_point;
                let a = if a <= 0.0 { start } else { snap(start + a) };
                let b = if b >= length - 1e-3 {
                    start + length
                } else {
                    snap(start + b)
                };
                let band = if across {
                    Rect::from_x_y_ranges(a..=b, rect.y_range())
                } else {
                    Rect::from_x_y_ranges(rect.x_range(), a..=b)
                };
                (band.intersect(rect), f32::from(alpha) / 255.0)
            })
            .collect(),
    )
}

/// Apply `mask-image: value` to what was painted on `layer` from shape
/// `from` on (a box and everything in it) over the box `rect`, as Chromium
/// does: the mask's alpha fades the box's painting where it falls, and
/// nothing shows outside the box. Each shape is painted again in each strip
/// of [`mask_bands`] it reaches, at the strip's alpha. `false` (and nothing
/// changed) when the value is not a mask this renderer applies.
pub(crate) fn apply_mask(
    ctx: &egui::Context,
    layer: egui::LayerId,
    from: usize,
    rect: Rect,
    value: &str,
) -> bool {
    let Some(bands) = mask_bands(rect, ctx.pixels_per_point(), value) else {
        return false;
    };
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let to = list.next_idx().0;
        let mut painted = Vec::new();
        for i in from..to {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                if !matches!(c.shape, egui::Shape::Noop) {
                    painted.push(c.clone());
                    c.shape = egui::Shape::Noop;
                }
            });
        }
        for c in painted {
            let bounds = c.shape.visual_bounding_rect();
            for (band, alpha) in &bands {
                let clip = c.clip_rect.intersect(*band);
                if !clip.is_positive() || (bounds.is_finite() && !bounds.intersects(*band)) {
                    continue;
                }
                let mut shape = c.shape.clone();
                if *alpha < 1.0 {
                    fade_shape(&mut shape, *alpha);
                }
                list.add(clip, shape);
            }
        }
    });
    true
}

/// `shape` at `alpha` of its opacity, as an element's `opacity` fades it.
fn fade_shape(shape: &mut egui::Shape, alpha: f32) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for s in shapes {
                fade_shape(s, alpha);
            }
        }
        egui::Shape::Text(t) => t.opacity_factor *= alpha,
        _ => egui::epaint::shape_transform::adjust_colors(shape, move |c| {
            if *c != Color32::PLACEHOLDER {
                *c = c.gamma_multiply(alpha);
            }
        }),
    }
}

/// One background layer of a box painted through its words: where it lies
/// across the box (`x`, `width`) and its colours from left to right.
struct ClipLayer {
    x: f32,
    width: f32,
    stops: Vec<(f32, Color32)>,
}

fn clips_to_text(style: &Style) -> bool {
    style.background_clip.as_deref().is_some_and(|c| {
        c.trim()
            .trim_end_matches("!important")
            .split(',')
            .any(|part| part.trim().eq_ignore_ascii_case("text"))
    })
}

/// The background layers of `style` over `rect`, top layer first. Only
/// `linear-gradient()`s and `background-color` (as the bottom layer) are
/// read; their colours run along the box's width.
fn clip_layers(style: &Style, rect: Rect, font: f32, cx: &Cx) -> Vec<ClipLayer> {
    let w = rect.width();
    let mut layers = Vec::new();
    if let Some(images) = style.background_image.as_deref() {
        let images = css::resolve_vars(images, cx.vars);
        let sizes = style.background_size.clone().unwrap_or_default();
        let sizes = css::split_top(&sizes, ',');
        let positions = style.background_position.clone().unwrap_or_default();
        let positions = css::split_top(&positions, ',');
        let pick = |list: &[&str], i: usize| -> String {
            list.get(i)
                .or(list.last())
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default()
        };
        for (i, image) in css::split_top(&images, ',').iter().enumerate() {
            let size = pick(&sizes, i);
            let width = css::words(&size)
                .first()
                .filter(|v| !matches!(**v, "auto" | "cover" | "contain"))
                .and_then(|v| css::length(v, font, w, cx.viewport))
                .unwrap_or(w)
                .max(0.0);
            let Some(stops) = gradient_stops(image, font, width, cx.viewport) else {
                continue;
            };
            let position = pick(&positions, i);
            let free = w - width;
            let x = match css::words(&position).first().copied().unwrap_or("0") {
                "left" => 0.0,
                "center" => free / 2.0,
                "right" => free,
                v => css::length(v, font, free, cx.viewport).unwrap_or(0.0),
            };
            layers.push(ClipLayer { x, width, stops });
        }
    }
    if let Some(bg) = cx.color(&style.background_color)
        && bg.a() > 0
        && w > 0.0
    {
        layers.push(ClipLayer {
            x: 0.0,
            width: w,
            stops: vec![(0.0, bg), (1.0, bg)],
        });
    }
    layers
}

/// The colour stops of a `linear-gradient()`, at fractions of its length.
/// Stops without a place share the room between their neighbours.
fn gradient_stops(
    image: &str,
    font: f32,
    width: f32,
    viewport: [f32; 2],
) -> Option<Vec<(f32, Color32)>> {
    let lower = image.trim().to_ascii_lowercase();
    let inner = css::func(&lower, "linear-gradient")?;
    let mut parts = css::split_top(inner, ',');
    if parts.first().is_some_and(|p| {
        let p = p.trim();
        p.starts_with("to ") || p.ends_with("deg") || p.ends_with("turn") || p.ends_with("rad")
    }) {
        parts.remove(0);
    }
    let mut stops: Vec<(Option<f32>, Color32)> = Vec::new();
    for part in parts {
        let words = css::words(part.trim());
        let colour = css::color(words.first()?)?;
        let at = words.get(1).and_then(|p| {
            let p = p.trim();
            if p == "0" {
                Some(0.0)
            } else if let Some(n) = p
                .strip_suffix('%')
                .and_then(|n| n.trim().parse::<f32>().ok())
            {
                Some(n / 100.0)
            } else if width > 0.0 {
                css::length(p, font, width, viewport).map(|px| (px / width).clamp(0.0, 1.0))
            } else {
                None
            }
        });
        stops.push((at, colour));
    }
    if stops.is_empty() {
        return None;
    }
    let last = stops.len() - 1;
    if stops[0].0.is_none() {
        stops[0].0 = Some(0.0);
    }
    if stops[last].0.is_none() {
        stops[last].0 = Some(1.0);
    }
    // Places left out are spread evenly between the stops that have one.
    let mut i = 0;
    while i < stops.len() {
        if stops[i].0.is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let end = (i..stops.len())
            .find(|&j| stops[j].0.is_some())
            .unwrap_or(last);
        let (a, b) = (stops[start].0.unwrap_or(0.0), stops[end].0.unwrap_or(1.0));
        for (j, stop) in stops.iter_mut().enumerate().take(end).skip(i) {
            stop.0 = Some(a + (b - a) * (j - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    Some(
        stops
            .into_iter()
            .map(|(at, c)| (at.unwrap_or(0.0), c))
            .collect(),
    )
}

/// The colour the layers paint at `x` points from the box's left edge, top
/// layer over the ones under it.
fn clip_colour(layers: &[ClipLayer], x: f32) -> Color32 {
    let mut out = Color32::TRANSPARENT;
    for layer in layers.iter().rev() {
        if layer.width <= 0.0 || x < layer.x || x > layer.x + layer.width {
            continue;
        }
        let t = (x - layer.x) / layer.width;
        out = over_premultiplied(stop_colour(&layer.stops, t), out);
    }
    out
}

/// `top` over `under`, keeping what shows through (premultiplied colours).
fn over_premultiplied(top: Color32, under: Color32) -> Color32 {
    over_faded(top, under, 1.0)
}

/// [`over_premultiplied`], the two faded by `opacity` as one: `top` was
/// painted with it, `under` is as the style has it.
fn over_faded(top: Color32, under: Color32, opacity: f32) -> Color32 {
    let keep = (opacity - f32::from(top.a()) / 255.0).max(0.0);
    let mix = |t: u8, u: u8| (f32::from(t) + f32::from(u) * keep).round().min(255.0) as u8;
    Color32::from_rgba_premultiplied(
        mix(top.r(), under.r()),
        mix(top.g(), under.g()),
        mix(top.b(), under.b()),
        mix(top.a(), under.a()),
    )
}

fn stop_colour(stops: &[(f32, Color32)], t: f32) -> Color32 {
    let Some(first) = stops.first() else {
        return Color32::TRANSPARENT;
    };
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if t <= b {
            let f = if b > a { (t - a) / (b - a) } else { 1.0 };
            return css_motion::Lerp::lerp(&ca, &cb, f);
        }
    }
    stops[stops.len() - 1].1
}

/// Turn a painted shape by `rot` radians clockwise about `centre`.
fn turn_shape(shape: &mut egui::Shape, centre: Pos2, rot: f32) {
    let turn = egui::emath::Rot2::from_angle(rot);
    let at = |p: Pos2| centre + turn * (p - centre);
    match shape {
        egui::Shape::Vec(shapes) => {
            for s in shapes {
                turn_shape(s, centre, rot);
            }
        }
        egui::Shape::Rect(r) => {
            r.rect = Rect::from_center_size(at(r.rect.center()), r.rect.size());
            r.angle += rot;
        }
        egui::Shape::Text(t) => {
            t.pos = at(t.pos);
            t.angle += rot;
        }
        egui::Shape::Circle(c) => c.center = at(c.center),
        egui::Shape::Ellipse(e) => {
            e.center = at(e.center);
            e.angle += rot;
        }
        egui::Shape::LineSegment { points, .. } => {
            for p in points {
                *p = at(*p);
            }
        }
        egui::Shape::Path(p) => {
            for q in &mut p.points {
                *q = at(*q);
            }
        }
        egui::Shape::Mesh(m) => {
            let m = std::sync::Arc::make_mut(m);
            for v in &mut m.vertices {
                v.pos = at(v.pos);
            }
        }
        egui::Shape::QuadraticBezier(b) => {
            for p in &mut b.points {
                *p = at(*p);
            }
        }
        egui::Shape::CubicBezier(b) => {
            for p in &mut b.points {
                *p = at(*p);
            }
        }
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
    }
}

/// Mirror a painted shape horizontally (`flip_x`) and/or vertically (`flip_y`)
/// about `centre` (for CSS `scaleX(-1)` / `scaleY(-1)` / `scale(-1, 1)`).
fn flip_shape(shape: &mut egui::Shape, centre: Pos2, flip_x: bool, flip_y: bool) {
    let at = |p: Pos2| {
        Pos2::new(
            if flip_x { 2.0 * centre.x - p.x } else { p.x },
            if flip_y { 2.0 * centre.y - p.y } else { p.y },
        )
    };
    let odd = flip_x ^ flip_y;
    match shape {
        egui::Shape::Vec(shapes) => {
            for s in shapes {
                flip_shape(s, centre, flip_x, flip_y);
            }
        }
        egui::Shape::Rect(r) => {
            r.rect = Rect::from_center_size(at(r.rect.center()), r.rect.size());
            if odd {
                r.angle = -r.angle;
            }
            let c = r.corner_radius;
            let c = if flip_x {
                CornerRadius {
                    nw: c.ne,
                    ne: c.nw,
                    se: c.sw,
                    sw: c.se,
                }
            } else {
                c
            };
            r.corner_radius = if flip_y {
                CornerRadius {
                    nw: c.sw,
                    ne: c.se,
                    se: c.ne,
                    sw: c.nw,
                }
            } else {
                c
            };
            if let Some(brush) = r.brush.as_mut() {
                let b = std::sync::Arc::make_mut(brush);
                if flip_x {
                    std::mem::swap(&mut b.uv.min.x, &mut b.uv.max.x);
                }
                if flip_y {
                    std::mem::swap(&mut b.uv.min.y, &mut b.uv.max.y);
                }
            }
        }
        egui::Shape::Text(t) => {
            t.pos = at(t.pos);
            if odd {
                t.angle = -t.angle;
            }
        }
        egui::Shape::Circle(c) => c.center = at(c.center),
        egui::Shape::Ellipse(e) => {
            e.center = at(e.center);
            if odd {
                e.angle = -e.angle;
            }
        }
        egui::Shape::LineSegment { points, .. } => {
            for p in points {
                *p = at(*p);
            }
        }
        egui::Shape::Path(p) => {
            for q in &mut p.points {
                *q = at(*q);
            }
        }
        egui::Shape::Mesh(m) => {
            let m = std::sync::Arc::make_mut(m);
            for v in &mut m.vertices {
                v.pos = at(v.pos);
            }
            if odd {
                for tri in m.indices.as_chunks_mut::<3>().0 {
                    tri.swap(1, 2);
                }
            }
        }
        egui::Shape::QuadraticBezier(b) => {
            for p in &mut b.points {
                *p = at(*p);
            }
        }
        egui::Shape::CubicBezier(b) => {
            for p in &mut b.points {
                *p = at(*p);
            }
        }
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
    }
}

thread_local! {
    /// Active `<details>` element's first `<summary>` child id and open state,
    /// so `<summary>` draws its disclosure chevron cleanly even when nested.
    static DETAILS_SUMMARY: std::cell::Cell<Option<(u64, bool)>> = const { std::cell::Cell::new(None) };
    /// The element about to be drawn is an item of a column that centres
    /// its items (`align-items: center`): like a flex item there, a row
    /// with no width of its own takes its content's width, not the column's.
    static SHRINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The element about to be drawn is an item of a plugin column that
    /// stretches its items (a block's children): a block with a background
    /// or border is as wide as the column, as in CSS (multipleplaylists'
    /// song box was as wide as its words).
    static IN_COLUMN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// That column is a flex column: its items are stretched to its width
    /// whatever their tag (DownloadManager's nav buttons, each a full-width
    /// row with its highlight across the nav).
    static FLEX_COLUMN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The element about to be drawn is an item of a flex column that
    /// centres or ends its items (`align-items: center`, `flex-end`): as in
    /// CSS it is as wide as what it holds (up to the column's width), so it
    /// can stand in the middle or at the end (betterFullscreen's "No lyrics
    /// available" sat at the column's left edge).
    static FIT_ITEM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The next box is a positioned element [`positioned`] placed, whose
    /// position and transform it took off the style: whether it forms a
    /// stacking context, read before they went.
    static OWN_CONTEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The outer height the flex container gives the next element, margins
    /// included: a row that stretches its items (`align-items: stretch`,
    /// a flex row's default) or a column sharing its free height among
    /// items that grow (`flex: 1`). DownloadManager's window nav runs the
    /// window's height, its start menu's footer sits at the foot.
    static GIVEN_HEIGHT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// Set while a plugin box draws what it holds.
    static NESTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The definite content height of the box whose children are being
    /// drawn: what their `%` heights are a share of, as in CSS (a fullscreen
    /// view's `height: 100%` column in its `100vh` player). Without one a
    /// `%` height is a share of the room left, at most 400 points.
    static CONTAINER_HEIGHT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// Active rounded clipping box from an enclosing `overflow: hidden` /
    /// `overflow: clip` element so positioned/blurred gradient meshes stay
    /// strictly inside its rounded padding box.
    static OVERFLOW_CLIP: std::cell::Cell<Option<(Rect, CornerRadius)>> = const { std::cell::Cell::new(None) };
    /// True while laying out flow children inside a non-scrolling box that
    /// clips overflow and has a definite width or `max-width`, so a
    /// `width: max-content` descendant measures at its unconstrained natural
    /// width without stretching the clipped container past its bound.
    static CLIPPED_FLOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// While what plugins put in the open context menu is drawn: the fill of
    /// a row under the pointer ([`menu_column`]).
    static MENU_HOVER: std::cell::Cell<Option<Color32>> = const { std::cell::Cell::new(None) };
    /// Non-transparent backgrounds painted by `under` or `between` positioned
    /// siblings of the current container, so transparent flow children above
    /// them (such as an active segmented-control button over an absolute white
    /// pill) compute `readable()` against the actual painted backdrop.
    static SIBLING_BACKS: std::cell::RefCell<Vec<(Rect, Color32)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// True while painting `under`/`between` positioned layers so their solid
    /// fills are pushed into `SIBLING_BACKS`.
    static RECORDING_BACKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn clips_overflow(style: &Style) -> bool {
    [
        style.overflow.as_deref(),
        style.overflow_x.as_deref(),
        style.overflow_y.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|v| {
        v.split_whitespace()
            .any(|t| matches!(t, "hidden" | "clip" | "auto" | "scroll" | "overlay"))
    })
}

fn clip_shape_rounded(shape: &mut egui::Shape, rect: Rect, corners: CornerRadius) {
    match shape {
        egui::Shape::Mesh(mesh) => {
            let clipped = plugin_dom::clip_mesh_rounded(mesh, rect, corners);
            *shape = egui::Shape::mesh(clipped);
        }
        egui::Shape::Rect(rs) => {
            rs.rect = rs.rect.intersect(rect);
            if corners != CornerRadius::ZERO {
                rs.corner_radius = corners;
            }
        }
        egui::Shape::Vec(shapes) => {
            for s in shapes {
                clip_shape_rounded(s, rect, corners);
            }
        }
        _ => {}
    }
}

fn is_max_content(v: &Option<String>, vars: &BTreeMap<String, String>) -> bool {
    v.as_deref().is_some_and(|s| {
        css::resolve_vars_cow(s, vars)
            .trim()
            .eq_ignore_ascii_case("max-content")
    })
}

/// Where a flex row (`row`, `display`, `style`) puts its items across:
/// the part of the room an item leaves under it that goes above it (0.5
/// for `align-items: center`, 1 for `flex-end`), or `None` where egui's row
/// places them (a stretching or wrapping row, or `flex-start`). In a
/// plugin window's page a row that says nothing centres its items too.
fn across_part(row: bool, display: &str, style: &Style, stretch_items: bool) -> Option<f32> {
    if !row || stretch_items || wraps(style) || !display.contains("flex") {
        return None;
    }
    match style.align_items.as_deref().map(str::trim) {
        Some(a) if a.contains("center") => Some(0.5),
        Some("flex-end" | "end" | "self-end") => Some(1.0),
        None => plugin_dom::drawing_page().then_some(0.5),
        _ => None,
    }
}

/// Where a flex item's own `align-self` puts it across its line, over its
/// container's `align-items`: the part of the room it leaves that goes
/// before it (0 the start, 0.5 the middle, 1 the end), `Some(None)` for
/// `stretch`, and `None` where it says nothing (`auto`).
fn self_part(child: &VNode) -> Option<Option<f32>> {
    match child.style.align_self.as_deref().map(str::trim)? {
        "center" => Some(Some(0.5)),
        "flex-end" | "end" | "self-end" => Some(Some(1.0)),
        "flex-start" | "start" | "self-start" | "baseline" | "first baseline" => Some(Some(0.0)),
        "stretch" | "normal" => Some(None),
        _ => None,
    }
}

/// Draws `child`, an item of a row whose content is `row_h` points tall,
/// `part` of the way down the room it leaves under it ([`across_part`]),
/// by its height last frame, and notes its height for the next (an item
/// beside a taller one: betterFullscreen's song words beside the cover,
/// miniplayer's cover beside its song details). With `width` the item is
/// that wide (a growing item's share). Such a row stretches no item. Returns
/// whether anything was drawn and the item's height.
fn draw_across(
    ui: &mut egui::Ui,
    child: &VNode,
    row_h: f32,
    part: f32,
    width: Option<f32>,
    inherit: Inherit,
    cx: &Cx,
) -> (bool, f32) {
    let id = egui::Id::new(("luna-cross", child.id));
    let last: Option<f32> = ui.data(|d| d.get_temp(id));
    let skip = last.map_or(0.0, |h| ((row_h - h) * part).max(0.0));
    let at = ui.cursor().min;
    let room = vec2(width.unwrap_or(ui.available_width()), ui.available_height());
    let mut cell = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(egui::pos2(at.x, at.y + skip), room))
            .layout(Layout::top_down(Align::Min)),
    );
    if let Some(w) = width {
        cell.set_width(w);
    }
    let shown = draw(&mut cell, child, inherit, cx);
    let r = cell.min_rect();
    let h = r.height();
    ui.advance_cursor_after_rect(Rect::from_min_max(
        at,
        egui::pos2(r.max.x.max(at.x), at.y + skip + h),
    ));
    if last.is_none_or(|l| (l - h).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, h));
        plugin_dom::request_frame(ui.ctx());
    }
    (shown, h)
}

/// Draw `child` as a flex item that is `given` points tall (margins
/// included) when its container sets that, else at its own height.
fn draw_given(
    ui: &mut egui::Ui,
    child: &VNode,
    given: Option<f32>,
    inherit: Inherit,
    cx: &Cx,
) -> bool {
    GIVEN_HEIGHT.with(|s| s.set(given));
    let drawn = draw(ui, child, inherit, cx);
    GIVEN_HEIGHT.with(|s| s.set(None));
    drawn
}

/// The height element `id` would take, margins included, if nothing held
/// it (a flex share, a scroll box): its own `height`, else what it holds,
/// within its `min-height` and `max-height`. Only an element drawn in this
/// pass has one.
fn natural_of(ui: &egui::Ui, id: u64) -> Option<f32> {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data(|d| d.get_temp::<(u64, f32)>(egui::Id::new(("luna-natural", id))))
        .filter(|(p, _)| *p == pass)
        .map(|(_, h)| h)
}

fn note_natural(ui: &egui::Ui, id: u64, h: f32) {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| d.insert_temp(egui::Id::new(("luna-natural", id)), (pass, h)));
}

/// Whether a flex container `style` lets its items run onto more lines.
fn wraps(style: &Style) -> bool {
    style
        .flex_wrap
        .as_deref()
        .is_some_and(|w| w.trim().starts_with("wrap"))
}

/// Split `widths` (each item's outer width) into the lines of a wrapping
/// flex row `room` wide with `gap` between items: the index ranges of
/// each line. An item wider than the room has a line of its own.
fn wrap_lines(widths: &[f32], room: f32, gap: f32) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if i > start && used + gap + w > room + 0.5 {
            lines.push(start..i);
            start = i;
            used = *w;
        } else {
            used += if i > start { gap + w } else { *w };
        }
    }
    if start < widths.len() {
        lines.push(start..widths.len());
    }
    lines
}

/// [`draw`] after animation and transforms are worked out. `stretch`
/// scales the box's own width and height (`scaleX`/`scaleY`).
fn draw_box(
    ui: &mut egui::Ui,
    node: &VNode,
    style: &Style,
    rot: f32,
    stretch: Vec2,
    parent: Inherit,
    cx: &Cx,
) -> bool {
    let under_pointer = plugin_dom::under_pointer();
    let shrink = SHRINK.with(|s| s.replace(false));
    let fit_item = FIT_ITEM.with(|s| s.replace(false));
    // What a `%` height or max-height is a share of.
    let basis = CONTAINER_HEIGHT
        .with(std::cell::Cell::get)
        .unwrap_or_else(|| ui.available_height().min(400.0));
    let in_column = IN_COLUMN.with(|s| s.replace(false));
    let flex_item = FLEX_COLUMN.with(|s| s.replace(false));
    let placed_context = OWN_CONTEXT.with(|s| s.replace(false));
    // Pictures keep their own height (they are not stretched here).
    let given = GIVEN_HEIGHT
        .with(|s| s.replace(None))
        .filter(|_| !matches!(node.tag.as_str(), "img" | "svg" | "canvas" | "video"));
    if style.hidden()
        || matches!(node.tag.as_str(), "style" | "script" | "template" | "audio")
        || (node.tag == "canvas" && !super::luna_canvas::has_frame(node))
        || (node.tag == "video" && !super::luna_video::has_clip(node))
    {
        return false;
    }
    if attr(node, "hidden").is_some() {
        return false;
    }
    // A picture with no width of its own, in a column that centres its
    // items: its box is the picture's, in the middle of the column, as a
    // browser sizes it. qr-share's QR code sat at the left of a box as wide
    // as its `max-width: 90%`.
    if shrink
        && style.width.is_none()
        && matches!(node.tag.as_str(), "img" | "svg" | "canvas" | "video")
        && let Some([nw, nh]) = node.natural
        && nw > 0.0
        && nh > 0.0
    {
        let room = cx
            .len(&style.max_width, parent.size, ui.available_width())
            .unwrap_or(f32::INFINITY)
            .min(ui.available_width());
        let size = vec2(nw.min(room).max(1.0), ui.available_height());
        // Its `max-width` is spent: a share of the column, not of its box.
        let own = Style {
            max_width: None,
            ..style.clone()
        };
        return ui
            .allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                draw_box(ui, node, &own, rot, stretch, parent, cx)
            })
            .inner;
    }
    let mut inherit = parent;
    if let Some(c) = cx.color(&style.color) {
        inherit.color = c;
    }
    if let Some(size) = heading_size(&node.tag) {
        inherit.size = size;
        inherit.weight = 700;
    }
    // A browser's own style for a button, `font: -webkit-small-control`,
    // is not inherited from the page: 13.33 px, normal weight, Arial on
    // Windows (qr-share's Save and Close), unless the plugin sets its own.
    // A button wearing TIDAL's own module classes (LangRomanizer's copy of
    // the Lyrics pill, multipleplaylists' menu row) takes TIDAL's
    // stylesheet's font, which is the page's.
    // `inherit` (a reset's `font: inherit`: koreansearch's result rows)
    // keeps what the parent has.
    let inherits = |v: &Option<String>| v.as_deref().is_some_and(|v| v.trim() == "inherit");
    if node.tag == "button" && !tidal_styled(node) {
        if !inherits(&style.font_size) {
            inherit.size = 40.0 / 3.0;
        }
        if !inherits(&style.font_weight) {
            inherit.weight = 400;
        }
        if !inherits(&style.font_style) {
            inherit.italic = false;
        }
        if style.font_family.is_none() {
            inherit.family = plugin_dom::element_font_id(BUTTON_FONT);
        }
    }
    // The browser's own sheet: `strong` and `b` are `bolder` than their
    // parent, `em` and `i` italic (DownloadManager's About text).
    match node.tag.as_str() {
        "strong" | "b" => inherit.weight = bolder(parent.weight),
        "em" | "i" | "cite" | "dfn" | "var" => inherit.italic = true,
        _ => {}
    }
    // `text-overflow` cuts a block's own line of words, spans in it
    // included, not what a block inside it holds.
    if !inline_level(node) {
        inherit.ellipsis = false;
    }
    // Lists: `ul` draws discs and `ol` numbers unless the list says
    // otherwise; the items inherit it.
    match node.tag.as_str() {
        "ul" => inherit.marker = Marker::Disc,
        "ol" => inherit.marker = Marker::Decimal,
        _ => {}
    }
    if let Some(m) = style.list_style_type.as_deref().and_then(Marker::parse) {
        inherit.marker = m;
    }
    if let Some(size) = cx.len(&style.font_size, parent.size, parent.size) {
        inherit.size = size.clamp(6.0, 96.0);
    }
    if let Some(w) = style
        .font_weight
        .as_ref()
        .filter(|_| !inherits(&style.font_weight))
    {
        inherit.weight = css::weight(w);
    }
    if let Some(s) = style
        .font_style
        .as_ref()
        .filter(|_| !inherits(&style.font_style))
    {
        inherit.italic = s.contains("italic") || s.contains("oblique");
    }
    // Text inside takes the element's family too (lyrics-everywhere sets
    // `font-family: system-ui` on its box, not on the words).
    if let Some(f) = style
        .font_family
        .as_ref()
        .filter(|_| !inherits(&style.font_family))
    {
        inherit.family = plugin_dom::element_font_id(f);
    }
    if let Some(t) = &style.text_transform {
        inherit.upper = t.trim() == "uppercase";
    }
    if let Some(raw_fill) = style.fill.as_deref().map(str::trim)
        && !raw_fill.is_empty()
        && !raw_fill.eq_ignore_ascii_case("inherit")
    {
        let resolved = css::resolve_vars_cow(raw_fill, cx.vars);
        let f = resolved.trim();
        if f.eq_ignore_ascii_case("none") {
            inherit.fill = None;
            inherit.svg.fill = SvgPaint::None;
        } else if f.eq_ignore_ascii_case("currentcolor") {
            inherit.fill = Some(inherit.color);
            inherit.svg.fill = SvgPaint::CurrentColor;
        } else if let Some(fill) = css::color(f) {
            inherit.fill = Some(fill);
            inherit.svg.fill = SvgPaint::Color(fill);
        }
    }
    if let Some(raw_stroke) = style.stroke.as_deref().map(str::trim)
        && !raw_stroke.is_empty()
        && !raw_stroke.eq_ignore_ascii_case("inherit")
    {
        let resolved = css::resolve_vars_cow(raw_stroke, cx.vars);
        let s = resolved.trim();
        if s.eq_ignore_ascii_case("none") {
            inherit.svg.stroke = SvgPaint::None;
        } else if s.eq_ignore_ascii_case("currentcolor") {
            inherit.svg.stroke = SvgPaint::CurrentColor;
        } else if let Some(c) = css::color(s) {
            inherit.svg.stroke = SvgPaint::Color(c);
        }
    }
    if let Some(raw_sw) = style.stroke_width.as_deref().map(str::trim)
        && !raw_sw.is_empty()
        && !raw_sw.eq_ignore_ascii_case("inherit")
    {
        let resolved = css::resolve_vars_cow(raw_sw, cx.vars);
        let s = resolved.trim();
        if let Some(w) = css::length(s, inherit.size, 0.0, cx.viewport)
            .or_else(|| s.parse::<f32>().ok())
            .filter(|w| w.is_finite() && *w >= 0.0)
        {
            inherit.svg.stroke_width = Some(w);
        }
    }
    if let Some(raw_cap) = style.stroke_linecap.as_deref().map(str::trim) {
        let resolved = css::resolve_vars_cow(raw_cap, cx.vars);
        match resolved.trim().to_ascii_lowercase().as_str() {
            "butt" => inherit.svg.stroke_linecap = Some("butt"),
            "round" => inherit.svg.stroke_linecap = Some("round"),
            "square" => inherit.svg.stroke_linecap = Some("square"),
            _ => {}
        }
    }
    if let Some(raw_join) = style.stroke_linejoin.as_deref().map(str::trim) {
        let resolved = css::resolve_vars_cow(raw_join, cx.vars);
        match resolved.trim().to_ascii_lowercase().as_str() {
            "miter" => inherit.svg.stroke_linejoin = Some("miter"),
            "round" => inherit.svg.stroke_linejoin = Some("round"),
            "bevel" => inherit.svg.stroke_linejoin = Some("bevel"),
            "arcs" => inherit.svg.stroke_linejoin = Some("arcs"),
            "miter-clip" => inherit.svg.stroke_linejoin = Some("miter-clip"),
            _ => {}
        }
    }
    if let Some(lh) = style
        .line_height
        .as_deref()
        .and_then(|v| LineHeight::parse(v, inherit.size, cx.viewport))
    {
        inherit.line_height = lh;
    }
    if let Some(t) = &style.text_shadow {
        let t = css::resolve_vars_cow(t, cx.vars);
        inherit.shadow = text_shadows(&t, inherit.size, inherit.color, cx);
    }
    // A blur applies to everything inside the element, whatever their own
    // `filter` says (radiant-lyrics blurs lines away from the sung one by
    // `.035em` to `.07em`).
    if let Some(f) = style.filter.as_deref() {
        let f = css::resolve_vars_cow(f, cx.vars);
        if let Some(r) =
            blur_radius(&f).and_then(|r| css::length(r, inherit.size, 0.0, cx.viewport))
        {
            inherit.blur = inherit.blur.max(r);
        }
    }
    if node.tag == "#text" {
        let Some(text) = node.text.as_deref().filter(|t| !t.trim().is_empty()) else {
            return false;
        };
        let wrap = if inherit.ellipsis {
            Some(egui::TextWrapMode::Truncate)
        } else {
            (!breakable(text)).then_some(egui::TextWrapMode::Extend)
        };
        let text = rich(ui.ctx(), text, inherit, style);
        add_text(ui, text, wrap, inherit);
        return true;
    }

    let opacity = style.opacity.as_deref().and_then(css::opacity);
    let font = inherit.size;
    let clipped_text = clips_to_text(style);
    let bg_resolved = if clipped_text {
        None
    } else {
        style.background_image.as_deref().map(|b| {
            let kept = super::theme_gradient::keep_spin_cow(b, cx.vars);
            match kept {
                std::borrow::Cow::Borrowed(s) => css::resolve_vars_cow(s, cx.vars),
                std::borrow::Cow::Owned(s) => {
                    std::borrow::Cow::Owned(css::resolve_vars(&s, cx.vars))
                }
            }
        })
    };
    let mask_resolved = style
        .mask_image
        .as_deref()
        .map(|m| css::resolve_vars_cow(m, cx.vars));
    let has_radial_mask = mask_resolved
        .as_deref()
        .is_some_and(plugin_dom::is_radial_mask);
    let gradient = bg_resolved.as_deref().and_then(box_gradients);
    let fill = if clipped_text {
        None
    } else {
        cx.color(&style.background_color)
            .or_else(|| bg_resolved.as_deref().and_then(css::first_color_in))
            .or_else(|| menu_row_fill(ui, node, egui::Id::new(("luna-box", node.id))))
    };
    let recording_backs = RECORDING_BACKS.with(|r| r.get());
    let mut under_lit = false;
    let has_sibling_backs = !recording_backs && SIBLING_BACKS.with(|b| !b.borrow().is_empty());
    if has_sibling_backs
        && let Some(prev_box) =
            ui.data(|d| d.get_temp::<Rect>(egui::Id::new(("luna-box", node.id))))
    {
        let center = prev_box.center();
        SIBLING_BACKS.with(|b| {
            for (idx, &(sr, sc)) in b.borrow().iter().enumerate() {
                if idx < 64 && (inherit.seen_backs & (1u64 << idx)) == 0 && sr.contains(center) {
                    inherit.back = over(sc, inherit.back);
                    inherit.seen_backs |= 1u64 << idx;
                    under_lit = true;
                }
            }
        });
    }
    // The box's fill lies over what is behind it; the text over it is the
    // plugin's colour when that reads there.
    if let Some(fill) = fill {
        inherit.back = over(fill, inherit.back);
        if fill.a() == 255 {
            SIBLING_BACKS.with(|b| {
                let n = b.borrow().len().min(64);
                if n == 64 {
                    inherit.seen_backs = u64::MAX;
                } else if n > 0 {
                    inherit.seen_backs |= (1u64 << n) - 1;
                }
            });
        }
    }
    if fill.is_some() || under_lit || style.color.is_some() {
        inherit.color = readable(inherit.color, inherit.back);
    }
    // The shorthand, then the sides a longhand sets after it (miniplayer's
    // button: `margin-left: 8px; margin-top: 4px`).
    let sides = |short: Option<&String>, long: [Option<&String>; 4]| {
        let mut out = short.map(|p| css::sides(&css::resolve_vars_cow(p, cx.vars), font));
        for (i, side) in long.into_iter().enumerate() {
            if let Some(v) = side
                && let Some(n) = cx.len_str(v, font, 0.0)
            {
                out.get_or_insert([0.0; 4])[i] = n;
            }
        }
        out
    };
    let padding = sides(
        style.padding.as_ref(),
        [
            style.padding_top.as_ref(),
            style.padding_right.as_ref(),
            style.padding_bottom.as_ref(),
            style.padding_left.as_ref(),
        ],
    );
    let margin = sides(
        style.margin.as_ref(),
        [
            style.margin_top.as_ref(),
            style.margin_right.as_ref(),
            style.margin_bottom.as_ref(),
            style.margin_left.as_ref(),
        ],
    );
    let border_width_resolved = style
        .border_width
        .as_deref()
        .map(|bw| css::resolve_vars_cow(bw, cx.vars));
    let border_resolved = style
        .border
        .as_deref()
        .map(|b| css::resolve_vars_cow(b, cx.vars));
    let border = border_resolved
        .as_deref()
        .and_then(css::border)
        .or_else(|| {
            // `border: none` and then one side's own (`border-left: 3px
            // solid`: DownloadManager's open nav item has its blue bar):
            // that side is drawn, the others stay at 0.
            let v = border_width_resolved.as_deref()?;
            let widest = css::words_iter(v)
                .filter_map(|w| css::border_length(w, font, cx.viewport))
                .fold(0.0_f32, f32::max);
            (widest > 0.0).then_some((widest, inherit.color))
        });
    // `border-color`: one colour for all sides, or each side's own (a
    // spinner's bright top arc). `currentcolor` is the text's colour.
    let sides: Option<[Color32; 4]> = border.and_then(|_| {
        let v = css::resolve_vars_cow(style.border_color.as_deref()?, cx.vars);
        let mut c = [Color32::TRANSPARENT; 4];
        let mut count = 0usize;
        for w in css::words_iter(&v) {
            let parsed = if w.eq_ignore_ascii_case("currentcolor") {
                Some(inherit.color)
            } else {
                css::color(w)
            };
            if let Some(col) = parsed {
                c[count] = col;
                count += 1;
                if count == 4 {
                    break;
                }
            }
        }
        match count {
            1 => Some([c[0]; 4]),
            2 => Some([c[0], c[1], c[0], c[1]]),
            3 => Some([c[0], c[1], c[2], c[1]]),
            4 => Some(c),
            _ => None,
        }
    });
    let border = match (border, sides) {
        (Some((w, _)), Some(s)) => Some((w, s[0])),
        (b, _) => b,
    };
    let sides = sides.filter(|s| s.iter().any(|c| *c != s[0]));
    // Sides of their own widths (`border-bottom: 0`), when they differ.
    let widths: Option<[f32; 4]> = border.and_then(|_| {
        let v = border_width_resolved.as_deref()?;
        let mut w = [0.0f32; 4];
        let mut count = 0usize;
        for tok in css::words_iter(v) {
            w[count] = css::border_length(tok, font, cx.viewport).unwrap_or(0.0);
            count += 1;
            if count == 4 {
                break;
            }
        }
        let four = match count {
            1 => [w[0]; 4],
            2 => [w[0], w[1], w[0], w[1]],
            3 => [w[0], w[1], w[2], w[1]],
            4 => w,
            _ => return None,
        };
        four.iter().any(|x| *x != four[0]).then_some(four)
    });
    // `dashed` and `dotted` borders: Chromium's dashes are three widths long
    // with about two widths between (custom-fonts' pink tag: 6 and 4 points
    // at 2), dots one width with one between.
    let dash = border.and_then(|(w, _)| {
        let v = border_resolved.as_deref()?;
        if css::find_ignore_ascii_case(v, "dashed").is_some() {
            Some((3.0 * w, 2.0 * w))
        } else if css::find_ignore_ascii_case(v, "dotted").is_some() {
            Some((w, w))
        } else {
            None
        }
    });
    // Each side's border width (`[top, right, bottom, left]`).
    let bw = widths.unwrap_or([border.map_or(0.0, |(w, _)| w); 4]);
    let radius_resolved = style
        .border_radius
        .as_deref()
        .map(|r| css::resolve_vars_cow(r, cx.vars));
    let has_pct_radius = radius_resolved.as_deref().is_some_and(|r| r.contains('%'));
    // TIDAL's CSS sizes every box `border-box`: a width or height includes
    // the padding and border (AltPlay's `width: 100%` filter field with
    // padding stays inside its page; OneClickLyrics' `32px` button with
    // `padding: 1px 6px` is 32 points wide, not 44).
    // A button is sized `border-box` by the browser itself, its default
    // padding (Chromium's `1px 6px`, drawn below) included: scroll-to-
    // playing's 40-point round button is 40 points.
    let is_button = node.tag == "button" || attr(node, "role") == Some("button");
    let pads = padding.or(is_button.then_some([1.0, 6.0, 1.0, 6.0]));
    let inset = pads.map_or(0.0, |p| p[1] + p[3]) + bw[1] + bw[3];
    let block_inset = pads.map_or(0.0, |p| p[0] + p[2]) + bw[0] + bw[2];
    let outer_w = cx.len(&style.width, font, ui.available_width());
    // A height the flex container gives (stretched or grown) is the margin
    // box's; the element's own `height` wins over it.
    let outer_h = cx
        .len(&style.height, font, basis)
        .or_else(|| given.map(|g| (g - margin.map_or(0.0, |m| m[0] + m[2])).max(0.0)));
    // A growing flex item without a width fills the share its row gave it:
    // its border box, inside its margins (DownloadManager's About body keeps
    // its 24-point padding at the right).
    let margin_x = margin.map_or(0.0, |m| m[1] + m[3]);
    let width = outer_w
        .map(|w| (w - inset).max(0.0))
        .or_else(|| {
            (flex_grow(style) > 0.0).then(|| (ui.available_width() - inset - margin_x).max(0.0))
        })
        .map(|w| w * stretch.x);
    let height = outer_h.map(|h| (h - block_inset).max(0.0) * stretch.y);
    // `transition: width .3s` (a bar growing): the size on its way. Only a
    // length of its own moves: a share of the window or the parent is the
    // same value in CSS when the window resizes, so nothing transitions.
    let fixed = |v: &Option<String>| {
        v.as_deref().is_some_and(|v| {
            ![
                "%",
                "vw",
                "vh",
                "vmin",
                "vmax",
                "auto",
                "fit-content",
                "content",
            ]
            .iter()
            .any(|u| v.contains(u))
        })
    };
    let width = if fixed(&style.width) {
        moved_length(ui.ctx(), node, style, "width", width)
    } else {
        width
    };
    let height = if fixed(&style.height) {
        moved_length(ui.ctx(), node, style, "height", height)
    } else {
        height
    };
    // Its own height (or the share its flex container gave it) is definite:
    // what its children's `%` heights are a share of.
    let definite = height;
    let init_radii = match (radius_resolved.as_deref(), width, height) {
        (Some(r), Some(w), Some(h)) => {
            parse_corners_f32(r, w + inset, h + block_inset, font, cx.viewport)
        }
        (Some(r), _, _) => parse_corners_f32(r, 0.0, 0.0, font, cx.viewport),
        (None, _, _) => [0.0; 4],
    };
    let deferred_pct_radius = has_pct_radius
        && (width.is_none() || height.is_none())
        && (fill.is_some() || border.is_some());
    // Drawn by hand: a box turned by its transform (a spinner's ring),
    // sides of different colours or widths, a dashed or dotted border, or a
    // `%` border-radius on a content-sized box whose size is known only after
    // layout; otherwise egui's frame draws it.
    let by_hand = (rot != 0.0 && (border.is_some() || style.background_color.is_some()))
        || sides.is_some()
        || widths.is_some()
        || dash.is_some()
        || deferred_pct_radius;
    let is_link = node.tag == "a";
    let is_summary = node.tag == "summary";
    let is_label = names_control(node);
    let is_details = node.tag == "details";
    let details_open = is_details && attr(node, "open").is_some();
    let summary_disclosure = if is_summary {
        DETAILS_SUMMARY.with(|s| {
            s.get()
                .and_then(|(id, open)| (id == node.id).then_some(open))
        })
    } else {
        None
    };
    let listens = |kind: &str| node.listens.iter().any(|l| l == kind);
    let inert = effective_inert(style, inherit.inert);
    inherit.inert = inert;
    let disabled_control = is_disabled_control(node);
    let clickable = !inert
        && !disabled_control
        && (is_button
            || is_link
            || is_summary
            || is_label
            || listens("click")
            || listens("dblclick")
            || listens("contextmenu"));
    let clicks = [
        clickable && (is_button || is_link || is_summary || is_label || listens("click")),
        clickable && listens("dblclick"),
        clickable && listens("contextmenu"),
    ];
    let min_width = cx.len(&style.min_width, font, ui.available_width());
    let max_width = cx.len(&style.max_width, font, ui.available_width());
    let max_content_w = width.is_none()
        && max_width.is_none()
        && (is_max_content(&style.width, cx.vars) || is_max_content(&style.min_width, cx.vars));
    if max_content_w {
        inherit.ellipsis = false;
    }
    let min_height = cx
        .len(&style.min_height, font, 0.0)
        .map(|h| (h - block_inset).max(0.0));
    let display = style.display.as_deref().unwrap_or("");
    // A flex row that moves its items along (`justify-content: flex-end`:
    // multipleplaylists' buttons, `space-between`) needs its width: a
    // block's, all the room.
    let spreads = display.trim() == "flex"
        && !style
            .flex_direction
            .as_deref()
            .is_some_and(|d| d.trim().starts_with("column"))
        && matches!(
            style.justify_content.as_deref().map(str::trim),
            Some("center" | "flex-end" | "end" | "space-between" | "space-around" | "space-evenly")
        )
        || (plugin_dom::drawing_page()
            && style.justify_content.as_deref().map(str::trim) == Some("space-between"));
    // A block that places its words by `text-align` (DownloadManager's
    // empty-queue note, centred) needs its width, as every block in a
    // column has in CSS: shrunk to its words it had no room to centre in.
    let aligns = matches!(
        style.text_align.as_deref().map(str::trim),
        Some("center" | "right" | "end")
    );
    // A row of the context menu is as wide as the menu: it is lit and
    // clicked beside its words too.
    let lights = MENU_HOVER.with(std::cell::Cell::get).is_some() && menu_row(node);
    // In a plugin window's page every block fills its container, as in
    // CSS; in the app a plugin's block shrinks to what it holds unless it
    // shows a box, so it sits beside the app's own widgets.
    let width = width.or_else(|| {
        (!max_content_w
            && in_column
            && (fill.is_some()
                || border.is_some()
                || spreads
                || aligns
                || lights
                || plugin_dom::drawing_page())
            && (block(&node.tag) || flex_item)
            && !display.contains("inline"))
        .then(|| {
            let sides = |s: Option<[f32; 4]>| s.map_or(0.0, |s| s[1] + s[3]);
            (ui.available_width() - sides(pads) - sides(margin) - bw[1] - bw[3]).max(0.0)
        })
    });
    // As in CSS, a width gives way to `max-width`, then `min-width`
    // (multipleplaylists' dialog: `width: 90%; max-width: 500px`).
    // Those bound the border box too, when the width is one.
    let width = width.map(|w| {
        let w = max_width.map_or(w, |m| w.min((m - inset).max(0.0)));
        min_width.map_or(w, |m| w.max((m - inset).max(0.0)))
    });

    let margin_of = |s: [f32; 4]| Margin {
        left: s[3].round().clamp(-128.0, 127.0) as i8,
        right: s[1].round().clamp(-128.0, 127.0) as i8,
        top: s[0].round().clamp(-128.0, 127.0) as i8,
        bottom: s[2].round().clamp(-128.0, 127.0) as i8,
    };
    let mut frame = Frame::new();
    // A gradient is painted whole under the content; the frame keeps only
    // a colour set beside it.
    let fill = if gradient.is_some() {
        cx.color(&style.background_color)
    } else {
        fill
    };
    let has_url = bg_resolved
        .as_deref()
        .is_some_and(|b| css::find_ignore_ascii_case(b, "url(").is_some());
    let box_blur = style
        .filter
        .as_deref()
        .map(|f| css::resolve_vars_cow(f, cx.vars))
        .and_then(|f| blur_radius(&f).and_then(|r| css::length(r, font, 0.0, cx.viewport)))
        .filter(|b| *b > 1.0);
    let blurred_bg = box_blur.is_some() && !has_url && !has_radial_mask;
    if by_hand || has_radial_mask || blurred_bg {
        // Painted below; the frame keeps the border's room.
    } else if let Some(fill) = fill {
        frame = frame.fill(fill);
    }
    // `overflow-y` / `overflow-x` / `overflow: auto|scroll`: a box of a
    // definite extent (or `max-width` / `max-height`) scrolls what it holds
    // instead of growing past it.
    let scrolls_y = style
        .overflow_y
        .as_deref()
        .or_else(|| {
            style
                .overflow
                .as_deref()
                .and_then(|o| css::words(o).last().copied())
        })
        .is_some_and(|o| matches!(o.trim(), "auto" | "scroll" | "overlay"));
    let scrolls_x = style
        .overflow_x
        .as_deref()
        .or_else(|| {
            style
                .overflow
                .as_deref()
                .and_then(|o| css::words(o).first().copied())
        })
        .is_some_and(|o| matches!(o.trim(), "auto" | "scroll" | "overlay"));
    let scroll_height = height.map(|h| match outer_h {
        Some(oh) if oh < block_inset => (oh - bw[0] - bw[2]).max(0.0) * stretch.y,
        _ => h + pads.map_or(0.0, |p| p[0].max(0.0) + p[2].max(0.0)),
    });
    let scroll = scrolls_y
        .then(|| {
            scroll_height.map(|h| (h, true)).or_else(|| {
                cx.len(&style.max_height, font, basis)
                    .map(|m| ((m - bw[0] - bw[2]).max(0.0), false))
            })
        })
        .flatten();
    let scroll_x = scrolls_x.then(|| {
        width
            .map(|w| (w, true))
            .or_else(|| {
                cx.len(&style.max_width, font, ui.available_width())
                    .map(|m| ((m - bw[1] - bw[3]).max(0.0), false))
            })
            .unwrap_or_else(|| (ui.available_width().max(1.0), false))
    });
    let scrolls_any = scroll.is_some() || scroll_x.is_some();
    // In CSS Overflow, all four padding sides of a scroll container live
    // inside the scrollport so the scrollbar hugs the padding-box right edge.
    let scroll_pad = if scroll.is_some() {
        pads.map_or([0.0; 4], |p| p.map(|v| v.max(0.0)))
    } else {
        [0.0; 4]
    };
    let scroll_pad_x = scroll_pad[1] + scroll_pad[3];
    let scroll_pad_y = scroll_pad[0] + scroll_pad[2];
    let scroll_min_height = if scroll.is_some() {
        cx.len(&style.min_height, font, 0.0)
            .map(|h| (h - bw[0] - bw[2]).max(0.0))
    } else {
        min_height
    };
    // A bare `<button>` as TIDAL draws one: its stylesheet takes away the
    // background and border, Chromium's `padding: 1px 6px` stays.
    if let Some(w) = widths {
        // The frame's stroke is one width all round: the sides' own widths
        // are room inside it instead, and drawn by hand.
        let inner = if scroll.is_some() {
            w
        } else {
            let p = pads.unwrap_or([0.0; 4]);
            [p[0] + w[0], p[1] + w[1], p[2] + w[2], p[3] + w[3]]
        };
        frame = frame.inner_margin(margin_of(inner));
    } else if scroll.is_some() {
        frame = frame.inner_margin(Margin::ZERO);
    } else if let Some(p) = padding {
        frame = frame.inner_margin(margin_of(p));
    } else if is_button {
        frame = frame.inner_margin(Margin::symmetric(6, 1));
    }
    if let Some(m) = margin {
        frame = frame.outer_margin(margin_of(m));
    }
    if let Some((w, c)) = border
        && widths.is_none()
    {
        frame = frame.stroke(Stroke::new(
            w,
            if by_hand { Color32::TRANSPARENT } else { c },
        ));
    }
    // The `box-shadow` (lyrics-everywhere's bubble, the audio-visualizer's
    // panels, colorama's colour dialog), painted once the box is placed:
    // round it only, as a browser draws one (egui's frame shadow also lies
    // under the box's inside, which a see-through box showed darkened), and
    // its `inset` layers in it, over its fill.
    let shadows = box_effects::Shadows::of(style, font, inherit.color, cx);
    frame = frame.corner_radius(corners_u8(init_radii));

    let row = if display.contains("flex") {
        !style
            .flex_direction
            .as_deref()
            .is_some_and(|d| d.starts_with("column"))
    } else if display.contains("grid") {
        false
    } else if is_summary && display.is_empty() {
        true
    } else {
        !block(&node.tag)
    };
    // A flex or grid container's `gap` is 0 unless set (star-ratings'
    // five stars touch, up-next's title and artist lines sit one on the
    // other); other boxes keep a little room between what they hold, as
    // the spaces between inline elements give.
    // In a plugin window's page the white space between elements is there
    // as text, and blocks touch, as in CSS.
    let gap = cx.len(&style.gap, font, 0.0).unwrap_or(
        if display.contains("flex") || display.contains("grid") || plugin_dom::drawing_page() {
            0.0
        } else if is_summary && display.is_empty() {
            6.0
        } else if row {
            4.0
        } else {
            2.0
        },
    );
    let center = style
        .align_items
        .as_deref()
        .is_none_or(|a| a.contains("center"));
    // A column centres its children only when asked (flex stretches).
    let cross_center = style
        .align_items
        .as_deref()
        .is_some_and(|a| a.contains("center"));
    let reversed = display.contains("flex")
        && style
            .flex_direction
            .as_deref()
            .is_some_and(|d| matches!(d.trim(), "row-reverse" | "column-reverse"));
    let justify_raw = style.justify_content.as_deref().unwrap_or("").trim();
    let justify = if reversed {
        match justify_raw {
            "" | "flex-start" | "start" | "normal" => "flex-end",
            "flex-end" | "end" => "flex-start",
            other => other,
        }
    } else {
        justify_raw
    };
    // A flex row of a definite height stretches its items to it unless it
    // aligns them otherwise (`stretch` is the default): DownloadManager's
    // window nav runs the window's height, its caption buttons the title
    // bar's. A row sized by what it holds keeps centring them.
    let stretch_items = row
        && display.contains("flex")
        && !wraps(style)
        && height.is_some()
        && style
            .align_items
            .as_deref()
            .is_none_or(|a| matches!(a.trim(), "stretch" | "normal"));
    // A block of a known width places its own words by `text-align`.
    let text_place = (!row && aligns && width.is_some()).then(|| {
        if style.text_align.as_deref().map(str::trim) == Some("center") {
            Align::Center
        } else {
            Align::Max
        }
    });
    // The outer height a stretched item takes: the row's.
    let stretched = |child: &VNode| {
        (stretch_items && child.tag != "#text" && child.style.height.is_none())
            .then_some(height)
            .flatten()
    };
    let content_id = egui::Id::new(("luna-content", node.id));
    let ellipsis = !max_content_w
        && (style
            .text_overflow
            .as_deref()
            .is_some_and(|t| t.contains("ellipsis"))
            || style
                .white_space
                .as_deref()
                .is_some_and(|w| w.contains("nowrap"))
                && style
                    .overflow
                    .as_deref()
                    .is_some_and(|o| o.contains("hidden")));
    // A block's words, in it or in its spans, end in "…" where they reach
    // its edge (DownloadManager's tile labels); a flex or grid box has no
    // line of its own to cut.
    if ellipsis && !display.contains("flex") && !display.contains("grid") {
        inherit.ellipsis = true;
    }
    let (mut flow, placed): (Vec<&VNode>, Vec<&VNode>) = node
        .children
        .iter()
        .partition(|c| positioned_kind(&c.style).is_none());
    let details_summary_id = is_details
        .then(|| flow.iter().find(|c| c.tag == "summary").map(|c| c.id))
        .flatten();
    // Positioned children with a negative `z-index` go under the flow
    // (betterFullscreen's background layer under its art and title), in
    // the box this element took last frame. An element that forms a
    // stacking context paints its own background first and them over it
    // (radiant-lyrics' backdrop canvas over its container's black); one
    // that does not leaves them under its background too.
    let (mut under, placed): (Vec<&VNode>, Vec<&VNode>) =
        placed.into_iter().partition(|c| z_index(&c.style) < 0);
    // A child in the flow that is positioned (`relative`, `sticky`) with
    // a `z-index` stacks by it (CSS 2.1 Appendix E): the absolutely placed
    // children with a lower one paint under it, over this element's
    // background (betterFullscreen's backdrop at TIDAL's `--z-index-low`,
    // 10, under its words at `--z-index-high`, 1000; it was painted over
    // them, as every placed child went after the flow).
    let flow_z = flow
        .iter()
        .filter(|c| {
            c.style
                .position
                .as_deref()
                .is_some_and(|p| matches!(p.trim(), "relative" | "sticky"))
        })
        .filter_map(|c| c.style.z_index.as_deref()?.trim().parse::<i64>().ok())
        .max();
    let (mut between, mut placed): (Vec<&VNode>, Vec<&VNode>) = placed
        .into_iter()
        .partition(|c| flow_z.is_some_and(|z| z_index(&c.style) < z));
    // A closed `<details>` renders only its first `<summary>` child.
    if is_details && !details_open {
        under.clear();
        between.clear();
        placed.clear();
        if let Some(sid) = details_summary_id {
            flow.retain(|c| c.id == sid);
        } else {
            flow.clear();
        }
    }
    // Placed children stack by `z-index`, in tree order within one.
    between.sort_by_key(|c| z_index(&c.style));
    placed.sort_by_key(|c| z_index(&c.style));
    let flows = inline_flow(&node.tag, display, &flow);
    // White space between children is a gap only in a line of inline
    // boxes; a column, row or grid has no place for it.
    if !flows {
        flow.retain(|c| {
            c.tag != "#text" || c.text.as_deref().is_some_and(|t| !t.trim().is_empty())
        });
    }
    if (display.contains("flex") || display.contains("grid"))
        && flow.iter().any(|c| c.style.order.is_some())
    {
        flow.sort_by_key(|c| {
            c.style
                .order
                .as_deref()
                .map(|o| css::resolve_vars_cow(o, cx.vars))
                .and_then(|o| {
                    o.trim()
                        .trim_end_matches("!important")
                        .trim()
                        .parse::<i32>()
                        .ok()
                })
                .unwrap_or(0)
        });
    }
    if reversed {
        flow.reverse();
    }
    // A flex column held to a `max-height`, with no height of its own, is
    // as tall as what it holds up to that: once what it holds would run
    // past it, it is that tall, and its growing items share what its other
    // items leave (lyrics-everywhere's container: the growing middle holds
    // the player and the lyrics, which scroll). What it holds is measured
    // as if nothing held it (see `note_natural`), so a held column stays
    // held until its content fits.
    let natural_id = egui::Id::new(("luna-natural-content", node.id));
    let max_inner = cx
        .len(&style.max_height, font, basis)
        .map(|m| (m - block_inset).max(0.0));
    let own_inner = cx
        .len(&style.height, font, basis)
        .map(|h| (h - block_inset).max(0.0));
    let held_column = display.contains("flex") && !row && scroll.is_none() && max_inner.is_some();
    let height = height.or_else(|| {
        let m = max_inner?;
        held_column
            .then(|| ui.data(|d| d.get_temp::<f32>(natural_id)))
            .flatten()
            .filter(|n| *n > m + 0.5)
            .map(|_| m)
    });
    let mut content_natural: Option<f32> = None;
    // A scroll the plugin asked of this element and not made yet: a new
    // `scrollTop` for its scroll box, or a place for it in the scroll
    // boxes round it (`scrollIntoView`).
    let asked = plugin_dom::node_scroll(node.id).filter(|a| {
        ui.data(|d| d.get_temp::<u64>(egui::Id::new(("luna-scroll-seq", node.id))))
            .is_none_or(|seq| seq < a.seq)
    });
    if let Some(a) = &asked {
        ui.data_mut(|d| d.insert_temp(egui::Id::new(("luna-scroll-seq", node.id)), a.seq));
    }
    // An `<ol>`'s items are numbered from 1 within it.
    let list = matches!(node.tag.as_str(), "ul" | "ol" | "menu");
    if list {
        LIST_ITEMS.with(|l| l.borrow_mut().push(0));
    }
    let box_id = egui::Id::new(("luna-box", node.id));
    let mut drawn = false;
    // Positioned children sit in the padding box, inside the border, and
    // take the element's opacity (lyrics-everywhere's bubble tail).
    let padding_box = |r: Rect| {
        Rect::from_min_max(
            r.min + vec2(bw[3], bw[0]),
            egui::pos2(
                (r.max.x - bw[1]).max(r.min.x + bw[3]),
                (r.max.y - bw[2]).max(r.min.y + bw[0]),
            ),
        )
    };
    let clip_path_resolved = style
        .clip_path
        .as_deref()
        .map(|v| css::resolve_vars(v, cx.vars));
    let clips_self = clips_overflow(style) || clip_path_resolved.is_some();
    let clip_for_box = |box_r: Rect| -> (Rect, CornerRadius) {
        let own_overflow_clip = clips_overflow(style);
        let mut pb = if own_overflow_clip {
            padding_box(box_r)
        } else {
            box_r
        };
        let eff_r = radius_resolved.as_deref().map_or(init_radii, |s| {
            parse_corners_f32(s, box_r.width(), box_r.height(), font, cx.viewport)
        });
        let inset_r = |r: f32, side: f32| (r - side).max(0.0).round().clamp(0.0, 255.0) as u8;
        let mut cc = if own_overflow_clip {
            CornerRadius {
                nw: inset_r(eff_r[0], bw[0].max(bw[3])),
                ne: inset_r(eff_r[1], bw[0].max(bw[1])),
                se: inset_r(eff_r[2], bw[2].max(bw[1])),
                sw: inset_r(eff_r[3], bw[2].max(bw[3])),
            }
        } else {
            CornerRadius::ZERO
        };
        if let Some(cp) = clip_path_resolved.as_deref()
            && let Some((inset_rect, inset_corners)) =
                css::parse_clip_path_inset(cp, box_r, font, cx.viewport)
        {
            pb = pb.intersect(inset_rect);
            if let Some(ic) = inset_corners {
                cc = ic;
            }
        }
        if let Some((outer_r, outer_c)) = OVERFLOW_CLIP.with(|c| c.get()) {
            let inter = pb.intersect(outer_r);
            let merged_c = if inter == pb { cc } else { outer_c };
            (inter, merged_c)
        } else {
            (pb, cc)
        }
    };
    // A layer of its own, not a scope: a scope takes room at the cursor
    // (an empty one too), which made a box with placed children a gap
    // taller in a column or grid with a gap.
    let place = |ui: &mut egui::Ui, child: &VNode, r: Rect, inherit: Inherit| {
        let mut layer = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
        if let Some(o) = opacity {
            layer.multiply_opacity(o);
        }
        let prev_clip = if clips_self {
            let clip = clip_for_box(r);
            layer.set_clip_rect(layer.clip_rect().intersect(clip.0));
            Some(OVERFLOW_CLIP.with(|c| c.replace(Some(clip))))
        } else {
            None
        };
        positioned(&mut layer, child, padding_box(r), inherit, cx);
        if let Some(prev) = prev_clip {
            OVERFLOW_CLIP.with(|c| c.set(prev));
        }
    };
    let backs_before = SIBLING_BACKS.with(|b| b.borrow().len());
    let under_box: Option<Rect> = (!under.is_empty() || !between.is_empty())
        .then(|| ui.data(|d| d.get_temp(box_id)))
        .flatten();
    // Under the element's own background (inside its opacity already) or,
    // with no stacking context of its own, under it at its opacity.
    let paint_under = |ui: &mut egui::Ui, inside: bool| {
        let mut drawn = false;
        if let Some(r) = under_box {
            let saved_ui_clip = ui.clip_rect();
            let prev_ov = if inside && clips_self {
                let clip = clip_for_box(r);
                ui.set_clip_rect(saved_ui_clip.intersect(clip.0));
                Some(OVERFLOW_CLIP.with(|c| c.replace(Some(clip))))
            } else {
                None
            };
            let record = inside || fill.is_none_or(|f| f.a() < 255);
            let prev_rec = RECORDING_BACKS.with(|rec| rec.replace(record));
            let under_inherit = Inherit { inert, ..parent };
            for child in under.iter().filter(|c| !c.style.hidden()) {
                if inside {
                    positioned(ui, child, padding_box(r), under_inherit, cx);
                } else {
                    place(ui, child, r, under_inherit);
                }
                drawn = true;
            }
            RECORDING_BACKS.with(|rec| rec.set(prev_rec));
            if let Some(prev) = prev_ov {
                OVERFLOW_CLIP.with(|c| c.set(prev));
                ui.set_clip_rect(saved_ui_clip);
            }
        }
        drawn
    };
    let own_context = placed_context || stacking_context(style);
    let outer_basis = CONTAINER_HEIGHT.with(|c| c.replace(definite));
    let prev_details_summary = is_details.then(|| {
        DETAILS_SUMMARY.with(|s| s.replace(details_summary_id.map(|id| (id, details_open))))
    });
    let filter = box_effects::Filter::begin(ui, style, font, cx);
    if !own_context {
        drawn |= paint_under(ui, false);
    }
    // Whether this box sits inside another plugin box (not a slot's own
    // element): its children are nested.
    let nested = NESTED.with(|n| n.replace(true));
    let has_scene_behind = if plugin_dom::drawing_page() {
        ui.ctx().graphics(|g| {
            g.get(ui.layer_id()).is_some_and(|list| {
                list.all_entries()
                    .any(|c| !matches!(c.shape, egui::Shape::Noop))
            })
        })
    } else {
        true
    };
    let backdrop = if has_scene_behind {
        style
            .backdrop_filter
            .as_deref()
            .map(|f| css::resolve_vars_cow(f, cx.vars))
            .and_then(|f| super::backdrop::Backdrop::parse_cached(&f))
    } else {
        None
    };
    let mut leaf_response: Option<egui::Response> = None;
    let parent_avail_w = ui.available_width();
    let clipped_parent = CLIPPED_FLOW.with(|c| c.get());
    let mut render_box = |ui: &mut egui::Ui| {
        if let Some(o) = opacity {
            ui.multiply_opacity(o);
        }
        let shadow_slot = shadows
            .any(false)
            .then(|| ui.painter().add(egui::Shape::Noop));
        let mut inset_slot = None;
        let backdrop_slot = backdrop
            .as_ref()
            .map(|_| ui.painter().add(egui::Shape::Noop));
        let hand = by_hand.then(|| ui.painter().add(egui::Shape::Noop));
        let bg =
            (has_url || gradient.is_some() || ((has_radial_mask || blurred_bg) && fill.is_some()))
                .then(|| ui.painter().add(egui::Shape::Noop));
        // A border goes over the background picture (custom-fonts' dashed
        // pink border round its gradient).
        let hand_edge = (by_hand && bg.is_some()).then(|| ui.painter().add(egui::Shape::Noop));
        let box_clip_from = clip_path_resolved.is_some().then(|| {
            let layer = ui.layer_id();
            (
                layer,
                ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0),
            )
        });
        let mut flow_clip_range: Option<(egui::LayerId, usize, usize)> = None;
        let shown = frame
            .show(ui, |ui| {
                inset_slot = shadows
                    .any(true)
                    .then(|| ui.painter().add(egui::Shape::Noop));
                let prev_clipped = CLIPPED_FLOW.with(|c| {
                    c.replace(
                        clips_self && !scrolls_any && (width.is_some() || max_width.is_some()),
                    )
                });
                let flow_from = (clips_self && (!scrolls_any || clip_path_resolved.is_some()))
                    .then(|| {
                        let layer = ui.layer_id();
                        (
                            layer,
                            ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0),
                        )
                    });
                if own_context {
                    drawn |= paint_under(ui, true);
                }
                if let Some(r) = under_box {
                    let saved_ui_clip = ui.clip_rect();
                    let prev_ov = if clips_self {
                        let clip = clip_for_box(r);
                        ui.set_clip_rect(saved_ui_clip.intersect(clip.0));
                        Some(OVERFLOW_CLIP.with(|c| c.replace(Some(clip))))
                    } else {
                        None
                    };
                    let prev_rec = RECORDING_BACKS.with(|rec| rec.replace(true));
                    let between_inherit = Inherit { inert, ..parent };
                    for child in between.iter().filter(|c| !c.style.hidden()) {
                        positioned(ui, child, padding_box(r), between_inherit, cx);
                        drawn = true;
                    }
                    RECORDING_BACKS.with(|rec| rec.set(prev_rec));
                    if let Some(prev) = prev_ov {
                        OVERFLOW_CLIP.with(|c| c.set(prev));
                        ui.set_clip_rect(saved_ui_clip);
                    }
                }
                // A width already gave way to `min-width` and `max-width`
                // above; they bound only a box without one. (A larger
                // `max-width` set after the width undid it: DownloadManager's
                // 400-point start menu and 520-point window, both with
                // `max-width: calc(100vw - ...)`, ran to the window's edge.)
                if let Some(w) = width {
                    let fw = w + scroll_pad_x;
                    ui.set_min_width(fw);
                    ui.set_max_width(fw.max(1.0));
                } else {
                    if let Some(w) = min_width {
                        ui.set_min_width((w - inset + scroll_pad_x).max(0.0));
                    }
                    if let Some(w) = max_width {
                        ui.set_max_width((w - inset + scroll_pad_x).max(1.0));
                    }
                }
                let frame_h = if scroll.is_some() {
                    scroll_height
                } else {
                    height
                };
                if let Some(h) = frame_h.or(scroll_min_height) {
                    ui.set_min_height(h);
                }
                // A definite height is the box's own: what it holds is laid
                // out in it, so a child's `height: 100%` is that height
                // (a 6-pixel progress bar's fill), not the window's.
                if let Some(h) = frame_h {
                    ui.set_max_height(h.max(1.0));
                }
                let end = style
                    .align_items
                    .as_deref()
                    .is_some_and(|a| matches!(a.trim(), "flex-end" | "end"));
                // A flex column that ends its items puts them at its right.
                let column_end = !row && end && display.contains("flex");
                let layout = if row {
                    Layout::left_to_right(if stretch_items {
                        Align::Min
                    } else if center {
                        Align::Center
                    } else if end {
                        Align::Max
                    } else {
                        Align::Min
                    })
                } else {
                    Layout::top_down(if cross_center {
                        Align::Center
                    } else if column_end {
                        Align::Max
                    } else {
                        Align::Min
                    })
                };
                // A row takes the height its content needs, as egui's own
                // horizontal runs do: a centred row given all the room left
                // would fill it (an image in qr-share's dialog pushed its
                // buttons off the window).
                let shrink_id = egui::Id::new(("luna-row-width", node.id));
                // Only boxes sized by what they hold: an image or a form
                // control sizes itself from the room it is given.
                // In a page a column that centres or ends its items and has
                // no width of its own is as wide as its widest item, as a
                // flex item is sized by what it holds (miniplayer's cover
                // column sat in the middle of the row): it is placed in the
                // room it took last frame.
                // An item of a flex column that centres or ends its items
                // is as wide as what it holds too, unless that was wider
                // than the column last frame: it then fills it and its words
                // wrap (CSS's fit-content).
                let last_used: Option<f32> = ui.data(|d| d.get_temp(shrink_id));
                let avail_w = ui.available_width();
                let fits = fit_item && last_used.is_none_or(|w| w <= avail_w + 0.5);
                // An inline-level text box (`span`, `inline-block`) that
                // overflowed its container's width must wrap to `avail_w`
                // instead of forcing `Extend` past the container's right edge
                // (Radiant Lyrics' long line-synced lyric spans).
                let wraps_overflow = !max_content_w
                    && row
                    && !display.contains("flex")
                    && !display.contains("grid")
                    && width.is_none()
                    && !ellipsis
                    && !style
                        .white_space
                        .as_deref()
                        .is_some_and(|w| w.contains("nowrap") || w.trim() == "pre")
                    && (ui.style().wrap_mode == Some(egui::TextWrapMode::Wrap)
                        || last_used.is_some_and(|w| w > avail_w + 0.5));
                let shrink = (max_content_w
                    || (shrink
                        && (row || (plugin_dom::drawing_page() && (cross_center || end)))
                        && !wraps_overflow)
                    || fits)
                    && width.is_none()
                    && !matches!(
                        node.tag.as_str(),
                        "img" | "svg" | "canvas" | "input" | "textarea" | "select"
                    );
                let layout = if wraps_overflow {
                    Layout::top_down(Align::Min)
                } else {
                    layout
                };
                let wrapped: Option<f32> = shrink.then_some(last_used).flatten();
                // A row with no height of its own is as tall as what it held
                // last frame, so it centres that: egui's 18-point row hung a
                // taller child from its top (the audio-visualizer's panel
                // sat 11 points low in its group).
                let row_height_id = egui::Id::new(("luna-row-height", node.id));
                let free_height = row && !wraps_overflow && height.or(min_height).is_none();
                let held: Option<f32> = free_height
                    .then(|| ui.data(|d| d.get_temp(row_height_id)))
                    .flatten();
                let room = if row && !wraps_overflow {
                    vec2(
                        wrapped
                            .map(|w| w + scroll_pad_x)
                            .unwrap_or(ui.available_width())
                            .min(ui.available_width()),
                        // A line box is at least `line-height` tall when set,
                        // without capping a multi-line child inside a flex row.
                        height
                            .or(min_height)
                            .unwrap_or_else(|| {
                                // A row inside another box is as tall as
                                // what it holds, as in CSS (DownloadManager's
                                // nav items are 34 points, not egui's
                                // 28-point row and their padding); a slot's
                                // own element keeps egui's row.
                                let replaced = matches!(
                                    node.tag.as_str(),
                                    "img"
                                        | "svg"
                                        | "canvas"
                                        | "video"
                                        | "input"
                                        | "textarea"
                                        | "select"
                                );
                                let line_h =
                                    inherit.line_height.map_or(0.0, |l| l.points(inherit.size));
                                let least = if nested && !replaced {
                                    line_h
                                } else {
                                    ui.spacing().interact_size.y.max(line_h)
                                };
                                held.unwrap_or(least).max(least)
                            })
                            .min(ui.available_height()),
                    )
                } else if shrink {
                    vec2(
                        wrapped
                            .map(|w| w + scroll_pad_x)
                            .unwrap_or(ui.available_width())
                            .min(ui.available_width()),
                        ui.available_height(),
                    )
                } else {
                    ui.available_size()
                };
                let offset = asked.as_ref().and_then(|a| a.top);
                scroll_box(ui, node.id, [scroll_x, scroll], style, offset, cx, |ui| {
                    if scroll_pad_y > 0.0 {
                        ui.spacing_mut().item_spacing.y = 0.0;
                    }
                    if scroll_pad[0] > 0.0 {
                        ui.allocate_space(vec2(0.0, scroll_pad[0]));
                    }
                    let scroll_avail_w = if scroll_x.is_some() {
                        room.x.max(ui.available_width().min(100_000.0))
                    } else if scroll.is_some() {
                        ui.available_width().min(room.x)
                    } else {
                        room.x
                    };
                    let inner_room = vec2(
                        (scroll_avail_w - scroll_pad_x).max(0.0),
                        (room.y - scroll_pad_y).max(0.0),
                    );
                    let mut draw_body = |ui: &mut egui::Ui| {
                        ui.allocate_ui_with_layout(inner_room, layout, |ui| {
                            if shrink {
                                // Its width is what it holds, which must not depend
                                // on the room it got last frame.
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            } else if wraps_overflow {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            }
                            if row {
                                ui.spacing_mut().item_spacing.x = gap;
                            } else {
                                ui.spacing_mut().item_spacing.y = gap;
                            }
                            // `justify-content` centre/end: shift by the free room
                            // left last frame.
                            let last: Option<Vec2> = ui.data(|d| d.get_temp(content_id));
                            // In a page `space-between`, `-around` and `-evenly`
                            // share the free room out round the items, as CSS
                            // does (miniplayer's header and time row); `last` is
                            // then what the items took without it.
                            let items = flow.iter().filter(|c| !c.style.hidden()).count();
                            let spaced = !display.contains("grid")
                                && items > 0
                                && matches!(
                                    justify,
                                    "space-between" | "space-around" | "space-evenly"
                                );
                            let mut between = 0.0;
                            if spaced && let Some(used) = last {
                                let free = if row {
                                    width.or(min_width).map_or(0.0, |w| w - used.x)
                                } else {
                                    height.or(min_height).map_or(0.0, |h| h - used.y)
                                }
                                .max(0.0);
                                let n = items as f32;
                                let (lead, more) = match justify {
                                    "space-between" if items > 1 => (0.0, free / (n - 1.0)),
                                    "space-between" => (0.0, 0.0),
                                    "space-around" => (free / (2.0 * n), free / n),
                                    _ => (free / (n + 1.0), free / (n + 1.0)),
                                };
                                if lead > 0.5 {
                                    ui.add_space(lead);
                                }
                                between = more;
                                if row {
                                    ui.spacing_mut().item_spacing.x += between;
                                } else {
                                    ui.spacing_mut().item_spacing.y += between;
                                }
                            }
                            if !display.contains("grid")
                                && let Some(used) = last
                                && !spaced
                                && matches!(
                                    justify,
                                    "center" | "flex-end" | "end" | "space-around" | "space-evenly"
                                )
                            {
                                // Only a box with a definite size has room to share.
                                let free = if row {
                                    width.or(min_width).map_or(0.0, |w| w - used.x)
                                } else {
                                    height.or(min_height).map_or(0.0, |h| h - used.y)
                                };
                                let part = if justify == "flex-end" || justify == "end" {
                                    1.0
                                } else {
                                    0.5
                                };
                                if free > 0.5 {
                                    ui.add_space(free * part);
                                }
                            }
                            let begin = ui.cursor().min;
                            // Where a flex row puts its items across (by the
                            // height of its content: its own, or what it held
                            // last frame).
                            let across = across_part(row, display, style, stretch_items);
                            // An item's own `align-self` over the row's
                            // `align-items`: where it stands across, and the
                            // height a stretched one is given.
                            let flex_line = row && display.contains("flex") && !wraps(style);
                            let item_part = |child: &VNode| match self_part(child) {
                                Some(p) if flex_line && child.tag != "#text" => p,
                                _ => across,
                            };
                            let item_stretched = |child: &VNode| match self_part(child) {
                                Some(Some(_)) if flex_line => None,
                                Some(None)
                                    if flex_line
                                        && child.tag != "#text"
                                        && child.style.height.is_none() =>
                                {
                                    height
                                }
                                _ => stretched(child),
                            };
                            let row_h = ui.available_height();
                            // What the children would take if nothing held
                            // them: in a column, the sum of the room each
                            // would take over what it took; in a row, the
                            // tallest.
                            let mut natural_more = 0.0f32;
                            let mut natural_row: Option<f32> = None;
                            let mut shared_tallest: Option<f32> = None;
                            let (leaf_drawn, resp) =
                                leaf(ui, node, inherit, width, height, rot, cx);
                            drawn |= leaf_drawn;
                            if resp.is_some() {
                                leaf_response = resp;
                            }
                            if let Some(open) = summary_disclosure
                                && inherit.marker != Marker::None
                            {
                                let glyph = if open { "▾" } else { "▸" };
                                add_text(
                                    ui,
                                    rich(ui.ctx(), glyph, inherit, style),
                                    Some(egui::TextWrapMode::Extend),
                                    inherit,
                                );
                                drawn = true;
                            }
                            if is_details && !details_open && details_summary_id.is_none() {
                                add_text(
                                    ui,
                                    rich(ui.ctx(), "▸ Details", inherit, style),
                                    Some(egui::TextWrapMode::Extend),
                                    inherit,
                                );
                                drawn = true;
                            }
                            if let Some(text) = node.text.as_deref().filter(|t| !t.is_empty())
                                && !matches!(
                                    node.tag.as_str(),
                                    "input" | "textarea" | "select" | "svg" | "img"
                                )
                            {
                                let wrap = if ellipsis {
                                    Some(egui::TextWrapMode::Truncate)
                                } else {
                                    (!breakable(text)).then_some(egui::TextWrapMode::Extend)
                                };
                                let text = rich(ui.ctx(), text, inherit, style);
                                match text_place {
                                    Some(align) if !ellipsis => {
                                        add_aligned(ui, text, inherit, align);
                                    }
                                    _ => {
                                        add_text(ui, text, wrap, inherit);
                                    }
                                }
                                drawn = true;
                            }
                            // A grid's gaps are its own (none unless set):
                            // `gap: <row> <column>`, `column-gap` over it.
                            let grid_gaps = {
                                let gap = style
                                    .gap
                                    .as_deref()
                                    .map(|g| css::resolve_vars(g, cx.vars))
                                    .unwrap_or_default();
                                let words = css::split_top(gap.trim(), ' ');
                                let len = |w: Option<&&str>| {
                                    w.and_then(|w| css::length(w, font, 0.0, cx.viewport))
                                        .unwrap_or(0.0)
                                        .max(0.0)
                                };
                                let row_gap = len(words.first());
                                let column_gap = cx
                                    .len(&style.column_gap, font, 0.0)
                                    .unwrap_or_else(|| len(words.get(1).or(words.first())));
                                [row_gap, column_gap.max(0.0)]
                            };
                            let grid = display.contains("grid").then(|| {
                                style
                                    .grid_template_columns
                                    .as_deref()
                                    .and_then(|t| {
                                        grid_tracks_info(
                                            &css::resolve_vars(t, cx.vars),
                                            ui.available_width(),
                                            grid_gaps[1],
                                            font,
                                            cx.viewport,
                                        )
                                    })
                                    .unwrap_or_else(|| (vec![Track::Share(1.0)], false))
                            });
                            let row_tracks = display
                                .contains("grid")
                                .then(|| {
                                    style.grid_template_rows.as_deref().and_then(|t| {
                                        grid_tracks(
                                            &css::resolve_vars(t, cx.vars),
                                            definite.unwrap_or_else(|| ui.available_height()),
                                            grid_gaps[0],
                                            font,
                                            cx.viewport,
                                        )
                                    })
                                })
                                .flatten();
                            if let Some((tracks, auto_fit)) = &grid {
                                let align_raw = style.align_items.as_deref().map(str::trim);
                                let align = match align_raw {
                                    Some("center") => Align::Center,
                                    Some("end" | "flex-end" | "self-end") => Align::Max,
                                    _ => Align::Min,
                                };
                                let align_stretch =
                                    matches!(align_raw, None | Some("" | "normal" | "stretch"));
                                let grid_justify = match style
                                    .justify_items
                                    .as_deref()
                                    .or(style.justify_content.as_deref())
                                    .map(str::trim)
                                {
                                    Some("center") => Align::Center,
                                    Some("end" | "flex-end" | "self-end") => Align::Max,
                                    _ => Align::Min,
                                };
                                drawn |= draw_grid(
                                    ui,
                                    &flow,
                                    GridSpec {
                                        tracks,
                                        auto_fit: *auto_fit,
                                        row_tracks: row_tracks.as_deref(),
                                        gaps: grid_gaps,
                                        align,
                                        align_stretch,
                                        justify: grid_justify,
                                        definite_height: definite,
                                    },
                                    inherit,
                                    cx,
                                );
                            } else if flows {
                                let align = style.text_align.as_deref().map_or("", str::trim);
                                drawn |= draw_inline_flow(ui, node.id, &flow, align, inherit, cx);
                            } else if !display.contains("flex")
                                && !display.contains("grid")
                                && !matches!(
                                    node.tag.as_str(),
                                    "input"
                                        | "textarea"
                                        | "select"
                                        | "svg"
                                        | "img"
                                        | "canvas"
                                        | "video"
                                )
                                && flow.len() >= 2
                                && flow.iter().all(|c| c.tag == "#text")
                            {
                                // Multiple sibling `#text` nodes inside a block or
                                // inline box (such as React `{artist} · {source}`)
                                // form one inline text run, not stacked lines.
                                let preserve_ws = style
                                    .white_space
                                    .as_deref()
                                    .is_some_and(|w| w.trim().starts_with("pre"));
                                if let Some(joined) = join_text_nodes(&flow, preserve_ws) {
                                    let wrap = if ellipsis {
                                        Some(egui::TextWrapMode::Truncate)
                                    } else if style
                                        .white_space
                                        .as_deref()
                                        .is_some_and(|w| w.contains("nowrap"))
                                    {
                                        Some(egui::TextWrapMode::Extend)
                                    } else {
                                        (!breakable(&joined)).then_some(egui::TextWrapMode::Extend)
                                    };
                                    let text = rich(ui.ctx(), &joined, inherit, style);
                                    match text_place {
                                        Some(align) if !ellipsis => {
                                            add_aligned(ui, text, inherit, align);
                                        }
                                        _ => {
                                            add_text(ui, text, wrap, inherit);
                                        }
                                    }
                                    drawn = true;
                                }
                            } else if !matches!(
                                node.tag.as_str(),
                                "select" | "svg" | "canvas" | "video"
                            ) {
                                // A row of a set width whose items all grow shares
                                // it out by their `flex-grow` (the audiovisualiser's
                                // bars); otherwise items take their own sizes.
                                let grows: Vec<f32> =
                                    flow.iter().map(|c| flex_grow(&c.style)).collect();
                                let total: f32 = grows.iter().sum();
                                let shared = row
                                    && width.is_some()
                                    && !flow.is_empty()
                                    && grows.iter().all(|g| *g > 0.0);
                                if shared {
                                    let gaps = gap * (flow.len() - 1) as f32;
                                    let room = (ui.available_width() - gaps).max(0.0);
                                    let h = ui.available_height();
                                    for (child, g) in flow.iter().zip(&grows) {
                                        let share = room * g / total;
                                        // `align-items` places the item in its cell
                                        // by the height its style gives it, else by
                                        // the height it had last frame.
                                        let cross_id = egui::Id::new(("luna-cross", child.id));
                                        let last: Option<f32> = ui.data(|d| d.get_temp(cross_id));
                                        let own = cx
                                            .len(&child.style.height, font, h)
                                            .map(|v| {
                                                v * child
                                                    .style
                                                    .transform
                                                    .as_deref()
                                                    .map_or(1.0, |t| axis_scale(t).y)
                                            })
                                            .or(last)
                                            .unwrap_or(h)
                                            .clamp(0.0, h);
                                        let part = match self_part(child) {
                                            Some(Some(p)) => p,
                                            Some(None) => 0.0,
                                            None if end => 1.0,
                                            None if center => 0.5,
                                            None => 0.0,
                                        };
                                        let skip = (h - own) * part;
                                        // The cell keeps the row's height (a `%`
                                        // height is of it), moved down by `skip`.
                                        let at = ui.cursor().min;
                                        let mut cell = ui.new_child(
                                            UiBuilder::new()
                                                .max_rect(Rect::from_min_size(
                                                    egui::pos2(at.x, at.y + skip),
                                                    vec2(share, h),
                                                ))
                                                .layout(Layout::top_down(Align::Min)),
                                        );
                                        drawn |= draw_given(
                                            &mut cell,
                                            child,
                                            item_stretched(child),
                                            inherit,
                                            cx,
                                        );
                                        let took = cell.min_rect().height();
                                        if last.is_none_or(|l| (l - took).abs() > 0.5) {
                                            ui.data_mut(|d| d.insert_temp(cross_id, took));
                                            plugin_dom::request_frame(ui.ctx());
                                        }
                                        let n = natural_of(ui, child.id).unwrap_or(took);
                                        natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                        shared_tallest =
                                            Some(shared_tallest.map_or(took, |m| m.max(took)));
                                        let alloc_h = if free_height {
                                            (skip + took).max(min_height.unwrap_or(0.0))
                                        } else {
                                            h
                                        };
                                        ui.allocate_exact_size(
                                            vec2(share, alloc_h),
                                            Sense::hover(),
                                        );
                                    }
                                } else if row && total > 0.0 {
                                    // Some items grow: they share what the
                                    // non-growing items (sized by `flex-basis`
                                    // or last frame's width) leave.
                                    let width_id = |c: &VNode| egui::Id::new(("luna-flex-w", c.id));
                                    let avail_w = ui.available_width();
                                    let bases: Vec<Option<f32>> = flow
                                        .iter()
                                        .map(|c| flex_basis(&c.style, font, avail_w, cx))
                                        .collect();
                                    let others: f32 = flow
                                        .iter()
                                        .zip(&grows)
                                        .zip(&bases)
                                        .map(|((c, g), b)| {
                                            if *g <= 0.0 {
                                                b.or_else(|| {
                                                    ui.data(|d| d.get_temp::<f32>(width_id(c)))
                                                })
                                                .unwrap_or(0.0)
                                            } else {
                                                b.unwrap_or(0.0)
                                            }
                                        })
                                        .sum();
                                    let gaps = gap * flow.len().saturating_sub(1) as f32;
                                    let free = (avail_w - others - gaps).max(0.0);
                                    for ((child, g), b) in flow.iter().zip(&grows).zip(&bases) {
                                        if *g > 0.0
                                            && let Some(part) = item_part(child)
                                        {
                                            let w = b.unwrap_or(0.0) + free * g / total;
                                            let (shown, took) = draw_across(
                                                ui,
                                                child,
                                                row_h,
                                                part,
                                                Some(w),
                                                inherit,
                                                cx,
                                            );
                                            drawn |= shown;
                                            let n = natural_of(ui, child.id).unwrap_or(took);
                                            natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                        } else if *g > 0.0 {
                                            let w = b.unwrap_or(0.0) + free * g / total;
                                            let r = ui.allocate_ui_with_layout(
                                                vec2(w, ui.available_height()),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.set_width(w);
                                                    drawn |= draw_given(
                                                        ui,
                                                        child,
                                                        item_stretched(child),
                                                        inherit,
                                                        cx,
                                                    );
                                                },
                                            );
                                            let n = natural_of(ui, child.id)
                                                .unwrap_or_else(|| r.response.rect.height());
                                            natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                        } else if let Some(bw_item) = *b
                                            && child.style.width.is_none()
                                        {
                                            let r = ui.allocate_ui_with_layout(
                                                vec2(bw_item, ui.available_height()),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_width(bw_item);
                                                    draw_given(
                                                        ui,
                                                        child,
                                                        item_stretched(child),
                                                        inherit,
                                                        cx,
                                                    )
                                                },
                                            );
                                            drawn |= r.inner;
                                            let n = natural_of(ui, child.id)
                                                .unwrap_or_else(|| r.response.rect.height());
                                            natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                        } else {
                                            // In a page an item that does not grow
                                            // is as wide as what it holds.
                                            SHRINK.with(|s| s.set(plugin_dom::drawing_page()));
                                            // A row that centres or ends its items
                                            // puts one shorter than the row in its
                                            // middle or at its foot, by the heights
                                            // of last frame (miniplayer's cover
                                            // beside its taller song details).
                                            let r = ui.scope(|ui| match item_part(child) {
                                                Some(part) => draw_across(
                                                    ui, child, row_h, part, None, inherit, cx,
                                                ),
                                                None => {
                                                    let top = ui.cursor().min.y;
                                                    let shown = draw_given(
                                                        ui,
                                                        child,
                                                        item_stretched(child),
                                                        inherit,
                                                        cx,
                                                    );
                                                    (shown, ui.min_rect().max.y - top)
                                                }
                                            });
                                            SHRINK.with(|s| s.set(false));
                                            let (shown, own_h) = r.inner;
                                            drawn |= shown;
                                            let n = natural_of(ui, child.id).unwrap_or(own_h);
                                            natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                            let used = r.response.rect.width();
                                            let last: Option<f32> =
                                                ui.data(|d| d.get_temp(width_id(child)));
                                            if last.is_none_or(|l| (l - used).abs() > 0.5) {
                                                ui.data_mut(|d| {
                                                    d.insert_temp(width_id(child), used)
                                                });
                                                plugin_dom::request_frame(ui.ctx());
                                            }
                                        }
                                    }
                                } else if row && wraps(style) {
                                    drawn |= draw_wrapped(ui, &flow, gap, font, inherit, cx);
                                } else if row
                                    && display.contains("flex")
                                    && !flow.is_empty()
                                    && (flow.iter().any(|c| {
                                        flex_basis(&c.style, font, ui.available_width(), cx)
                                            .is_some()
                                    }) || (width.is_some()
                                        && flow.iter().any(|c| c.style.flex_shrink.is_some())))
                                {
                                    // Non-growing flex row with explicit `flex-basis` or
                                    // `flex-shrink`: size items by basis/last-frame width
                                    // and shrink proportionally on overflow.
                                    let width_id = |c: &VNode| egui::Id::new(("luna-flex-w", c.id));
                                    let avail_w = ui.available_width();
                                    let gaps = gap * flow.len().saturating_sub(1) as f32;
                                    let base_ws: Vec<f32> = flow
                                        .iter()
                                        .map(|c| {
                                            flex_basis(&c.style, font, avail_w, cx)
                                                .or_else(|| cx.len(&c.style.width, font, avail_w))
                                                .or_else(|| {
                                                    ui.data(|d| d.get_temp::<f32>(width_id(c)))
                                                })
                                                .unwrap_or(0.0)
                                        })
                                        .collect();
                                    let shrinks: Vec<f32> =
                                        flow.iter().map(|c| flex_shrink(&c.style)).collect();
                                    let sum_base: f32 = base_ws.iter().sum();
                                    let overflow = (sum_base + gaps - avail_w).max(0.0);
                                    let shrink_weight: f32 =
                                        base_ws.iter().zip(&shrinks).map(|(b, s)| b * s).sum();
                                    for ((child, &bw_item), &sh) in
                                        flow.iter().zip(&base_ws).zip(&shrinks)
                                    {
                                        let target_w =
                                            if overflow > 0.5 && shrink_weight > 0.0 && sh > 0.0 {
                                                Some(
                                                    (bw_item
                                                        - overflow * (bw_item * sh)
                                                            / shrink_weight)
                                                        .max(0.0),
                                                )
                                            } else if flex_basis(&child.style, font, avail_w, cx)
                                                .is_some()
                                                && child.style.width.is_none()
                                            {
                                                Some(bw_item)
                                            } else {
                                                None
                                            };
                                        if let Some(tw) = target_w {
                                            if let Some(part) = item_part(child) {
                                                let (shown, took) = draw_across(
                                                    ui,
                                                    child,
                                                    row_h,
                                                    part,
                                                    Some(tw),
                                                    inherit,
                                                    cx,
                                                );
                                                drawn |= shown;
                                                let n = natural_of(ui, child.id).unwrap_or(took);
                                                natural_row =
                                                    Some(natural_row.map_or(n, |r| r.max(n)));
                                            } else {
                                                let r = ui.allocate_ui_with_layout(
                                                    vec2(tw, ui.available_height()),
                                                    Layout::top_down(Align::Min),
                                                    |ui| {
                                                        ui.set_width(tw);
                                                        draw_given(
                                                            ui,
                                                            child,
                                                            item_stretched(child),
                                                            inherit,
                                                            cx,
                                                        )
                                                    },
                                                );
                                                drawn |= r.inner;
                                                let n = natural_of(ui, child.id)
                                                    .unwrap_or_else(|| r.response.rect.height());
                                                natural_row =
                                                    Some(natural_row.map_or(n, |r| r.max(n)));
                                            }
                                        } else {
                                            let r = ui.scope(|ui| {
                                                draw_given(
                                                    ui,
                                                    child,
                                                    item_stretched(child),
                                                    inherit,
                                                    cx,
                                                )
                                            });
                                            drawn |= r.inner;
                                            let used_w = r.response.rect.width();
                                            let last: Option<f32> =
                                                ui.data(|d| d.get_temp(width_id(child)));
                                            if last.is_none_or(|l| (l - used_w).abs() > 0.5) {
                                                ui.data_mut(|d| {
                                                    d.insert_temp(width_id(child), used_w)
                                                });
                                                plugin_dom::request_frame(ui.ctx());
                                            }
                                            let n = natural_of(ui, child.id)
                                                .unwrap_or_else(|| r.response.rect.height());
                                            natural_row = Some(natural_row.map_or(n, |r| r.max(n)));
                                        }
                                    }
                                } else {
                                    // A row of a set height that centres its items
                                    // (a backdrop holding a dialog) puts each box in
                                    // the middle by the height it had last frame,
                                    // and so does a flex row that centres or ends
                                    // them, whatever its height.
                                    let cross = !stretch_items
                                        && row
                                        && center
                                        && height.or(min_height).is_some();
                                    // A column of a definite height shares what its
                                    // other items, as tall as last frame, leave among
                                    // those that grow (DownloadManager's app list,
                                    // `flex: 1`, puts its footer at the menu's foot).
                                    let height_id =
                                        |c: &VNode| egui::Id::new(("luna-flex-h", c.id));
                                    let column_free = (!row && total > 0.0)
                                        .then_some(height)
                                        .flatten()
                                        .map(|h| {
                                            let others: f32 = flow
                                                .iter()
                                                .zip(&grows)
                                                .filter(|(_, g)| **g <= 0.0)
                                                .map(|(c, _)| {
                                                    ui.data(|d| d.get_temp::<f32>(height_id(c)))
                                                        .unwrap_or(0.0)
                                                })
                                                .sum();
                                            let gaps = gap * flow.len().saturating_sub(1) as f32;
                                            (h - others - gaps).max(0.0)
                                        });
                                    for (child, g) in flow.iter().zip(&grows) {
                                        if let Some(align) = text_place
                                            && child.tag == "#text"
                                        {
                                            if let Some(text) = child
                                                .text
                                                .as_deref()
                                                .filter(|t| !t.trim().is_empty())
                                            {
                                                add_aligned(
                                                    ui,
                                                    rich(ui.ctx(), text, inherit, &child.style),
                                                    inherit,
                                                    align,
                                                );
                                                drawn = true;
                                            }
                                            continue;
                                        }
                                        if let Some(part) = item_part(child)
                                            && child.tag != "#text"
                                        {
                                            let (shown, _) = draw_across(
                                                ui, child, row_h, part, None, inherit, cx,
                                            );
                                            drawn |= shown;
                                            continue;
                                        }
                                        if cross
                                            && child.tag != "#text"
                                            && self_part(child).is_none()
                                        {
                                            let full = ui.available_height();
                                            let hid = egui::Id::new(("luna-cross", child.id));
                                            let last: Option<f32> = ui.data(|d| d.get_temp(hid));
                                            let skip =
                                                ((full - last.unwrap_or(full)) / 2.0).max(0.0);
                                            let r = ui.allocate_ui_with_layout(
                                                vec2(ui.available_width(), full),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.add_space(skip);
                                                    let top = ui.cursor().min.y;
                                                    let shown = draw(ui, child, inherit, cx);
                                                    (shown, ui.min_rect().max.y - top)
                                                },
                                            );
                                            let (shown, used) = r.inner;
                                            drawn |= shown;
                                            if last.is_none_or(|l| (l - used).abs() > 0.5) {
                                                ui.data_mut(|d| d.insert_temp(hid, used));
                                                plugin_dom::request_frame(ui.ctx());
                                            }
                                            continue;
                                        }
                                        // A centring column's items, and in a page
                                        // a flex row's, are as wide as what they
                                        // hold; a flex column's item may say where
                                        // it stands itself (`align-self`).
                                        let own = (!row && display.contains("flex"))
                                            .then(|| self_part(child))
                                            .flatten();
                                        let (fit, stretch) = match own {
                                            Some(Some(_)) => (true, false),
                                            Some(None) => (false, true),
                                            None => (
                                                cross_center || column_end,
                                                !cross_center && !column_end,
                                            ),
                                        };
                                        SHRINK.with(|s| {
                                            s.set(
                                                (!row && fit)
                                                    || (row
                                                        && plugin_dom::drawing_page()
                                                        && display.contains("flex")),
                                            )
                                        });
                                        FIT_ITEM.with(|s| {
                                            s.set(!row && fit && display.contains("flex"))
                                        });
                                        IN_COLUMN.with(|s| s.set(!row && stretch));
                                        FLEX_COLUMN.with(|s| {
                                            s.set(!row && stretch && display.contains("flex"))
                                        });
                                        let top = ui.cursor().min.y;
                                        let item = |ui: &mut egui::Ui| -> bool {
                                            match column_free {
                                                Some(free) if *g > 0.0 => {
                                                    let share = free * g / total;
                                                    draw_given(ui, child, Some(share), inherit, cx)
                                                }
                                                Some(_) => {
                                                    let r =
                                                        ui.scope(|ui| draw(ui, child, inherit, cx));
                                                    let used = r.response.rect.height();
                                                    let last: Option<f32> =
                                                        ui.data(|d| d.get_temp(height_id(child)));
                                                    if last.is_none_or(|l| (l - used).abs() > 0.5) {
                                                        ui.data_mut(|d| {
                                                            d.insert_temp(height_id(child), used)
                                                        });
                                                        plugin_dom::request_frame(ui.ctx());
                                                    }
                                                    r.inner
                                                }
                                                None => {
                                                    let basis_h = (!row
                                                        && display.contains("flex")
                                                        && child.style.height.is_none())
                                                    .then(|| {
                                                        flex_basis_definite(
                                                            &child.style,
                                                            font,
                                                            height,
                                                            cx,
                                                        )
                                                    })
                                                    .flatten();
                                                    draw_given(
                                                        ui,
                                                        child,
                                                        basis_h.or_else(|| item_stretched(child)),
                                                        inherit,
                                                        cx,
                                                    )
                                                }
                                            }
                                        };
                                        // An item that stands elsewhere across the
                                        // column than its siblings is laid out in a
                                        // run of its own, placed so.
                                        drawn |= match own {
                                            Some(part) => {
                                                let align = match part {
                                                    Some(p) if p >= 0.75 => Align::Max,
                                                    Some(p) if p >= 0.25 => Align::Center,
                                                    _ => Align::Min,
                                                };
                                                ui.allocate_ui_with_layout(
                                                    vec2(ui.available_width(), 0.0),
                                                    Layout::top_down(align),
                                                    item,
                                                )
                                                .inner
                                            }
                                            None => item(ui),
                                        };
                                        if let Some(n) = natural_of(ui, child.id) {
                                            if row {
                                                natural_row =
                                                    Some(natural_row.map_or(n, |r| r.max(n)));
                                            } else {
                                                natural_more +=
                                                    n - (ui.min_rect().max.y - top).max(0.0);
                                            }
                                        }
                                        SHRINK.with(|s| s.set(false));
                                        FIT_ITEM.with(|s| s.set(false));
                                        IN_COLUMN.with(|s| s.set(false));
                                        FLEX_COLUMN.with(|s| s.set(false));
                                    }
                                }
                            }
                            let took = (ui.min_rect().max.y - begin.y).max(0.0);
                            content_natural = Some(if row {
                                natural_row.unwrap_or(took)
                            } else {
                                (took + natural_more).max(0.0)
                            });
                            if shrink {
                                let used = ui.min_rect().width();
                                if wrapped.is_none_or(|w| (w - used).abs() > 0.5) {
                                    ui.data_mut(|d| d.insert_temp(shrink_id, used));
                                    plugin_dom::request_frame(ui.ctx());
                                }
                            }
                            if free_height {
                                let h = shared_tallest.unwrap_or_else(|| ui.min_rect().height());
                                if held.is_none_or(|l| (l - h).abs() > 0.5) {
                                    ui.data_mut(|d| d.insert_temp(row_height_id, h));
                                    plugin_dom::request_frame(ui.ctx());
                                }
                            }
                            if !justify.is_empty() {
                                let used = ui.min_rect().max - begin;
                                // The items' own room, without what was shared
                                // out between them.
                                let shared = between * items.saturating_sub(1) as f32;
                                let used = if row {
                                    vec2(used.x - shared, used.y)
                                } else {
                                    vec2(used.x, used.y - shared)
                                };
                                let used = vec2(used.x.max(0.0), used.y.max(0.0));
                                if last.is_none_or(|l| (l - used).length() > 0.5) {
                                    ui.data_mut(|d| d.insert_temp(content_id, used));
                                    plugin_dom::request_frame(ui.ctx());
                                }
                            }
                        })
                    };
                    let out = if scroll_pad_x > 0.0 {
                        let origin = ui.cursor().min;
                        let padded_max = Rect::from_min_size(
                            egui::pos2(origin.x + scroll_pad[3], origin.y),
                            vec2(inner_room.x, ui.available_height()),
                        );
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .max_rect(padded_max)
                                .layout(Layout::top_down(Align::Min)),
                        );
                        let out = draw_body(&mut child);
                        let used_h = (child.min_rect().max.y - origin.y).max(0.0);
                        let used_w = (child.min_rect().width() + scroll_pad_x).min(scroll_avail_w);
                        ui.allocate_space(vec2(used_w, used_h));
                        out
                    } else {
                        draw_body(ui)
                    };
                    if scroll_pad[2] > 0.0 {
                        ui.allocate_space(vec2(0.0, scroll_pad[2]));
                    }
                    out
                });
                if let Some((layer, from)) = flow_from {
                    let to = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0);
                    flow_clip_range = Some((layer, from, to));
                }
                CLIPPED_FLOW.with(|c| c.set(prev_clipped));
            })
            .response;
        let r_box = shown.rect - margin.map_or(Margin::ZERO, margin_of);
        let self_clip = clip_path_resolved.is_some().then(|| clip_for_box(r_box));
        if let Some((layer, from, to)) = flow_clip_range.take() {
            let clip_from = box_clip_from
                .filter(|(bl, _)| *bl == layer)
                .map_or(from, |(_, bf)| bf.min(from));
            let (clip_box, clip_corners) =
                self_clip.unwrap_or_else(|| (padding_box(r_box), CornerRadius::ZERO));
            let clip_r = clip_box.intersect(ui.clip_rect());
            let round_clip = self_clip.is_some() && clip_corners != CornerRadius::ZERO;
            ui.ctx().graphics_mut(|g| {
                let list = g.entry(layer);
                for i in clip_from..to {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                        c.clip_rect = c.clip_rect.intersect(clip_r);
                        if round_clip {
                            clip_shape_rounded(&mut c.shape, clip_box, clip_corners);
                        }
                    });
                }
            });
        }
        // Resolve percentage and per-corner `border-radius` against the actual
        // laid-out border box so `inset: 0`, flex-grown, and content-sized
        // elements get accurate corners for shadows, backdrops, fills,
        // gradients, and filters.
        let eff_radii = radius_resolved.as_deref().map_or(init_radii, |v| {
            parse_corners_f32(v, r_box.width(), r_box.height(), font, cx.viewport)
        });
        let eff_corners = corners_u8(eff_radii);
        if let Some(idx) = shadow_slot {
            let shape = shadows.outside(r_box, eff_radii, ui.opacity());
            ui.painter().set(idx, shape);
        }
        if let Some(idx) = inset_slot {
            let sides = [[0, 3], [0, 1], [2, 1], [2, 3]];
            let radii = std::array::from_fn(|i| {
                let [a, b] = sides[i];
                (eff_radii[i] - bw[a].max(bw[b])).max(0.0)
            });
            let shape = shadows.inside(padding_box(r_box), radii, ui.opacity());
            ui.painter().set(idx, shape);
        }
        if let (Some(idx), Some(backdrop)) = (backdrop_slot, &backdrop)
            && let Some(shape) = super::backdrop::shape(r_box, eff_corners, backdrop, ui.opacity())
        {
            ui.painter().set(idx, shape);
        }
        if let Some(idx) = hand {
            let r = r_box;
            let edges = border.map(|(_, c)| Edges {
                widths: bw,
                colours: sides.unwrap_or([c; 4]),
                dash,
            });
            // `border-radius: 50%` rounds the whole box, border included.
            let half = radius_resolved
                .as_deref()
                .and_then(|v| v.trim().strip_suffix('%')?.trim().parse::<f32>().ok())
                .is_some_and(|p| p >= 50.0);
            let hand_radii = if half {
                [r.width().max(r.height()); 4]
            } else {
                eff_radii
            };
            let hand_fill = if has_radial_mask || blurred_bg {
                None
            } else {
                fill
            };
            if let Some(edge) = hand_edge {
                ui.painter()
                    .set(idx, box_shape(r, hand_radii, hand_fill, None, rot));
                ui.painter()
                    .set(edge, box_shape(r, hand_radii, None, edges, rot));
            } else {
                ui.painter()
                    .set(idx, box_shape(r, hand_radii, hand_fill, edges, rot));
            }
        }
        if let Some(idx) = bg {
            let r = r_box;
            if has_url {
                paint_background(ui, idx, r, style, rot, eff_corners, cx);
            } else {
                let radial_mask = mask_resolved
                    .as_deref()
                    .and_then(|m| plugin_dom::parse_radial_mask(m, r, font, cx.viewport));
                let blur_pair = radial_mask
                    .is_none()
                    .then_some(box_blur)
                    .flatten()
                    .map(|sigma| plugin_dom::blur_radial_mask(r, sigma));
                let paint_r = blur_pair.as_ref().map_or(r, |(br, _)| *br);
                let paint_corners = if blur_pair.is_some() {
                    None
                } else {
                    Some(eff_corners)
                };
                let eff_mask = radial_mask
                    .as_ref()
                    .or_else(|| blur_pair.as_ref().map(|(_, m)| m));
                let active_clip = OVERFLOW_CLIP.with(|c| c.get());
                let push_mesh = |mesh: egui::Mesh, out: &mut Vec<egui::Shape>| {
                    let mesh = if let Some((cr, cc)) = active_clip {
                        plugin_dom::clip_mesh_rounded(&mesh, cr, cc)
                    } else {
                        mesh
                    };
                    let mesh = if let Some((cr, cc)) = self_clip {
                        plugin_dom::clip_mesh_rounded(&mesh, cr, cc)
                    } else {
                        mesh
                    };
                    if !mesh.is_empty() {
                        out.push(egui::Shape::mesh(mesh));
                    }
                };
                let anim_key = |name: &str, base: f32| -> f32 {
                    let initial = cx
                        .vars
                        .get(&format!("@property {name}"))
                        .and_then(|v| super::theme_gradient::angle(v))
                        .unwrap_or(base);
                    super::theme_motion::angle_at(
                        ui.ctx(),
                        &format!("luna-node-{}", node.id),
                        style,
                        cx.keyframes,
                        name,
                        initial,
                        node.anim_gen,
                    )
                    .unwrap_or(initial)
                };
                let mut meshes: Vec<egui::Shape> = Vec::new();
                if let (Some(c), Some(m)) = (fill, eff_mask)
                    && let Some(mesh) =
                        plugin_dom::radial_masked_fill_mesh(paint_r, paint_corners, c, m)
                {
                    push_mesh(mesh, &mut meshes);
                }
                if let Some(layers) = &gradient {
                    // The whole gradients, inside the box's corners, first on top.
                    for layer in layers.iter().rev() {
                        let mesh = match layer {
                            BoxGradient::Linear(g) => {
                                let angle = g
                                    .spin
                                    .as_deref()
                                    .map_or(g.angle, |name| anim_key(name, g.angle));
                                if let Some(m) = eff_mask {
                                    plugin_dom::radial_masked_linear_mesh(
                                        paint_r,
                                        paint_corners,
                                        g,
                                        angle,
                                        m,
                                    )
                                } else {
                                    super::theme_gradient::mesh(
                                        paint_r,
                                        paint_corners,
                                        g,
                                        angle,
                                        g.position,
                                    )
                                }
                            }
                            BoxGradient::Radial(layer) => plugin_dom::radial_box_mesh_masked(
                                layer,
                                paint_r,
                                paint_corners,
                                font,
                                cx.viewport,
                                eff_mask,
                            ),
                            BoxGradient::Conic(conic) => {
                                let from_deg = conic
                                    .spin
                                    .as_deref()
                                    .map_or(conic.from_deg, |name| anim_key(name, conic.from_deg));
                                plugin_dom::conic_box_mesh(
                                    conic,
                                    from_deg,
                                    paint_r,
                                    paint_corners,
                                    eff_mask,
                                )
                            }
                        };
                        if let Some(mesh) = mesh {
                            push_mesh(mesh, &mut meshes);
                        }
                    }
                }
                ui.painter().set(idx, egui::Shape::Vec(meshes));
            }
        }
        shown
    };
    let rect = if max_content_w {
        let mut child_ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
            ui.cursor().min,
            vec2(100_000.0, ui.available_height()),
        )));
        let shown = render_box(&mut child_ui);
        let r = shown.rect;
        let reserve = if clipped_parent {
            vec2(r.width().min(parent_avail_w), r.height())
        } else {
            r.size()
        };
        ui.allocate_space(reserve);
        r
    } else {
        ui.scope(render_box).inner.rect
    };
    if let Some(c) = content_natural {
        if held_column {
            let last: Option<f32> = ui.data(|d| d.get_temp(natural_id));
            if last.is_none_or(|l| (l - c).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(natural_id, c));
                plugin_dom::request_frame(ui.ctx());
            }
        }
        // Its own height, else what it holds, within its `min-height` and
        // `max-height`, with its padding, border and margins.
        let mut h = own_inner.unwrap_or(c);
        if let Some(m) = max_inner {
            h = h.min(m);
        }
        if let Some(m) = min_height {
            h = h.max(m);
        }
        note_natural(
            ui,
            node.id,
            h + block_inset + margin.map_or(0.0, |m| m[0] + m[2]),
        );
    }
    NESTED.with(|n| n.set(nested));
    CONTAINER_HEIGHT.with(|c| c.set(outer_basis));
    if let Some(prev) = prev_details_summary {
        DETAILS_SUMMARY.with(|s| s.set(prev));
    }
    if list {
        LIST_ITEMS.with(|l| l.borrow_mut().pop());
    }
    // A list item's marker hangs outside it, as Chromium's `outside`
    // marker: its text ends a space before the item's border box, on the
    // middle of its first line (DownloadManager's About bullets).
    if node.tag == "li" && (display.is_empty() || display.contains("list-item")) {
        let n = LIST_ITEMS.with(|l| {
            let mut l = l.borrow_mut();
            l.last_mut().map_or(1, |c| {
                *c += 1;
                *c
            })
        });
        let m = margin.unwrap_or([0.0; 4]);
        let font_id = font_of(ui.ctx(), inherit, style);
        let row = ui.ctx().fonts_mut(|f| f.row_height(&font_id));
        let line = inherit.line_height.map_or(row, |l| l.points(inherit.size));
        let left = rect.left() + m[3];
        let top = rect.top() + m[0] + bw[0] + pads.map_or(0.0, |p| p[0]);
        // The first line's baseline, the face's ascent being about 0.8 of
        // its row.
        let ascent = row * 0.8;
        let baseline = top + (line - row) / 2.0 + ascent;
        match inherit.marker {
            Marker::None => {}
            Marker::Decimal => {
                if let Some(text) = inherit.marker.text(n) {
                    // "1. ": the number, then a space before the item.
                    let galley = ui.painter().layout_no_wrap(text, font_id, inherit.color);
                    let pos = egui::pos2(
                        left - inherit.size * 0.28 - galley.size().x,
                        top + (line - galley.size().y) / 2.0,
                    );
                    ui.painter().galley(pos, galley, inherit.color);
                }
            }
            shape => {
                // Chromium's symbol marker (`LayoutListMarker`): a box
                // `(ascent * 2/3 + 1) / 2` wide, its top half the ascent over
                // the baseline, 7 pixels of padding before the item.
                let d = ((ascent * 2.0 / 3.0 + 1.0) / 2.0).floor().max(2.0);
                let r = Rect::from_min_size(
                    egui::pos2(left - 7.0 - d + 1.0, baseline - ascent / 2.0),
                    vec2(d, d),
                );
                let p = ui.painter();
                match shape {
                    Marker::Square => {
                        p.rect_filled(r, 0.0, inherit.color);
                    }
                    Marker::Circle => {
                        p.circle_stroke(r.center(), d / 2.0 - 0.5, Stroke::new(1.0, inherit.color));
                    }
                    _ => {
                        p.circle_filled(r.center(), d / 2.0, inherit.color);
                    }
                }
            }
        }
    }
    let border_box = rect - margin.map_or(Margin::ZERO, margin_of);
    if !under.is_empty() || !between.is_empty() || has_sibling_backs || lights {
        let last: Option<Rect> = ui.data(|d| d.get_temp(box_id));
        if last.is_none_or(|l| {
            (l.min - border_box.min).length() > 0.5 || (l.size() - border_box.size()).length() > 0.5
        }) {
            ui.data_mut(|d| d.insert_temp(box_id, border_box));
            plugin_dom::request_frame(ui.ctx());
        }
    }
    let layer_shown_at = SHOWN_AT
        .get()
        .filter(|(l, _)| *l == ui.layer_id())
        .map(|(_, t)| t);
    let shown_border_box = layer_shown_at.map_or(border_box, |t| t * border_box);
    if node.id & MEASURE_ID == 0 {
        // Scripts read the border box (`getBoundingClientRect`), and a drag
        // region is the border box too: the margins are outside both.
        plugin_dom::node_drawn(node.id, shown_border_box);
        if let Some(block) = asked.as_ref().and_then(|a| a.block.as_deref()) {
            let align = match block {
                "center" => Some(Align::Center),
                "end" => Some(Align::Max),
                "nearest" => None,
                _ => Some(Align::Min),
            };
            let animation = if asked.as_ref().is_some_and(|a| a.smooth) {
                ui.style().scroll_animation
            } else {
                egui::style::ScrollAnimation::none()
            };
            ui.scroll_to_rect_animation(border_box, align, animation);
        }
        if let Some(region) = style.app_region.as_deref() {
            plugin_dom::app_region(shown_border_box, region.trim() == "drag");
        }
    }
    // Absolutely positioned children sit in this element's padding box (inside
    // border_box, never shifted by outer margins).
    for child in placed {
        if !child.style.hidden() {
            place(ui, child, border_box, inherit);
            drawn = true;
        }
    }
    if style.outline.is_some() || filter.is_some() {
        let (w, h) = (border_box.width(), border_box.height());
        let radii = radius_resolved.as_deref().map_or(init_radii, |v| {
            parse_corners_f32(v, w, h, font, cx.viewport)
        });
        if let Some(ring) =
            box_effects::outline(style, border_box, radii, rot, font, inherit.color, cx)
        {
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(opacity.unwrap_or(1.0));
            painter.add(ring);
        }
        if let Some(filter) = filter {
            filter.end(ui, radii);
        }
    }
    SIBLING_BACKS.with(|b| b.borrow_mut().truncate(backs_before));
    if recording_backs
        && let Some(f) = fill
        && f.a() > 0
    {
        let eff = if let Some(o) = opacity {
            let [r, g, b, a] = f.to_srgba_unmultiplied();
            Color32::from_rgba_unmultiplied(
                r,
                g,
                b,
                (f32::from(a) * o).round().clamp(0.0, 255.0) as u8,
            )
        } else {
            f
        };
        if eff.a() > 0 {
            SIBLING_BACKS.with(|b| b.borrow_mut().push((border_box, eff)));
        }
    }
    // `pointer-events: none` (radiant-lyrics' full-window background canvas)
    // lets the pointer through to what is under it.
    // The margins are outside it for the pointer too.
    let rect = border_box;
    let hit_rect = leaf_response.as_ref().map_or(rect, |r| r.rect);
    // The app's own field or slider takes the pointer where it is laid out.
    let shown_at = SHOWN_AT
        .get()
        .filter(|(l, _)| *l == ui.layer_id() && leaf_response.is_none())
        .map(|(_, t)| t);
    let clip = ui.clip_rect();
    let over = |r: Rect| {
        let seen = clip.intersect(r);
        let seen = shown_at.map_or(seen, |t| t * seen);
        pointer_on(ui.ctx(), ui.layer_id(), seen)
    };
    let shown_hit_rect = shown_at.map_or(hit_rect, |t| t * hit_rect);
    let (mut taken, mut titled) = (false, false);
    if !inert && (over(rect) || over(hit_rect)) {
        let listens = |a: &str, b: &str| node.listens.iter().any(|l| l == a || l == b);
        plugin_dom::pointer_over_node(
            under_pointer,
            plugin_dom::Hit {
                id: node.id,
                rect: shown_hit_rect,
                moves: listens("mousemove", "pointermove"),
                pointer_press: listens("pointerdown", "pointerup"),
                mouse_press: listens("mousedown", "mouseup"),
                clicks,
                control: match &leaf_response {
                    Some(r) => r.enabled() && r.sense.senses_click(),
                    None => {
                        clickable
                            && (is_button
                                || is_link
                                || is_summary
                                || is_label
                                || style.cursor.as_deref() == Some("pointer")
                                || attr(node, "title").is_some())
                    }
                },
                titled: attr(node, "title").is_some(),
            },
        );
        taken = plugin_dom::pointer_inside(under_pointer, |h| h.control);
        titled = plugin_dom::pointer_inside(under_pointer, |h| h.titled);
    }
    drawn |= fill.is_some() || width.is_some() || height.is_some() || has_url;
    if !drawn {
        return false;
    }

    if inert {
        return true;
    }
    let response = match leaf_response {
        Some(r) => r,
        None => {
            let id = egui::Id::new(("luna-node", node.id));
            // egui gives the pointer to the box laid last, the outer one. It
            // leaves it to what does something of its own there (a list that
            // opens, a field that keeps the focus, a button with its hand),
            // but for a press it took before the pointer was seen there.
            let pressed = || {
                let last = ui.ctx().read_response(id);
                last.is_some_and(|r| r.interact_pointer_pos().is_some())
            };
            let sense = if clickable && (!taken || pressed()) {
                Sense::click()
            } else {
                Sense::hover()
            };
            match shown_at {
                Some(t) => {
                    ui.set_clip_rect(t * clip.intersect(rect));
                    let response = ui.interact(t * rect, id, sense);
                    ui.set_clip_rect(clip);
                    response
                }
                None => ui.interact(rect, id, sense),
            }
        }
    };
    let pointer = !disabled_control
        && (style.cursor.as_deref() == Some("pointer") || is_button || is_link || is_summary);
    let response = if pointer {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    let tooltip = attr(node, "title").filter(|t| !t.is_empty()).or_else(|| {
        (is_button || is_link)
            .then(|| attr(node, "aria-label").filter(|t| !t.is_empty()))
            .flatten()
    });
    // One inside with a title shows its own.
    if let Some(title) = tooltip.filter(|_| !titled) {
        response.clone().on_hover_text(title);
    }
    events(ui, node, &response);
    true
}

fn is_disabled_control(node: &VNode) -> bool {
    attr(node, "disabled").is_some()
        && matches!(
            node.tag.as_str(),
            "button" | "input" | "select" | "textarea"
        )
}

/// A label for a control: a click on its words is one on the control.
fn names_control(node: &VNode) -> bool {
    fn holds_one(nodes: &[VNode]) -> bool {
        nodes.iter().any(|n| {
            matches!(n.tag.as_str(), "button" | "input" | "select" | "textarea")
                || holds_one(&n.children)
        })
    }
    node.tag == "label" && (attr(node, "for").is_some() || holds_one(&node.children))
}

/// Send the listened-for events of an element's response.
fn events(ui: &egui::Ui, node: &VNode, response: &egui::Response) {
    let listens = |kind: &str| node.listens.iter().any(|l| l == kind);
    let disabled = is_disabled_control(node);
    let is_check_or_radio = node.tag == "input"
        && attr(node, "type")
            .is_some_and(|t| t.eq_ignore_ascii_case("checkbox") || t.eq_ignore_ascii_case("radio"));
    let is_clickable_input = node.tag == "input"
        && attr(node, "type").is_some_and(|t| {
            t.eq_ignore_ascii_case("file")
                || t.eq_ignore_ascii_case("button")
                || t.eq_ignore_ascii_case("submit")
                || t.eq_ignore_ascii_case("reset")
        });
    // egui gives a press to the last widget laid over the pointer, which is
    // the outermost element (its box is known only after its children
    // drew). A browser aims clicks at the deepest element under the pointer
    // and lets them bubble, so they go there (star-ratings tells its five
    // star SVGs apart by `event.target`).
    let deepest = plugin_dom::pointer_in(node.id);
    let target = DomTarget::Node(deepest.map_or(node.id, |h| h.id));
    // It is heard there, if not here (a button in a row that hears right
    // clicks only).
    let heard = |click: usize| deepest.is_some_and(|h| h.clicks[click]);
    let data = |ui: &egui::Ui| {
        let pos = response
            .interact_pointer_pos()
            .or(response.hover_pos())
            .unwrap_or_default();
        let m = ui.input(|i| i.modifiers);
        let r = deepest.map_or(response.rect, |h| h.rect);
        // The element's drawn box goes along, so `getBoundingClientRect()`
        // in the handler is the element's own, not its anchor's (star-ratings
        // reads which half of a star was clicked).
        json!({
            "clientX": pos.x, "clientY": pos.y, "button": 0,
            "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
            "rect": [r.min.x, r.min.y, r.width(), r.height()],
        })
    };
    if !disabled
        && !is_check_or_radio
        && response.clicked()
        && (heard(0)
            || listens("click")
            || node.tag == "button"
            || node.tag == "a"
            || node.tag == "summary"
            || names_control(node)
            || is_clickable_input)
    {
        plugin_dom::send(target.clone(), "click", data(ui));
    }
    if !disabled && response.double_clicked() && (heard(1) || listens("dblclick")) {
        plugin_dom::send(target.clone(), "dblclick", data(ui));
    }
    // Unless it went with the press (`plugin_dom::filter_raw_input`).
    if !disabled
        && response.secondary_clicked()
        && (heard(2) || listens("contextmenu"))
        && !plugin_dom::contextmenu_sent()
    {
        let mut d = data(ui);
        d["button"] = json!(2);
        plugin_dom::send(target.clone(), "contextmenu", d);
    }
    if listens("wheel") && response.hovered() {
        let delta = plugin_dom::wheel_delta(ui.ctx());
        if delta != Vec2::ZERO {
            plugin_dom::send(
                target,
                "wheel",
                json!({ "deltaX": -delta.x, "deltaY": -delta.y, "deltaMode": 0,
                        "shiftKey": ui.input(|i| i.modifiers.shift) }),
            );
            plugin_dom::take_wheel(ui.ctx());
        }
    }
}

/// Whether a browser could wrap the text somewhere: at a space, after a
/// hyphen or slash, or between CJK characters. One that cannot ("00:40:30",
/// Total Play Time's pill) stays on one line and overflows, as in CSS.
fn breakable(text: &str) -> bool {
    text.trim().chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '-' | '/' | '\u{200B}' | '\u{2010}' | '\u{2013}' | '\u{2014}'
            )
            || u32::from(c) >= 0x2E80
    })
}

/// A text label, without its shadows. With a `line-height` taller than the face's own row each
/// line is that tall and its glyphs sit in its middle, as CSS splits the
/// leading above and below them (egui puts the room under the glyphs).
/// A line shorter than the face's row (`line-height: 1.3` in a face with a
/// tall row) takes only its own height, the glyphs centred in it.
fn add_line(
    ui: &mut egui::Ui,
    text: RichText,
    wrap: Option<egui::TextWrapMode>,
    inherit: Inherit,
) -> egui::Response {
    let Some(lh) = inherit.line_height else {
        let mut label = egui::Label::new(text);
        if let Some(wrap) = wrap {
            label = label.wrap_mode(wrap);
        }
        return ui.add(label);
    };
    let line = lh.points(inherit.size);
    let font = font_of(ui.ctx(), inherit, &Style::default());
    let face = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        wrap,
        ui.available_width(),
        egui::FontSelection::Default,
    );
    let one_line = galley.rows.len() <= 1;
    let size = if one_line {
        vec2(galley.size().x, line)
    } else {
        galley.size()
    };
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        // egui puts a tall line's room under the glyphs.
        let top = if one_line {
            rect.center().y - face / 2.0
        } else {
            rect.top() + ((line - face) / 2.0).max(0.0)
        };
        ui.painter()
            .galley(egui::pos2(rect.left(), top), galley, inherit.color);
    }
    response
}

/// Words that are a block's own text, wrapped at the block's width with
/// each line placed by its `text-align` (`align`: centre or right), as
/// DownloadManager's two-line empty-queue note stands centred.
fn add_aligned(
    ui: &mut egui::Ui,
    text: RichText,
    inherit: Inherit,
    align: Align,
) -> egui::Response {
    let width = ui.available_width().max(1.0);
    let mut job = egui::WidgetText::from(text).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        Align::Min,
    );
    let job_mut = std::sync::Arc::make_mut(&mut job);
    job_mut.wrap.max_width = width;
    job_mut.halign = align;
    let line = inherit.line_height.map(|l| l.points(inherit.size));
    if let Some(line) = line {
        for s in &mut job_mut.sections {
            s.format.line_height = Some(line);
        }
    }
    let galley = ui.ctx().fonts_mut(|f| f.layout_job((*job).clone()));
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y), Sense::hover());
    if ui.is_rect_visible(rect) {
        let x = match align {
            Align::Center => rect.center().x,
            Align::Max => rect.right(),
            Align::Min => rect.left(),
        };
        // egui puts a tall line's room under the glyphs: half of it goes
        // above, as CSS centres the glyphs in their line.
        let font = font_of(ui.ctx(), inherit, &Style::default());
        let face = ui.ctx().fonts_mut(|f| f.row_height(&font));
        let lift = line.map_or(0.0, |l| ((l - face) / 2.0).max(0.0));
        ui.painter()
            .galley(egui::pos2(x, rect.top() + lift), galley, inherit.color);
    }
    response
}

/// The font plugin text is drawn in: its weight and size, or a font the
/// plugin declared that egui's fonts in `ctx` have now.
fn font_of(ctx: &egui::Context, inherit: Inherit, style: &Style) -> egui::FontId {
    let font = if inherit.weight >= 700 {
        crate::theme::bold(inherit.size)
    } else if inherit.weight >= 600 {
        crate::theme::semibold(inherit.size)
    } else if inherit.weight >= 500 {
        crate::theme::medium(inherit.size)
    } else {
        crate::theme::regular(inherit.size)
    };
    let family = match style.font_family.as_deref().map(str::trim) {
        Some(value) if value != "inherit" => plugin_dom::element_font_id(value),
        _ => inherit.family,
    };
    match family.and_then(|f| plugin_dom::font_by_id(ctx, f, inherit.weight)) {
        Some(family) => egui::FontId::new(inherit.size, family),
        None => font,
    }
}

fn rich(ctx: &egui::Context, text: &str, inherit: Inherit, style: &Style) -> RichText {
    let font = font_of(ctx, inherit, style);
    let mut text = if inherit.upper {
        RichText::new(text.to_uppercase())
    } else {
        RichText::new(text)
    }
    .font(font)
    .color(inherit.color);
    if let Some(lh) = inherit.line_height {
        text = text.line_height(Some(lh.points(inherit.size)));
    }
    if inherit.italic {
        text = text.italics();
    }
    if let Some(d) = &style.text_decoration {
        if d.contains("underline") {
            text = text.underline();
        }
        if d.contains("line-through") {
            text = text.strikethrough();
        }
    }
    text
}

/// Computes the normalized UV rect (`[0..1]×[0..1]`) for CSS `object-fit: cover`
/// that center-crops an image of `natural` dimensions into a `target` box.
fn object_fit_cover_uv(natural: Vec2, target: Vec2) -> Rect {
    if natural.x <= 0.0 || natural.y <= 0.0 || target.x <= 0.0 || target.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let nat_aspect = natural.x / natural.y;
    let box_aspect = target.x / target.y;
    if nat_aspect > box_aspect {
        let u_span = (box_aspect / nat_aspect).clamp(0.0, 1.0);
        let u0 = (1.0 - u_span) * 0.5;
        Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(u0 + u_span, 1.0))
    } else {
        let v_span = (nat_aspect / box_aspect).clamp(0.0, 1.0);
        let v0 = (1.0 - v_span) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, v0), Pos2::new(1.0, v0 + v_span))
    }
}

/// Replaced elements: images, SVG, form controls. `true` when drawn, plus any
/// interactive widget response so `draw_box` avoids layering a competing hit rect.
fn leaf(
    ui: &mut egui::Ui,
    node: &VNode,
    inherit: Inherit,
    width: Option<f32>,
    height: Option<f32>,
    rot: f32,
    cx: &Cx,
) -> (bool, Option<egui::Response>) {
    let attr_len = |name: &str, reference: f32| {
        attr(node, name).and_then(|v| {
            let resolved = css::resolve_vars_cow(v, cx.vars);
            let s = resolved.trim();
            css::length(s, inherit.size, reference, cx.viewport)
                .or_else(|| s.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0))
        })
    };
    match node.tag.as_str() {
        "canvas" => (super::luna_canvas::show(ui, node, width, height), None),
        "video" => (super::luna_video::show(ui, node, width, height), None),
        "svg" | "img" => {
            let (w, h) = (
                width.or_else(|| attr_len("width", ui.available_width())),
                height.or_else(|| attr_len("height", ui.available_height())),
            );
            // An image or inline SVG CSS gives no size keeps its natural/viewBox
            // dimensions (and its aspect ratio when only one side is set), within
            // the room it has.
            let natural = node
                .natural
                .filter(|[nw, nh]| *nw > 0.0 && *nh > 0.0)
                .or_else(|| {
                    (node.tag == "svg")
                        .then(|| {
                            node.markup
                                .as_deref()
                                .and_then(|m| svg_intrinsic_size(m.as_bytes()))
                                .map(|v| [v.x, v.y])
                        })
                        .flatten()
                });
            let size = match (w, h, natural) {
                (Some(w), Some(h), _) => vec2(w, h),
                (Some(w), None, Some([nw, nh])) => vec2(w, w * nh / nw),
                (None, Some(h), Some([nw, nh])) => vec2(h * nw / nh, h),
                (None, None, Some([nw, nh])) => {
                    let fit = (ui.available_width().max(1.0) / nw).min(1.0);
                    vec2(nw * fit, nh * fit)
                }
                (w, h, None) => vec2(
                    w.unwrap_or(inherit.size + 4.0),
                    h.unwrap_or(inherit.size + 4.0),
                ),
            };
            let Some(source) = image_source_styled(
                node,
                inherit.color,
                inherit.fill,
                inherit.back,
                &inherit.svg,
            ) else {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let _ = rect;
                return (true, None);
            };
            let image = match source {
                ImageSource::Uri(uri) => egui::Image::new(uri),
                ImageSource::Bytes(uri, bytes) => {
                    track_dynamic_image(ui.ctx(), &uri);
                    egui::Image::from_bytes(uri, bytes)
                }
            };
            let pixelated = node
                .style
                .image_rendering
                .as_deref()
                .is_some_and(|r| r.contains("pixel") || r.contains("crisp"));
            let object_fit = node
                .style
                .object_fit
                .as_deref()
                .map(|v| css::resolve_vars_cow(v, cx.vars))
                .map(|v| {
                    v.trim()
                        .trim_end_matches("!important")
                        .trim()
                        .to_ascii_lowercase()
                });
            if matches!(object_fit.as_deref(), Some("cover" | "none" | "scale-down")) {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let img = image.texture_options(if pixelated {
                    egui::TextureOptions::NEAREST
                } else {
                    egui::TextureOptions::LINEAR
                });
                match img.load_for_size(ui.ctx(), size) {
                    Ok(egui::load::TexturePoll::Ready { texture }) => {
                        let nat = texture.size;
                        if nat.x > 0.0 && nat.y > 0.0 && rect.is_positive() {
                            let (paint_rect, uv) = match object_fit.as_deref() {
                                Some("cover") => (rect, object_fit_cover_uv(nat, rect.size())),
                                Some("scale-down") => {
                                    let s =
                                        (rect.width() / nat.x).min(rect.height() / nat.y).min(1.0);
                                    (
                                        Rect::from_center_size(rect.center(), nat * s),
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    )
                                }
                                _ => {
                                    // `object-fit: none`: center at 1:1 natural size,
                                    // cropping UVs if larger than `rect`.
                                    let placed = Rect::from_center_size(rect.center(), nat);
                                    let clip = placed.intersect(rect);
                                    let uv = Rect::from_min_max(
                                        Pos2::new(
                                            ((clip.min.x - placed.min.x) / nat.x).clamp(0.0, 1.0),
                                            ((clip.min.y - placed.min.y) / nat.y).clamp(0.0, 1.0),
                                        ),
                                        Pos2::new(
                                            ((clip.max.x - placed.min.x) / nat.x).clamp(0.0, 1.0),
                                            ((clip.max.y - placed.min.y) / nat.y).clamp(0.0, 1.0),
                                        ),
                                    );
                                    (clip, uv)
                                }
                            };
                            if paint_rect.is_positive() {
                                let mut mesh = egui::Mesh::with_texture(texture.id);
                                mesh.add_rect_with_uv(
                                    paint_rect,
                                    uv,
                                    Color32::WHITE.gamma_multiply(ui.opacity()),
                                );
                                if rot != 0.0 {
                                    let c = rect.center();
                                    let rotation = egui::emath::Rot2::from_angle(rot);
                                    for v in &mut mesh.vertices {
                                        v.pos = c + rotation * (v.pos - c);
                                    }
                                }
                                if let Some(corners) =
                                    image_radius(&node.style, size, inherit.size, cx)
                                {
                                    mesh = plugin_dom::clip_mesh_rounded(&mesh, rect, corners);
                                }
                                if let Some((cr, cc)) = OVERFLOW_CLIP.with(|c| c.get()) {
                                    mesh = plugin_dom::clip_mesh_rounded(&mesh, cr, cc);
                                }
                                if !mesh.is_empty() {
                                    ui.painter().add(egui::Shape::mesh(mesh));
                                }
                            }
                        }
                    }
                    Ok(egui::load::TexturePoll::Pending { .. }) => {
                        if !crate::theme::unseen(ui.ctx()) {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    }
                    Err(_) => {}
                }
                return (true, None);
            }
            let maintain = !matches!(object_fit.as_deref(), Some("fill"))
                && (natural.is_none() || (w.is_some() && h.is_some()));
            let mut image = image
                .fit_to_exact_size(size)
                .maintain_aspect_ratio(maintain);
            if pixelated {
                image = image.texture_options(egui::TextureOptions::NEAREST);
            }
            if rot != 0.0 {
                image = image.rotate(rot, Vec2::splat(0.5));
            }
            if let Some(r) = image_radius(&node.style, size, inherit.size, cx) {
                image = image.corner_radius(r);
            }
            ui.add(image);
            (true, None)
        }
        "input" => input(ui, node, inherit, width, height, cx),
        "textarea" => text_input(ui, node, inherit, width, true),
        "select" => select(ui, node, inherit, width, cx),
        _ => (false, None),
    }
}

/// Whether an element wears one of TIDAL's CSS-module classes
/// (`_actionText_1d3b4c2`): TIDAL's own stylesheet styles it.
fn tidal_styled(node: &VNode) -> bool {
    attr(node, "class").is_some_and(|c| {
        c.split_whitespace().any(|w| {
            let Some(rest) = w.strip_prefix('_') else {
                return false;
            };
            let Some((name, hash)) = rest.rsplit_once('_') else {
                return false;
            };
            !name.is_empty()
                && name.chars().all(|ch| ch.is_ascii_alphanumeric())
                && (5..=7).contains(&hash.len())
                && hash.chars().all(|ch| ch.is_ascii_hexdigit())
        })
    })
}

/// The family a browser gives a `<button>` whose style names none
/// (Chromium's control font: Arial on Windows, else the system's face).
pub const BUTTON_FONT: &str = "Arial, system-ui";

/// An image's rounded corners: its `border-radius` (1 to 4 corners, lengths,
/// percentages, or CSS `var(...)`).
fn image_radius(style: &Style, size: Vec2, font: f32, cx: &Cx) -> Option<CornerRadius> {
    let raw = style.border_radius.as_deref()?;
    let resolved = css::resolve_vars_cow(raw, cx.vars);
    let radii = parse_corners_f32(&resolved, size.x, size.y, font, cx.viewport);
    let cr = corners_u8(radii);
    (cr != CornerRadius::ZERO).then_some(cr)
}

enum ImageSource {
    Uri(String),
    Bytes(String, Vec<u8>),
}

/// Where an `img`/`svg` element's picture comes from. SVG markup is drawn
/// by egui_extras' resvg loader; `currentColor` takes the text colour, and
/// TIDAL's sprite icons (`__luna-paint__`) the CSS `fill`, else the text
/// colour.
#[cfg(test)]
fn image_source(
    node: &VNode,
    color: Color32,
    fill: Option<Color32>,
    back: Color32,
) -> Option<ImageSource> {
    image_source_styled(node, color, fill, back, &SvgStyle::default())
}

fn image_source_styled(
    node: &VNode,
    color: Color32,
    fill: Option<Color32>,
    back: Color32,
    svg_style: &SvgStyle,
) -> Option<ImageSource> {
    let markup = node.markup.as_deref().or_else(|| attr(node, "src"))?;
    let mut markup: std::borrow::Cow<'_, str> = if markup.contains(PAINT) {
        sprite_paint(markup, fill.unwrap_or(color)).into()
    } else {
        markup.into()
    };
    if !svg_style.is_empty() && markup.trim_start().starts_with("<svg") {
        markup = apply_svg_css_attrs(&markup, color, svg_style).into();
    }
    if luminance(back) > 0.4 && markup.trim_start().starts_with('<') && !plugin_dom::drawing_page()
    {
        let resolved = if markup.contains("var(") {
            css::resolve_vars(&markup, &plugin_dom::vars())
        } else {
            markup.into_owned()
        };
        return source_of(&light_ink(&resolved, back), color);
    }
    source_of(&markup, color)
}

/// Whether an SVG opening tag already declares attribute `name=`.
fn has_svg_attr(open_tag: &str, name: &str) -> bool {
    let bytes = open_tag.as_bytes();
    let target = name.as_bytes();
    let mut i = 0;
    while i + target.len() < bytes.len() {
        if bytes[i..].starts_with(target) {
            let before_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'<';
            let mut after = i + target.len();
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            if before_ok && after < bytes.len() && bytes[after] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Injects CSS-inherited SVG presentation attributes (`fill`, `stroke`,
/// `stroke-width`, `stroke-linecap`, `stroke-linejoin`) onto the opening
/// `<svg ...>` tag when not already specified as attributes on `<svg>`.
fn apply_svg_css_attrs(markup: &str, color: Color32, style: &SvgStyle) -> String {
    let Some(svg_start) = markup.find("<svg") else {
        return markup.to_string();
    };
    let bytes = markup.as_bytes();
    let mut i = svg_start + 4;
    let mut quote: Option<u8> = None;
    let mut tag_end = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => {
                tag_end = Some(i);
                break;
            }
            None => {}
        }
        i += 1;
    }
    let Some(end) = tag_end else {
        return markup.to_string();
    };
    let insert_at = if end > svg_start && bytes[end - 1] == b'/' {
        end - 1
    } else {
        end
    };
    let open_tag = &markup[svg_start..insert_at];
    let mut attrs = String::new();
    let mut push_paint = |attr_name: &str, paint: SvgPaint| {
        if matches!(paint, SvgPaint::Unset) || has_svg_attr(open_tag, attr_name) {
            return;
        }
        match paint {
            SvgPaint::Unset => {}
            SvgPaint::None => {
                attrs.push_str(&format!(" {attr_name}=\"none\""));
            }
            SvgPaint::CurrentColor => {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                attrs.push_str(&format!(" {attr_name}=\"#{r:02x}{g:02x}{b:02x}\""));
                if a < 255 && !has_svg_attr(open_tag, &format!("{attr_name}-opacity")) {
                    attrs.push_str(&format!(
                        " {attr_name}-opacity=\"{:.3}\"",
                        f32::from(a) / 255.0
                    ));
                }
            }
            SvgPaint::Color(c) => {
                let [r, g, b, a] = c.to_srgba_unmultiplied();
                attrs.push_str(&format!(" {attr_name}=\"#{r:02x}{g:02x}{b:02x}\""));
                if a < 255 && !has_svg_attr(open_tag, &format!("{attr_name}-opacity")) {
                    attrs.push_str(&format!(
                        " {attr_name}-opacity=\"{:.3}\"",
                        f32::from(a) / 255.0
                    ));
                }
            }
        }
    };
    push_paint("fill", style.fill);
    push_paint("stroke", style.stroke);
    if let Some(w) = style.stroke_width
        && !has_svg_attr(open_tag, "stroke-width")
    {
        attrs.push_str(&format!(" stroke-width=\"{w}\""));
    }
    if let Some(cap) = style.stroke_linecap
        && !has_svg_attr(open_tag, "stroke-linecap")
    {
        attrs.push_str(&format!(" stroke-linecap=\"{cap}\""));
    }
    if let Some(join) = style.stroke_linejoin
        && !has_svg_attr(open_tag, "stroke-linejoin")
    {
        attrs.push_str(&format!(" stroke-linejoin=\"{join}\""));
    }
    if attrs.is_empty() {
        return markup.to_string();
    }
    let mut out = String::with_capacity(markup.len() + attrs.len());
    out.push_str(&markup[..insert_at]);
    out.push_str(&attrs);
    out.push_str(&markup[insert_at..]);
    out
}

/// SVG paints a plugin chose for TIDAL's dark window (star-ratings' 28 %
/// white empty stars, OneClickLyrics' white icon) on a light backdrop:
/// each `fill`/`stroke` colour that would not read there takes the dark ink
/// [`readable`] gives plugin text, with its own opacity. Only on a light
/// backdrop: in Dark the plugin's colours are drawn as in TIDAL.
fn light_ink(svg: &str, back: Color32) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    loop {
        // The next `fill=`/`stroke=` attribute or `fill:`/`stroke:` style.
        let next = ["fill=", "stroke=", "fill:", "stroke:"]
            .iter()
            .filter_map(|p| rest.find(p).map(|at| (at, p.len())))
            .filter(|(at, _)| {
                // Not the tail of another name (`stop-fill`, `-webkit-...`).
                rest[..*at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-'))
            })
            .min_by_key(|(at, _)| *at);
        let Some((at, len)) = next else {
            out.push_str(rest);
            return out;
        };
        let (head, tail) = rest.split_at(at + len);
        out.push_str(head);
        let quote = tail.chars().next().filter(|c| *c == '"' || *c == '\'');
        let body = if quote.is_some() { &tail[1..] } else { tail };
        let end = body
            .find(|c: char| match quote {
                Some(q) => c == q,
                None => c == ';' || c == '"' || c == '\'',
            })
            .unwrap_or(body.len());
        let value = &body[..end];
        if let Some(q) = quote {
            out.push(q);
        }
        match css::color(value.trim()) {
            Some(c) if c.a() > 0 && readable(c, back) != c => {
                let [r, g, b, a] = readable(c, back).to_srgba_unmultiplied();
                out.push_str(&format!("rgba({r},{g},{b},{:.3})", f32::from(a) / 255.0));
            }
            _ => out.push_str(value),
        }
        rest = &body[end..];
    }
}

/// What the DOM shim writes for the paint of a TIDAL sprite icon.
const PAINT: &str = "__luna-paint__";

/// `fill="__luna-paint__"` / `stroke="__luna-paint__"` as `paint`, its
/// alpha as the matching opacity (resvg reads no alpha in a colour).
fn sprite_paint(markup: &str, paint: Color32) -> String {
    let [r, g, b, a] = paint.to_srgba_unmultiplied();
    let mut out = markup.to_string();
    for attr in ["fill", "stroke"] {
        out = out.replace(
            &format!("{attr}=\"{PAINT}\""),
            &format!(
                "{attr}=\"#{r:02x}{g:02x}{b:02x}\" {attr}-opacity=\"{:.3}\"",
                f32::from(a) / 255.0
            ),
        );
    }
    out
}

/// An image from SVG markup, a data: URL or an http(s) URL.
fn source_of(markup: &str, color: Color32) -> Option<ImageSource> {
    let markup = markup.trim();
    if markup.starts_with('<') {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        // `currentColor` keeps the colour's alpha (AltPlay's icon in its
        // 55 % white link).
        let current = if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r},{g},{b},{:.3})", f32::from(a) / 255.0)
        };
        let svg = replace_ascii_icase(markup, "currentcolor", &current);
        // `fill="var(--star-off, ...)"` (star-ratings): the SVG renderer
        // knows no CSS variables.
        let svg = if svg.contains("var(") {
            css::resolve_vars(&svg, &plugin_dom::vars())
        } else {
            svg
        };
        let svg = svg_local_only(&svg);
        let svg = sanitize_svg_transforms(&svg);
        let svg = sanitize_svg_zero_rects(&svg);
        let svg = if svg.contains("xmlns=") {
            svg.into_owned()
        } else {
            svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1)
        };
        let uri = format!("bytes://luna-svg-{:016x}.svg", hash(&svg));
        return Some(ImageSource::Bytes(uri, svg.into_bytes()));
    }
    if let Some(data) = markup.strip_prefix("data:") {
        let (meta, payload) = data.split_once(',')?;
        let bytes = if meta.ends_with(";base64") {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD
                .decode(payload.trim())
                .ok()?
        } else {
            percent_decode(payload).into_bytes()
        };
        let ext = if meta.contains("svg") {
            "svg"
        } else if meta.contains("png") {
            "png"
        } else if meta.contains("webp") {
            "webp"
        } else if meta.contains("gif") {
            "gif"
        } else {
            "jpg"
        };
        let uri = format!("bytes://luna-img-{:016x}.{ext}", hash(payload));
        return Some(ImageSource::Bytes(uri, bytes));
    }
    if css::safe_uri(markup) && !css::starts_with_ignore_ascii_case(markup, "data:") {
        return Some(ImageSource::Uri(markup.to_string()));
    }
    None
}

fn replace_ascii_icase(haystack: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(haystack.len());
    let mut rest = haystack;
    while let Some(pos) = css::find_ignore_ascii_case(rest, needle) {
        out.push_str(&rest[..pos]);
        out.push_str(replacement);
        rest = &rest[pos + needle.len()..];
    }
    out.push_str(rest);
    out
}

/// SVG markup without references the renderer would load from disk or the
/// network (`<image href="file:///...">`, `\\host\share`): only
/// in-document (`#id`) and `data:` references stay.
fn svg_local_only(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find("href=") {
        let (head, tail) = rest.split_at(at + 5);
        out.push_str(head);
        let Some(q) = tail.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            rest = tail;
            continue;
        };
        let body = &tail[1..];
        let end = body.find(q).unwrap_or(body.len());
        let value = &body[..end];
        let keep =
            value.starts_with('#') || css::starts_with_ignore_ascii_case(value.trim(), "data:");
        out.push(q);
        out.push_str(if keep { value } else { "#" });
        rest = &body[end..];
    }
    out.push_str(rest);
    out
}

/// Omit `<rect ...>` elements with a zero `width` or `height` attribute
/// (`width="0"`, `width="0px"`): valid invisible SVG 2 shapes (for example empty
/// `<clipPath>` rating/progress masks) that `usvg` skips with a warning.
fn sanitize_svg_zero_rects(svg: &str) -> std::borrow::Cow<'_, str> {
    if !svg.contains("<rect") {
        return std::borrow::Cow::Borrowed(svg);
    }
    let is_zero_dim = |attrs: &str, name: &str| -> bool {
        let mut rest = attrs;
        while let Some(at) = rest.find(name) {
            let prev_ok = at == 0
                || rest.as_bytes()[at - 1].is_ascii_whitespace()
                || rest.as_bytes()[at - 1] == b'<';
            let after = &rest[at + name.len()..];
            if prev_ok && let Some(after_eq) = after.trim_start().strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                if let Some(q) = after_eq.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    let body = &after_eq[1..];
                    if let Some(end) = body.find(q) {
                        let raw = body[..end].trim();
                        let num = raw
                            .strip_suffix("px")
                            .or_else(|| raw.strip_suffix('%'))
                            .unwrap_or(raw)
                            .trim();
                        if num.parse::<f32>().is_ok_and(|v| v <= 0.0) {
                            return true;
                        }
                    }
                }
            }
            rest = after;
        }
        false
    };
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    let mut changed = false;
    while let Some(at) = rest.find("<rect") {
        let after_tag = &rest[at + 5..];
        let next_ok = after_tag
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '/' || c == '>');
        if !next_ok {
            out.push_str(&rest[..at + 5]);
            rest = after_tag;
            continue;
        }
        let Some(gt) = after_tag.find('>') else {
            break;
        };
        let tag_body = &after_tag[..gt];
        let self_closing = tag_body.trim_end().ends_with('/');
        let elem_end = if self_closing {
            at + 5 + gt + 1
        } else if let Some(close) = after_tag[gt + 1..].find("</rect>") {
            at + 5 + gt + 1 + close + 7
        } else {
            at + 5 + gt + 1
        };
        if is_zero_dim(tag_body, "width") || is_zero_dim(tag_body, "height") {
            out.push_str(&rest[..at]);
            changed = true;
        } else {
            out.push_str(&rest[..elem_end]);
        }
        rest = &rest[elem_end..];
    }
    if !changed {
        return std::borrow::Cow::Borrowed(svg);
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Normalize CSS units and 1D shorthands inside SVG `transform="..."`
/// attributes and inner inline `style="...transform: ..."` declarations
/// (`rotate(180deg)`, `rotate(0.5turn)`, `translate(4px, 2px)`, `translateX(8px)`,
/// `scaleX(-1)`) into SVG 1.1 syntax that `usvg` parses cleanly without warnings.
/// CSS `transform:` on the root `<svg>` tag's `style="..."` is stripped because
/// `leaf()` already applies the element's CSS `transform` around its box centre
/// (otherwise `usvg` would rotate around `(0, 0)` out of the `viewBox` or
/// double-rotate the icon).
fn sanitize_svg_transforms(svg: &str) -> std::borrow::Cow<'_, str> {
    if !svg.contains("transform=") && !svg.contains("transform:") {
        return std::borrow::Cow::Borrowed(svg);
    }
    let rewrite_attr =
        |input: &str, needle: &str, f: &dyn Fn(&str, bool) -> String| -> Option<String> {
            if !input.contains(needle) {
                return None;
            }
            let root_svg_end = input
                .find("<svg")
                .and_then(|s| input[s..].find('>').map(|e| s + e + 1))
                .unwrap_or(0);
            let mut out = String::with_capacity(input.len());
            let mut offset = 0usize;
            let mut changed = false;
            while let Some(rel) = input[offset..].find(needle) {
                let at = offset + rel;
                let in_root_svg = at < root_svg_end;
                let after_needle = at + needle.len();
                out.push_str(&input[offset..after_needle]);
                let tail = &input[after_needle..];
                let Some(q) = tail.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                    offset = after_needle;
                    continue;
                };
                let body = &tail[1..];
                let end = body.find(q).unwrap_or(body.len());
                let value = &body[..end];
                let fixed = f(value, in_root_svg);
                if fixed != value {
                    changed = true;
                }
                out.push(q);
                out.push_str(&fixed);
                offset = after_needle + 1 + end;
            }
            if !changed {
                return None;
            }
            out.push_str(&input[offset..]);
            Some(out)
        };
    let normalize_style = |style_val: &str, in_root_svg: bool| -> String {
        if !style_val.contains("transform") {
            return style_val.to_string();
        }
        let mut kept: Vec<String> = Vec::new();
        for decl in style_val.split(';') {
            if let Some((prop, val)) = decl.split_once(':')
                && prop.trim().eq_ignore_ascii_case("transform")
            {
                if in_root_svg {
                    continue;
                }
                let lead_ws_len = val.len() - val.trim_start().len();
                kept.push(format!(
                    "{prop}:{}{}",
                    &val[..lead_ws_len],
                    normalize_svg_transform_value(val.trim())
                ));
            } else if !decl.trim().is_empty() {
                kept.push(decl.to_string());
            }
        }
        kept.join(";")
    };
    let mut current = std::borrow::Cow::Borrowed(svg);
    if let Some(updated) = rewrite_attr(&current, "transform=", &|v, _| {
        normalize_svg_transform_value(v)
    }) {
        current = std::borrow::Cow::Owned(updated);
    }
    if let Some(updated) = rewrite_attr(&current, "style=", &normalize_style) {
        current = std::borrow::Cow::Owned(updated);
    }
    current
}

fn normalize_svg_transform_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    let bytes = value.as_bytes();
    while i < bytes.len() {
        let Some(open_rel) = value[i..].find('(') else {
            out.push_str(&value[i..]);
            break;
        };
        let open = i + open_rel;
        let Some(close_rel) = value[open + 1..].find(')') else {
            out.push_str(&value[i..]);
            break;
        };
        let close = open + 1 + close_rel;
        let prefix = &value[i..open];
        let name_start = prefix
            .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .map_or(0, |p| p + 1);
        let (lead, name) = prefix.split_at(name_start);
        let args = &value[open + 1..close];
        out.push_str(lead);
        let lower = name.to_ascii_lowercase();
        let clean_num = |tok: &str, is_angle: bool| -> String {
            let t = tok.trim();
            if is_angle {
                if let Some(d) = css::strip_suffix_ignore_ascii_case(t, "deg") {
                    return d.trim().to_string();
                }
                if let Some(turn) = css::strip_suffix_ignore_ascii_case(t, "turn")
                    && let Ok(v) = turn.trim().parse::<f32>()
                {
                    return format!("{}", v * 360.0);
                }
                if let Some(rad) = css::strip_suffix_ignore_ascii_case(t, "rad")
                    && let Ok(v) = rad.trim().parse::<f32>()
                {
                    return format!("{}", v.to_degrees());
                }
                if let Some(grad) = css::strip_suffix_ignore_ascii_case(t, "grad")
                    && let Ok(v) = grad.trim().parse::<f32>()
                {
                    return format!("{}", v * 0.9);
                }
            } else if let Some(px) = css::strip_suffix_ignore_ascii_case(t, "px") {
                return px.trim().to_string();
            }
            t.to_string()
        };
        fn split_args(a: &str) -> Vec<&str> {
            a.split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|s| !s.is_empty())
                .collect()
        }
        match lower.as_str() {
            "rotate" | "skewx" | "skewy" => {
                let parts = split_args(args);
                out.push_str(name);
                out.push('(');
                for (k, p) in parts.iter().enumerate() {
                    if k > 0 {
                        out.push(' ');
                    }
                    out.push_str(&clean_num(p, k == 0));
                }
                out.push(')');
            }
            "translate" => {
                let parts = split_args(args);
                out.push_str(name);
                out.push('(');
                for (k, p) in parts.iter().enumerate() {
                    if k > 0 {
                        out.push(' ');
                    }
                    out.push_str(&clean_num(p, false));
                }
                out.push(')');
            }
            "translatex" => {
                let x = split_args(args)
                    .first()
                    .map_or_else(|| "0".to_string(), |p| clean_num(p, false));
                out.push_str("translate(");
                out.push_str(&x);
                out.push_str(" 0)");
            }
            "translatey" => {
                let y = split_args(args)
                    .first()
                    .map_or_else(|| "0".to_string(), |p| clean_num(p, false));
                out.push_str("translate(0 ");
                out.push_str(&y);
                out.push(')');
            }
            "scalex" => {
                let x = split_args(args)
                    .first()
                    .map_or_else(|| "1".to_string(), |p| clean_num(p, false));
                out.push_str("scale(");
                out.push_str(&x);
                out.push_str(" 1)");
            }
            "scaley" => {
                let y = split_args(args)
                    .first()
                    .map_or_else(|| "1".to_string(), |p| clean_num(p, false));
                out.push_str("scale(1 ");
                out.push_str(&y);
                out.push(')');
            }
            _ => {
                out.push_str(name);
                out.push('(');
                out.push_str(args);
                out.push(')');
            }
        }
        i = close + 1;
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(h) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(h);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn input(
    ui: &mut egui::Ui,
    node: &VNode,
    inherit: Inherit,
    width: Option<f32>,
    height: Option<f32>,
    cx: &Cx,
) -> (bool, Option<egui::Response>) {
    let disabled = attr(node, "disabled").is_some();
    let kind = attr(node, "type").unwrap_or("text").to_ascii_lowercase();
    match kind.as_str() {
        "range" => {
            let num = |name: &str, d: f64| {
                attr(node, name)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(d)
            };
            let (min, max, step) = (num("min", 0.0), num("max", 100.0), num("step", 1.0));
            let id = egui::Id::new(("luna-range", node.id));
            let shown = node
                .value
                .as_deref()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(min);
            let mut value = if disabled {
                shown
            } else {
                ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(shown)
            };
            let response = if node.track.is_some() || node.thumb.is_some() {
                let size = vec2(width.unwrap_or(129.0), height.unwrap_or(16.0));
                ui.add_enabled_ui(!disabled, |ui| {
                    styled_range(
                        ui,
                        node,
                        size,
                        cx,
                        inherit.back,
                        [min, max, step],
                        &mut value,
                    )
                })
                .inner
            } else {
                ui.spacing_mut().slider_width = width.unwrap_or(86.0);
                ui.add_enabled(
                    !disabled,
                    egui::Slider::new(&mut value, min..=max)
                        .step_by(step.max(1e-6))
                        .show_value(false),
                )
            };
            if !disabled {
                if response.changed() {
                    ui.data_mut(|d| d.insert_temp(id, value));
                    plugin_dom::send(
                        DomTarget::Node(node.id),
                        "input",
                        json!({ "value": value.to_string() }),
                    );
                }
                if response.drag_stopped() || (response.changed() && !response.dragged()) {
                    plugin_dom::send(
                        DomTarget::Node(node.id),
                        "change",
                        json!({ "value": value.to_string() }),
                    );
                }
                if !response.dragged() {
                    ui.data_mut(|d| d.remove::<f64>(id));
                }
            } else {
                ui.data_mut(|d| d.remove::<f64>(id));
            }
            (true, Some(response))
        }
        "checkbox" | "radio" => {
            let shown = node
                .value
                .as_deref()
                .is_some_and(|v| v == "true" || v == "checked" || v == "on");
            // The box shows the click at once and holds it until the
            // plugins' document reports it (or a second goes by).
            let id = egui::Id::new(("luna-check", node.id));
            let now = ui.input(|i| i.time);
            let mut checked = if disabled {
                ui.data_mut(|d| d.remove::<(bool, f64)>(id));
                shown
            } else {
                let pending: Option<(bool, f64)> = ui.data(|d| d.get_temp(id));
                match pending {
                    Some((want, at)) if want != shown && now - at < 1.0 => want,
                    Some(_) => {
                        ui.data_mut(|d| d.remove::<(bool, f64)>(id));
                        shown
                    }
                    None => shown,
                }
            };
            let label = attr(node, "aria-label").unwrap_or("");
            // Chromium's form controls on a dark page: a grey box with a
            // light border (egui's own widget colours vanish on a dark card).
            // A checkbox is a square with slightly rounded corners, a radio
            // button a circle.
            let corner = CornerRadius::same(if kind == "radio" { 255 } else { 2 });
            let light_bg = luminance(inherit.back) > 0.4;
            let response = ui
                .scope(|ui| {
                    let w = &mut ui.visuals_mut().widgets;
                    if light_bg {
                        for (s, fill, border) in [
                            (&mut w.inactive, 0xf2, 0x76),
                            (&mut w.hovered, 0xe5, 0x4f),
                            (&mut w.active, 0xd4, 0x33),
                        ] {
                            s.bg_fill = Color32::from_gray(fill);
                            s.bg_stroke = Stroke::new(1.0, Color32::from_gray(border));
                            s.fg_stroke.color = Color32::from_rgb(0x18, 0x18, 0x1b);
                            s.corner_radius = corner;
                        }
                    } else {
                        for (s, border) in [
                            (&mut w.inactive, 0x85),
                            (&mut w.hovered, 0xac),
                            (&mut w.active, 0xc4),
                        ] {
                            s.bg_fill = Color32::from_rgb(0x3b, 0x3b, 0x3b);
                            s.bg_stroke = Stroke::new(1.0, Color32::from_gray(border));
                            s.fg_stroke.color = Color32::WHITE;
                            s.corner_radius = corner;
                        }
                    }
                    if kind == "radio" {
                        ui.add_enabled(!disabled, egui::RadioButton::new(checked, label))
                    } else {
                        ui.add_enabled(!disabled, egui::Checkbox::new(&mut checked, label))
                    }
                })
                .inner;
            if !disabled {
                let activated = if kind == "radio" {
                    response.clicked()
                } else {
                    response.changed()
                };
                if activated {
                    // The document toggles it on the click, as a browser does,
                    // and reports `input` and `change` to the plugin.
                    if kind == "radio" {
                        if !checked {
                            ui.data_mut(|d| d.insert_temp(id, (true, now)));
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(1100));
                        }
                    } else {
                        ui.data_mut(|d| d.insert_temp(id, (checked, now)));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(1100));
                    }
                    plugin_dom::send(DomTarget::Node(node.id), "click", json!({}));
                }
            }
            (true, Some(response))
        }
        "color" => {
            let cur = node
                .value
                .as_deref()
                .and_then(css::color)
                .unwrap_or(Color32::BLACK);
            let mut rgb = [cur.r(), cur.g(), cur.b()];
            let response = ui
                .add_enabled_ui(!disabled, |ui| {
                    egui::color_picker::color_edit_button_srgb(ui, &mut rgb)
                })
                .inner;
            if !disabled && response.changed() {
                let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                let data = json!({ "value": hex });
                plugin_dom::send(DomTarget::Node(node.id), "input", data.clone());
                plugin_dom::send(DomTarget::Node(node.id), "change", data);
            }
            (true, Some(response))
        }
        "file" => {
            let chosen = node
                .value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| {
                    v.rsplit(['\\', '/'])
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(v)
                });
            let label = chosen.unwrap_or(if attr(node, "multiple").is_some() {
                "Choose files…"
            } else {
                "Choose file…"
            });
            let response = ui.add_enabled(!disabled, egui::Button::new(label));
            (true, Some(response))
        }
        "button" | "submit" | "reset" => {
            let label = node
                .value
                .as_deref()
                .filter(|v| !v.is_empty())
                .or_else(|| attr(node, "value").filter(|v| !v.is_empty()))
                .unwrap_or(match kind.as_str() {
                    "submit" => "Submit",
                    "reset" => "Reset",
                    _ => "",
                });
            let response = ui.add_enabled(!disabled, egui::Button::new(label));
            (true, Some(response))
        }
        "hidden" => (false, None),
        _ => text_input(ui, node, inherit, width, false),
    }
}

/// A range input whose track or thumb a plugin styled
/// (`::-webkit-slider-runnable-track`, `::-webkit-slider-thumb`), drawn as
/// Chromium draws it: the track across the input's width, centred in its
/// height, painted with its background (a hard-stop gradient is the filled
/// part); the thumb travels inside the track, its top at the track's top
/// moved by its `margin-top`. A part no rule styles keeps Chromium's look (a
/// 4-point track, a 16-point round thumb).
fn styled_range(
    ui: &mut egui::Ui,
    node: &VNode,
    size: Vec2,
    cx: &Cx,
    back: Color32,
    [min, max, step]: [f64; 3],
    value: &mut f64,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(size, sense);
    let font = 14.0;
    let empty = Style::default();
    let track = node.track.as_deref().unwrap_or(&empty);
    let thumb = node.thumb.as_deref();
    let track_h = cx.len(&track.height, font, rect.height()).unwrap_or(4.0);
    let (thumb_w, thumb_h) = match thumb {
        Some(t) => (
            cx.len(&t.width, font, rect.width()).unwrap_or(16.0),
            cx.len(&t.height, font, rect.height()).unwrap_or(16.0),
        ),
        None => (16.0, 16.0),
    };
    let track_rect = Rect::from_center_size(rect.center(), vec2(rect.width(), track_h));
    let span = (max - min).max(1e-9);
    if enabled
        && let Some(pos) = response.interact_pointer_pos()
        && (response.is_pointer_button_down_on() || response.clicked())
    {
        let room = (rect.width() - thumb_w).max(1.0);
        let t = ((pos.x - rect.left() - thumb_w / 2.0) / room).clamp(0.0, 1.0) as f64;
        let step = step.max(1e-6);
        let next = (min + ((t * span) / step).round() * step).clamp(min, max);
        if (next - *value).abs() > f64::EPSILON {
            *value = next;
            response.mark_changed();
        }
    }
    let corners = |s: &Style, w: f32, h: f32| {
        s.border_radius
            .as_deref()
            .map(|r| {
                let resolved = css::resolve_vars_cow(r, cx.vars);
                corners_u8(parse_corners_f32(&resolved, w, h, font, cx.viewport))
            })
            .unwrap_or(CornerRadius::ZERO)
    };
    let painter = ui.painter();
    let fill = |s: &Style| -> (Option<super::theme_gradient::Angled>, Option<Color32>) {
        let image = s
            .background_image
            .as_deref()
            .map(|v| css::resolve_vars_cow(v, cx.vars));
        // Colours that would not read over the bar (HorizontalVolumeSlider's
        // white in Light) take dark ink, as plugin text does.
        let gradient = image
            .as_deref()
            .and_then(super::theme_gradient::parse)
            .map(|mut g| {
                for stop in &mut g.stops {
                    stop.1 = readable(stop.1, back);
                }
                g
            });
        let flat = cx
            .color(&s.background_color)
            .or_else(|| image.as_deref().and_then(css::first_color_in))
            .map(|c| readable(c, back));
        (gradient, flat)
    };
    match fill(track) {
        (Some(g), _) => {
            let c = corners(track, track_rect.width(), track_rect.height());
            super::theme_gradient::paint(painter, track_rect, Some(c), &g, g.angle, [0.0, 0.0]);
        }
        (None, Some(flat)) => {
            painter.rect_filled(
                track_rect,
                corners(track, track_rect.width(), track_rect.height()),
                flat,
            );
        }
        // Chromium's own track: grey, the part up to the thumb in its accent.
        (None, None) if node.track.is_none() => {
            painter.rect_filled(track_rect, CornerRadius::same(2), Color32::from_gray(0x80));
        }
        (None, None) => {}
    }
    let t = ((*value - min) / span).clamp(0.0, 1.0) as f32;
    let left = rect.left() + (rect.width() - thumb_w) * t;
    let top = match thumb {
        // An unstyled thumb is centred on the track; a styled one starts at
        // the track's top, moved by its margin.
        Some(s) => track_rect.top() + cx.len(&s.margin_top, font, rect.width()).unwrap_or(0.0),
        None => rect.center().y - thumb_h / 2.0,
    };
    let thumb_rect = Rect::from_min_size(Pos2::new(left, top), vec2(thumb_w, thumb_h));
    match thumb {
        Some(s) => {
            if let (_, Some(c)) = fill(s) {
                painter.rect_filled(thumb_rect, corners(s, thumb_w, thumb_h), c);
            }
        }
        None => {
            let thumb_color = if luminance(back) > 0.4 {
                Color32::from_rgb(0x28, 0x28, 0x28)
            } else {
                Color32::WHITE
            };
            painter.circle_filled(thumb_rect.center(), thumb_w / 2.0, thumb_color);
        }
    }
    response
}

/// A `border` value that draws no border (`none`, `0`, `0px solid`,
/// `hidden`).
fn borderless(value: &str) -> bool {
    let words = css::words(value.trim());
    words.iter().any(|w| matches!(*w, "none" | "hidden"))
        || words
            .first()
            .and_then(|w| w.trim_end_matches("px").parse::<f32>().ok())
            .is_some_and(|w| w <= 0.0)
}

/// Event types a listener may cancel before a text field acts on a key.
const KEY_CANCELLERS: [&str; 7] = [
    "keydown",
    "keypress",
    "beforeinput",
    "textInput",
    "paste",
    "cut",
    "copy",
];

/// What a focused plugin text field hears of this frame's keys, as Chromium
/// sends them: each key's `keydown`, then for a character its `keypress`,
/// for a clipboard shortcut its `paste`, `cut` or `copy`, then for an edit
/// its `beforeinput` (and `textInput`), all before the field acts on the
/// key (one `keystroke` event, `dom.js` `keystroke`). A key a listener
/// cancelled is taken out of the frame's input, so the field leaves it.
/// One edit goes per frame: the keys after it wait for the next frame, so
/// each edit's `input` follows its own keys. Modifier keys send their own
/// `keydown` and `keyup` when they go down and up. Returns the edit made
/// (its `inputType` and `data`) and the `keyup`s, which go after the
/// field's `input`. Escape in a search field is the edit `""`: the field
/// clears its text, as Chromium's does.
fn field_keys(
    ui: &egui::Ui,
    node: &VNode,
    multiline: bool,
    readonly: bool,
) -> (
    Option<(&'static str, Option<String>)>,
    Vec<serde_json::Value>,
) {
    use egui::{Event, Key};
    let ctx = ui.ctx();
    let later_id = egui::Id::new(("luna-keys-later", node.id));
    let mods_id = egui::Id::new(("luna-keys-mods", node.id));
    if let Some(later) = ui.data_mut(|d| d.remove_temp::<Vec<Event>>(later_id)) {
        ctx.input_mut(|i| {
            let now = std::mem::take(&mut i.events);
            i.events = later;
            i.events.extend(now);
        });
    }
    let target = DomTarget::Node(node.id);
    let search = !multiline && attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("search"));
    // Of what is typed or pasted a number field takes a number's characters
    // only, as in Chromium: another one, slipped in, would leave the script
    // with no number at all.
    let number = !multiline && attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("number"));
    let taken = |t: &str| -> String {
        t.chars()
            .filter(|c| !number || "0123456789.eE+-".contains(*c))
            .collect()
    };
    let listened = KEY_CANCELLERS
        .iter()
        .any(|k| node.listens.iter().any(|l| l == k) || plugin_dom::listens("", k));
    let stroke = |data: serde_json::Value| {
        if listened {
            plugin_dom::send_key_verdict(target.clone(), data)
        } else {
            plugin_dom::send(target.clone(), "keystroke", data);
            false
        }
    };
    let fields = |key: &str, code: &str, repeat: bool, m: egui::Modifiers| {
        json!({
            "key": key, "code": code, "repeat": repeat,
            "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt, "metaKey": m.mac_cmd,
        })
    };
    let mut ups = Vec::new();
    // Modifier keys: Chromium's `keydown` when one goes down (before the
    // keys pressed with it), `keyup` when it comes up.
    let (was, now) = (
        ui.data(|d| d.get_temp::<egui::Modifiers>(mods_id))
            .unwrap_or_default(),
        ui.input(|i| i.modifiers),
    );
    ui.data_mut(|d| d.insert_temp(mods_id, now));
    for (name, code, a, b) in [
        ("Shift", "ShiftLeft", was.shift, now.shift),
        ("Control", "ControlLeft", was.ctrl, now.ctrl),
        ("Alt", "AltLeft", was.alt, now.alt),
        ("Meta", "MetaLeft", was.mac_cmd, now.mac_cmd),
    ] {
        let mut data = fields(name, code, false, now);
        data["location"] = json!(1);
        if b && !a {
            plugin_dom::send(target.clone(), "keystroke", data);
        } else if a && !b {
            ups.push(data);
        }
    }
    let events = ui.input(|i| i.events.clone());
    let mut keep = Vec::with_capacity(events.len());
    let mut later = Vec::new();
    let mut edited: Option<(&'static str, Option<String>)> = None;
    let mut i = 0;
    while i < events.len() {
        let event = &events[i];
        let keyish = matches!(
            event,
            Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Copy
        );
        if !keyish {
            keep.push(event.clone());
            i += 1;
            continue;
        }
        if edited.is_some() {
            later.push(event.clone());
            i += 1;
            continue;
        }
        match event {
            Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } => {
                let text = match events.get(i + 1) {
                    Some(Event::Text(t)) => Some(t.clone()),
                    _ => None,
                };
                let editing_key = matches!(key, Key::Backspace | Key::Delete | Key::Enter)
                    || (modifiers.command && matches!(key, Key::Z | Key::Y))
                    || text.is_some();
                let input_type = if readonly {
                    None
                } else {
                    match key {
                        Key::Backspace if modifiers.ctrl => Some("deleteWordBackward"),
                        Key::Backspace => Some("deleteContentBackward"),
                        Key::Delete if modifiers.ctrl => Some("deleteWordForward"),
                        Key::Delete => Some("deleteContentForward"),
                        Key::Enter => Some("insertLineBreak"),
                        Key::Z if modifiers.command && modifiers.shift => Some("historyRedo"),
                        Key::Z | Key::Y if modifiers.command => Some(if *key == Key::Z {
                            "historyUndo"
                        } else {
                            "historyRedo"
                        }),
                        _ if text.is_some() => Some("insertText"),
                        _ => None,
                    }
                };
                let (dom, code) = plugin_dom::dom_key(*key, modifiers.shift);
                // A character key's `key` is the character it types.
                let shown = text.clone().filter(|t| t.chars().count() == 1);
                let mut data = fields(shown.as_deref().unwrap_or(&dom), &code, *repeat, *modifiers);
                if let Some(t) = &text {
                    data["text"] = json!(t);
                }
                if let Some(t) = input_type {
                    data["inputType"] = json!(t);
                }
                let cancelled = stroke(data);
                if !cancelled {
                    if readonly {
                        if !editing_key {
                            keep.push(event.clone());
                        }
                    } else {
                        // Enter leaves a one-line field focused, as in Chromium
                        // (egui's would give the focus up).
                        if multiline || *key != Key::Enter {
                            keep.push(event.clone());
                        }
                        if let Some(t) = &text {
                            keep.push(Event::Text(taken(t)));
                        }
                        if let Some(t) = input_type {
                            edited = Some((t, text.clone()));
                        } else if search && *key == Key::Escape && !modifiers.any() {
                            edited = Some(("", None));
                        }
                    }
                }
                i += if text.is_some() { 2 } else { 1 };
            }
            Event::Key {
                key,
                pressed: false,
                modifiers,
                ..
            } => {
                let (dom, code) = plugin_dom::dom_key(*key, modifiers.shift);
                ups.push(fields(&dom, &code, false, *modifiers));
                keep.push(event.clone());
                i += 1;
            }
            Event::Text(t) => {
                // Text without a key (an input method's): no key events.
                if !readonly && !stroke(json!({ "text": t, "inputType": "insertText" })) {
                    keep.push(Event::Text(taken(t)));
                    edited = Some(("insertText", Some(t.clone())));
                }
                i += 1;
            }
            Event::Paste(_) | Event::Cut | Event::Copy => {
                let is_copy = matches!(event, Event::Copy);
                let (key, clipboard, input_type, text) = match event {
                    Event::Paste(t) => (
                        "v",
                        "paste",
                        (!readonly).then_some("insertFromPaste"),
                        Some(t.clone()),
                    ),
                    Event::Cut => ("x", "cut", (!readonly).then_some("deleteByCut"), None),
                    _ => ("c", "copy", None, None),
                };
                let m = ui.input(|i| i.modifiers);
                let code = format!("Key{}", key.to_ascii_uppercase());
                let mut data = fields(key, &code, false, m);
                data["clipboard"] = json!(clipboard);
                if let Some(t) = &text {
                    data["text"] = json!(t);
                }
                if let Some(t) = input_type {
                    data["inputType"] = json!(t);
                }
                if !stroke(data) && (!readonly || is_copy) {
                    keep.push(match event {
                        Event::Paste(t) => Event::Paste(taken(t)),
                        _ => event.clone(),
                    });
                    if let Some(t) = input_type {
                        edited = Some((t, text));
                    }
                }
                i += 1;
            }
            _ => {
                keep.push(event.clone());
                i += 1;
            }
        }
    }
    if !later.is_empty() {
        ui.data_mut(|d| d.insert_temp(later_id, later));
        ctx.request_repaint();
    }
    ctx.input_mut(|i| i.events = keep);
    (edited, ups)
}

/// How long after the user moved a field's focus an overlay that still
/// marks the focus the other way is taken as one built before the page
/// heard of it (an overlay round trip is about 33 ms; this leaves room for
/// a busy page).
const USER_FOCUS_GRACE: f64 = 0.5;

fn text_input(
    ui: &mut egui::Ui,
    node: &VNode,
    inherit: Inherit,
    width: Option<f32>,
    multiline: bool,
) -> (bool, Option<egui::Response>) {
    let field = egui::Id::new(("luna-field", node.id));
    let disabled = attr(node, "disabled").is_some();
    let readonly = !disabled && attr(node, "readonly").is_some();
    // A script's `focus()` gives the field the keyboard and its `blur()`
    // takes it away (the overlay marks the page's focused element).
    let marked = egui::Id::new(("luna-focused", node.id));
    // What the user did to the field's focus last, and when. An overlay
    // built before the page heard of it still marks the focus as it was
    // (a click, then Tab within one round trip): that stale mark must not
    // pull the focus back. The page's answer to the user's change, or a
    // script's change after it, is taken as before.
    let by_user = egui::Id::new(("luna-user-focus", node.id));
    // A change the mark itself made (a script's `focus()` or `blur()`) is
    // not the user's.
    let by_script = egui::Id::new(("luna-script-focus", node.id));
    let now = ui.input(|i| i.time);
    let told = egui::Id::new(("luna-told-focus", node.id));
    if disabled {
        if ui.memory(|m| m.has_focus(field)) {
            ui.memory_mut(|m| m.surrender_focus(field));
        }
        ui.data_mut(|d| {
            d.remove::<bool>(marked);
            d.remove::<bool>(told);
        });
        typing::forget(ui, field);
    } else {
        let stale = ui
            .data(|d| d.get_temp::<(f64, bool)>(by_user))
            .is_some_and(|(at, told)| now - at < USER_FOCUS_GRACE && told != node.focused);
        if !stale && ui.data(|d| d.get_temp::<bool>(marked)).unwrap_or(false) != node.focused {
            ui.data_mut(|d| d.insert_temp(marked, node.focused));
            let has = ui.memory(|m| m.has_focus(field));
            if node.focused {
                if !has {
                    ui.data_mut(|d| d.insert_temp(by_script, true));
                }
                ui.memory_mut(|m| m.request_focus(field));
            } else if has {
                ui.data_mut(|d| d.insert_temp(by_script, false));
                ui.memory_mut(|m| m.surrender_focus(field));
            }
        }
    }
    // A focused field hears its keys before it acts on them.
    let (edited, ups) = if !disabled && ui.memory(|m| m.has_focus(field)) {
        field_keys(ui, node, multiline, readonly)
    } else {
        (None, Vec::new())
    };
    let value = node.value.as_deref().unwrap_or_default();
    let mut text = if disabled {
        value.to_owned()
    } else {
        typing::shown(ui, field, value, node.heard)
    };
    // Escape in a search field with text clears it (Chromium sends `input`
    // and `search`).
    let cleared = !disabled && !readonly && matches!(edited, Some(("", _))) && !text.is_empty();
    if cleared {
        text.clear();
    }
    let original_text = text.clone();
    let mut edit = if multiline {
        // Tab leaves a text area, as in Chromium.
        egui::TextEdit::multiline(&mut text).lock_focus(false)
    } else {
        let e = egui::TextEdit::singleline(&mut text).return_key(None);
        if attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("password")) {
            e.password(true)
        } else {
            e
        }
    };
    // Escape leaves the focus in the field, as in Chromium (egui's would
    // give it up).
    edit = edit.id(field).event_filter(egui::EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        tab: false,
        escape: true,
    });
    if let Some(p) = attr(node, "placeholder") {
        edit = edit.hint_text(p);
    }
    if let Some(max) = attr(node, "maxlength").and_then(|m| m.parse::<usize>().ok()) {
        edit = edit.char_limit(max);
    }
    // The field's text in the font its CSS gives it, as other plugin text.
    edit = edit.font(font_of(ui.ctx(), inherit, &node.style));
    // What the plugin's CSS says about the field itself: a field with
    // `border: none` has no box of its own (HorizontalVolumeSlider's
    // volume number sits bare beside its slider, the element's own
    // background drawn behind it), Chromium's `padding: 1px 2px` inside.
    let st = &node.style;
    if st.border.as_deref().is_some_and(borderless) {
        let fill = st
            .background_color
            .as_deref()
            .and_then(css::color)
            .unwrap_or(Color32::TRANSPARENT);
        edit = edit.frame(
            Frame::new()
                .fill(fill)
                .inner_margin(Margin::symmetric(2, 1)),
        );
    } else if st.background_color.is_some() || st.border.is_some() {
        // The element's own box (drawn round it) is the field's
        // background and border: DownloadManager's white search box with
        // its grey border, which egui's own dark field covered.
        edit = edit.frame(Frame::new().inner_margin(Margin::symmetric(2, 1)));
    }
    // Its colour, made to read over what is behind it (white in Light).
    if st.color.is_some() {
        edit = edit.text_color(inherit.color);
    }
    match st.text_align.as_deref().map(str::trim) {
        Some("center") => edit = edit.horizontal_align(Align::Center),
        Some("right" | "end") => edit = edit.horizontal_align(Align::Max),
        _ => {}
    }
    let response = ui.add_enabled(!disabled, edit.desired_width(width.unwrap_or(120.0)));
    // A click that ends in the field leaves the focus there, whichever box
    // round it egui gave the click to (a touch presses before it is known
    // what lies under it).
    let kept =
        response.lost_focus() && response.contains_pointer() && ui.input(|i| i.pointer.any_click());
    if kept {
        response.request_focus();
    }
    if readonly && text != original_text {
        text = original_text;
    }
    let target = DomTarget::Node(node.id);
    // Chromium's order: `focus` and `focusin` as the field takes the focus,
    // each edit's `input` with the new value, the keys' `keyup`s, and as it
    // gives the focus up `blur` and `focusout` (after its `change`, which
    // the document sends when the user edited the value).
    // Once each way: egui can report the loss again on the next frame.
    if !disabled {
        if response.gained_focus() {
            let already_told = ui.data_mut(|d| {
                let prev = d.get_temp::<bool>(told) == Some(true);
                d.insert_temp(told, true);
                if d.remove_temp::<bool>(by_script) != Some(true) {
                    d.insert_temp(by_user, (now, true));
                }
                prev
            });
            if !already_told {
                plugin_dom::send(target.clone(), "focus", json!({}));
            }
        }
        let changed = !readonly && (cleared || response.changed());
        let edit = typing::drawn(ui, field, &text, changed);
        if changed {
            let (input_type, data) = edited.unwrap_or(("insertText", None));
            plugin_dom::send(
                target.clone(),
                "input",
                json!({ "value": text, "inputType": input_type, "data": data, "edit": edit }),
            );
        }
        if !readonly && cleared {
            plugin_dom::send(target.clone(), "search", json!({}));
        }
        for up in ups {
            plugin_dom::send(target.clone(), "keyup", up);
        }
        if response.lost_focus()
            && !kept
            && ui.data_mut(|d| d.remove_temp::<bool>(told)) == Some(true)
        {
            ui.data_mut(|d| {
                if d.remove_temp::<bool>(by_script) != Some(false) {
                    d.insert_temp(by_user, (now, false));
                }
            });
            plugin_dom::send(target, "blur", json!({}));
            ui.data_mut(|d| {
                d.remove::<egui::Modifiers>(egui::Id::new(("luna-keys-mods", node.id)))
            });
        }
    }
    (true, Some(response))
}

fn select(
    ui: &mut egui::Ui,
    node: &VNode,
    inherit: Inherit,
    width: Option<f32>,
    cx: &Cx,
) -> (bool, Option<egui::Response>) {
    enum SelectItem {
        Group(String),
        Option {
            value: String,
            label: String,
            disabled: bool,
            indented: bool,
        },
    }
    let disabled = attr(node, "disabled").is_some();
    let parse_option = |c: &VNode, group_disabled: bool, indented: bool| -> SelectItem {
        let label = c
            .text
            .clone()
            .or_else(|| c.children.iter().find_map(|t| t.text.clone()))
            .unwrap_or_default();
        let value = attr(c, "value")
            .map(str::to_string)
            .unwrap_or_else(|| label.clone());
        let opt_disabled = group_disabled || attr(c, "disabled").is_some();
        SelectItem::Option {
            value,
            label,
            disabled: opt_disabled,
            indented,
        }
    };
    let mut items: Vec<SelectItem> = Vec::new();
    for c in &node.children {
        if c.tag == "option" {
            items.push(parse_option(c, false, false));
        } else if c.tag == "optgroup" {
            let g_label = attr(c, "label").unwrap_or("").to_string();
            let g_disabled = attr(c, "disabled").is_some();
            if !g_label.is_empty() {
                items.push(SelectItem::Group(g_label));
            }
            for o in &c.children {
                if o.tag == "option" {
                    items.push(parse_option(o, g_disabled, true));
                }
            }
        }
    }
    let current = node.value.clone().unwrap_or_default();
    let shown = items
        .iter()
        .find_map(|it| match it {
            SelectItem::Option { value, label, .. } if *value == current => Some(label.clone()),
            _ => None,
        })
        .unwrap_or_else(|| current.clone());
    let st = &node.style;
    let sel_w = width.unwrap_or(120.0);
    let bg = cx.color(&st.background_color);
    let border_str = st
        .border
        .as_deref()
        .map(|b| css::resolve_vars_cow(b, cx.vars));
    let border_stroke = border_str.as_deref().and_then(|b| {
        if borderless(b) {
            Some(Stroke::NONE)
        } else {
            css::border(b).map(|(w, c)| Stroke::new(w, c))
        }
    });
    let corners = st.border_radius.as_deref().map(|r| {
        let resolved = css::resolve_vars_cow(r, cx.vars);
        corners_u8(parse_corners_f32(
            &resolved,
            sel_w,
            28.0,
            inherit.size,
            cx.viewport,
        ))
    });
    let font_id = font_of(ui.ctx(), inherit, st);
    let text_color = st.color.is_some().then_some(inherit.color);
    let selected_rt = {
        let mut rt = RichText::new(shown).font(font_id.clone());
        if let Some(c) = text_color {
            rt = rt.color(c);
        }
        rt
    };
    let combo = ui
        .scope(|ui| {
            let visuals = ui.visuals_mut();
            if let Some(fill) = bg {
                for w in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    w.weak_bg_fill = fill;
                    w.bg_fill = fill;
                }
                if fill.a() >= 200 {
                    visuals.window_fill = fill;
                }
            }
            if let Some(stroke) = border_stroke {
                for w in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    w.bg_stroke = stroke;
                }
            }
            if let Some(cr) = corners {
                for w in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    w.corner_radius = cr;
                }
            }
            if let Some(c) = text_color {
                for w in [
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    w.fg_stroke.color = c;
                }
            }
            ui.add_enabled_ui(!disabled, |ui| {
                egui::ComboBox::from_id_salt(("luna-select", node.id))
                    .width(sel_w)
                    .selected_text(selected_rt)
                    .show_ui(ui, |ui| {
                        for item in &items {
                            match item {
                                SelectItem::Group(label) => {
                                    ui.label(egui::RichText::new(label).strong().small().weak());
                                }
                                SelectItem::Option {
                                    value,
                                    label,
                                    disabled: opt_disabled,
                                    indented,
                                } => {
                                    let text = if *indented {
                                        format!("  {label}")
                                    } else {
                                        label.clone()
                                    };
                                    let mut rt = RichText::new(text).font(font_id.clone());
                                    if let Some(c) = text_color {
                                        rt = rt.color(c);
                                    }
                                    let resp = ui
                                        .add_enabled_ui(!*opt_disabled, |ui| {
                                            ui.selectable_label(*value == current, rt)
                                        })
                                        .inner;
                                    if !*opt_disabled && resp.clicked() && *value != current {
                                        let data = json!({ "value": value });
                                        plugin_dom::send(
                                            DomTarget::Node(node.id),
                                            "input",
                                            data.clone(),
                                        );
                                        plugin_dom::send(DomTarget::Node(node.id), "change", data);
                                    }
                                }
                            }
                        }
                    })
            })
            .inner
        })
        .inner;
    (true, Some(combo.response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, Injected};

    fn button(id: u64, text: &str) -> VNode {
        VNode {
            id,
            tag: "button".into(),
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some(text.into()),
                ..VNode::default()
            }],
            listens: vec!["click".into()],
            ..VNode::default()
        }
    }

    /// Draw a slot in a headless pass and report the used rect.
    fn layout(overlay: DomOverlay, key: &str) -> Vec2 {
        let ctx = egui::Context::default();
        plugin_dom::test_overlay(Some(overlay));
        let mut size = Vec2::ZERO;
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let before = ui.cursor().min;
                inline(ui, key, Position::Append);
                size = ui.min_rect().max - before;
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        size
    }

    /// OneClickLyrics' button among the player bar's icons: TIDAL sizes
    /// boxes `border-box`, so `width: 32px` with `padding: 1px 6px` is 32
    /// wide (it was 44), and a run taller than egui's row is centred on the
    /// row (its 16-point icon hung 8 points below the middle of a 60-point
    /// row, 3 below the player bar's icons).
    #[test]
    fn a_tall_slot_element_is_border_box_and_centred_in_its_row() {
        let svg = VNode {
            id: 3,
            tag: "svg".into(),
            markup: Some(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="32px" height="32px" viewBox="0 0 24 24"><rect width="24" height="24" fill="#fff"/></svg>"##
                    .into(),
            ),
            style: Style {
                width: Some("16px".into()),
                height: Some("16px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let div = VNode {
            id: 2,
            tag: "div".into(),
            children: vec![svg],
            ..VNode::default()
        };
        let node = VNode {
            id: 1,
            tag: "button".into(),
            children: vec![div],
            style: Style {
                display: Some("flex".into()),
                width: Some("32px".into()),
                height: Some("32px".into()),
                padding: Some("1px 6px".into()),
                background_color: Some("#f00".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let overlay = DomOverlay {
            injected: vec![Injected {
                anchor: "k".into(),
                position: Position::Append,
                nodes: vec![node],
            }],
            version: 1,
            ..DomOverlay::default()
        };
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        plugin_dom::test_overlay(Some(overlay));
        let mut rects = Vec::new();
        for _ in 0..4 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.allocate_ui_with_layout(
                    vec2(300.0, 60.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.add_sized(vec2(10.0, 60.0), egui::Label::new("x"));
                        inline(ui, "k", Position::Append)
                    },
                );
            });
            rects = out
                .shapes
                .iter()
                .map(|s| s.shape.visual_bounding_rect())
                .filter(|r| r.is_positive() && r.width() > 12.0)
                .collect();
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        // The button's fill, then its icon.
        let [button, icon] = rects[..] else {
            panic!("a button and its icon: {rects:?}")
        };
        assert!((button.width() - 32.0).abs() < 0.5, "button {button:?}");
        assert!((button.height() - 32.0).abs() < 0.5, "button {button:?}");
        assert!((button.center().y - 30.0).abs() < 0.5, "button {button:?}");
        assert!((icon.center().y - 30.0).abs() < 0.5, "icon {icon:?}");
    }

    /// lyrics-everywhere's bubble has `box-shadow: 0 4px 12px rgba(0, 0, 0,
    /// .3)`: a soft shadow is drawn around and below its box. Plugin boxes
    /// had none.
    #[test]
    fn a_box_shadow_is_drawn_round_the_box() {
        let node = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("100px".into()),
                height: Some("40px".into()),
                background_color: Some("#000".into()),
                box_shadow: Some("0 4px 12px rgba(0, 0, 0, 0.3)".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let overlay = DomOverlay {
            injected: vec![Injected {
                anchor: "k".into(),
                position: Position::Append,
                nodes: vec![node],
            }],
            version: 1,
            ..DomOverlay::default()
        };
        let ctx = egui::Context::default();
        plugin_dom::test_overlay(Some(overlay));
        let mut rects = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.add_space(40.0);
                ui.horizontal(|ui| {
                    ui.add_space(40.0);
                    inline(ui, "k", Position::Append);
                });
            });
            rects = out
                .shapes
                .iter()
                .map(|s| s.shape.visual_bounding_rect())
                .filter(|r| r.is_positive())
                .collect();
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        // The box is 100 by 40 at (40, 40); its shadow reaches past it.
        assert!(
            rects
                .iter()
                .any(|r| r.width() > 110.0 && r.bottom() > 40.0 + 40.0 + 4.0),
            "a shadow beyond the box: {rects:?}"
        );
    }

    /// miniplayer's button sets `margin-left: 8px; margin-top: 4px` as
    /// longhands: the box starts 8 points in and 4 down. Longhands were
    /// left out (the button sat at the sidebar's edge).
    #[test]
    fn margin_longhands_move_the_box() {
        let node = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("50px".into()),
                height: Some("20px".into()),
                background_color: Some("#f00".into()),
                margin_left: Some("8px".into()),
                margin_top: Some("4px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let overlay = DomOverlay {
            injected: vec![Injected {
                anchor: "k".into(),
                position: Position::Append,
                nodes: vec![node],
            }],
            version: 1,
            ..DomOverlay::default()
        };
        let ctx = egui::Context::default();
        plugin_dom::test_overlay(Some(overlay));
        let mut fill = None;
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.vertical(|ui| {
                    inline(ui, "k", Position::Append);
                });
            });
            fill = out
                .shapes
                .iter()
                .map(|s| s.shape.visual_bounding_rect())
                .find(|r| (r.width() - 50.0).abs() < 0.5);
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        let fill = fill.expect("the box");
        assert!((fill.left() - 8.0).abs() < 0.5, "{fill:?}");
    }

    /// radiant-lyrics puts a `position: fixed; z-index: -3` box (its WebGL
    /// background) inside `main`: it is drawn behind the page, not in the slot.
    #[test]
    fn fixed_boxes_behind_the_page_leave_their_slot() {
        let fixed = VNode {
            id: 7,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                z_index: Some("-3".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let mut front = fixed.clone();
        front.id = 8;
        front.style.z_index = Some("2".into());
        let overlay = DomOverlay {
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Append,
                nodes: vec![fixed.clone(), front.clone()],
            }],
            ..DomOverlay::default()
        };
        let ids: Vec<u64> = overlay.behind().map(|n| n.id).collect();
        assert_eq!(ids, vec![7]);
        assert!(fixed_behind(&fixed));
        assert!(!fixed_behind(&front));
    }

    /// star-ratings colours its stars with `fill="var(--star-off, ...)"`.
    /// Total Play Time's pill: white text on a fill that is the app's
    /// surface at 30 %, near white in Light. It stays white where the
    /// window is dark and reads dark where it is light.
    #[test]
    fn plugin_text_stays_readable_on_a_light_backdrop() {
        let white = Color32::WHITE;
        let light = Color32::from_rgb(0xf4, 0xf4, 0xf6);
        let dark = Color32::from_rgb(0x12, 0x12, 0x12);
        assert_eq!(readable(white, dark), white, "TIDAL's own look is kept");
        assert_eq!(
            readable(white, light),
            Color32::from_rgb(0x1a, 0x1a, 0x1a),
            "white on near white"
        );
        assert_eq!(
            readable(Color32::from_rgb(0x20, 0x20, 0x20), dark),
            Color32::WHITE,
            "dark on dark"
        );
        let dim = Color32::from_white_alpha(97);
        assert_eq!(readable(dim, dark), dim, "a dimmed ink that still reads");
        let faint = readable(Color32::from_white_alpha(97), light);
        assert_eq!(faint.a(), 97, "its opacity is kept");
        // A translucent fill over a light panel is a light backdrop.
        let pill = over(Color32::from_rgba_unmultiplied(0xf4, 0xf4, 0xf6, 77), light);
        assert!(luminance(pill) > 0.8);
    }

    #[test]
    fn a_percent_radius_is_a_share_of_the_shorter_side() {
        assert_eq!(
            parse_corners_f32("50%", 44.0, 40.0, 14.0, [1400.0, 900.0]),
            [20.0; 4]
        );
        assert_eq!(
            parse_corners_f32("8px", 44.0, 40.0, 14.0, [1400.0, 900.0]),
            [8.0; 4]
        );
        assert_eq!(
            parse_corners_f32("12px 12px 0 0", 100.0, 40.0, 14.0, [1400.0, 900.0]),
            [12.0, 12.0, 0.0, 0.0]
        );
    }

    #[test]
    fn svg_markup_gets_css_variables_resolved() {
        let mut overlay = DomOverlay::default();
        overlay.vars.insert("--star-on".into(), "#ffc531".into());
        plugin_dom::test_overlay(Some(overlay));
        let svg = r#"<svg><path fill="var(--star-on, red)"/><path fill="var(--star-off, rgba(255,255,255,0.28))"/></svg>"#;
        let Some(ImageSource::Bytes(_, bytes)) = source_of(svg, Color32::WHITE) else {
            panic!("no svg source");
        };
        plugin_dom::test_overlay(None);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains(r##"fill="#ffc531""##), "{text}");
        assert!(text.contains(r#"fill="rgba(255,255,255,0.28)""#), "{text}");
    }

    /// SVG markup from plugins never makes the renderer read a file or a
    /// network share (`<image href>`); in-document and data: references stay.
    #[test]
    fn svg_images_keep_only_local_references() {
        let svg = r##"<svg><image href="file:////host/share/x.png"/><image xlink:href='C:\x.png'/><use href="#a"/><image href="data:image/png;base64,AA"/></svg>"##;
        let out = svg_local_only(svg);
        assert!(!out.contains("host") && !out.contains("C:"), "{out}");
        assert!(
            out.contains(r##"href="#a""##) && out.contains("data:image/png"),
            "{out}"
        );
        assert!(source_of("file:///C:/x.png", Color32::WHITE).is_none());
        assert!(source_of("//host/share/x.png", Color32::WHITE).is_none());
    }

    #[test]
    fn blur_filters_give_their_radius() {
        assert_eq!(blur_radius("blur(10px)"), Some("10px"));
        assert_eq!(blur_radius("brightness(0.5) blur( 2em )"), Some("2em"));
        assert_eq!(blur_radius("saturate(2)"), None);
    }

    #[test]
    fn slots_lay_out_injected_buttons_in_a_row() {
        let one = layout(
            DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "utility-buttons".into(),
                    position: Position::Append,
                    nodes: vec![button(1, "One")],
                }],
                ..DomOverlay::default()
            },
            "utility-buttons",
        );
        let two = layout(
            DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "utility-buttons".into(),
                    position: Position::Append,
                    nodes: vec![button(1, "One"), button(2, "Two")],
                }],
                ..DomOverlay::default()
            },
            "utility-buttons",
        );
        assert!(one.x > 10.0, "{one:?}");
        assert!(two.x > one.x + 10.0, "a row: {one:?} -> {two:?}");
        assert!((two.y - one.y).abs() < 1.0, "same height in a row");
    }

    /// betterFullscreen's icon button in the player bar's right-to-left
    /// cluster stays icon-sized.
    #[test]
    fn icon_buttons_in_a_right_to_left_row_stay_small() {
        let icon = VNode {
            id: 2,
            tag: "button".into(),
            listens: vec!["click".into()],
            children: vec![VNode {
                id: 3,
                tag: "svg".into(),
                markup: Some(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M7 14H5v5h5v-2H7v-3z"/></svg>"#
                        .into(),
                ),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "more-container".into(),
                position: Position::Append,
                nodes: vec![icon],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut width = 0.0;
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let before = ui.cursor().max.x;
                    inline(ui, "more-container", Position::Append);
                    width = before - ui.cursor().max.x;
                });
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        assert!(width > 10.0 && width < 60.0, "{width}");
    }

    /// Total Play Time's pill ("00:40:30") in a crowded player bar: a word
    /// with no place to break stays on one line, as in a browser, instead of
    /// breaking after "00:40:".
    #[test]
    fn a_word_with_no_break_stays_on_one_line_in_a_narrow_slot() {
        let pill = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                padding: Some("3px 6px".into()),
                font_size: Some("12px".into()),
                background_color: Some("#333333".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 3,
                tag: "div".into(),
                style: Style {
                    font_size: Some("12px".into()),
                    ..Style::default()
                },
                children: vec![VNode {
                    id: 4,
                    tag: "#text".into(),
                    text: Some("00:40:30".into()),
                    ..VNode::default()
                }],
                ..VNode::default()
            }],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "more-container".into(),
                position: Position::Prepend,
                nodes: vec![pill],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut height = 0.0;
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(30.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let top = ui.min_rect().top();
                    inline(ui, "more-container", Position::Prepend);
                    height = ui.min_rect().bottom() - top;
                });
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        assert!(height < 26.0, "one line: {height}");
    }

    /// betterFullscreen's player (`position: absolute; inset: 0; z-index:
    /// 10` in the now-playing view) gets a layer over the view's own
    /// content, which is painted after the view's slots; `z-index: 0` stays
    /// in the view's layer.
    #[test]
    fn positioned_elements_with_a_positive_z_index_draw_above_the_view() {
        let player = |id: u64, z: &str| VNode {
            id,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                top: Some("0".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                left: Some("0".into()),
                z_index: Some(z.into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some("Lyrics here".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let key = crate::luna::dom_anchors::keys::NOW_PLAYING;
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: key.into(),
                position: Position::Append,
                nodes: vec![player(9, "10"), player(11, "0")],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_sent(crate::luna::dom_anchors::sample_tree());
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                at(
                    ui,
                    key,
                    Position::Append,
                    ui.max_rect().center(),
                    Align2::CENTER_TOP,
                );
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        let layer =
            |id: u64| egui::LayerId::new(egui::Order::Middle, egui::Id::new(("luna-above", id)));
        assert!(ctx.memory(|m| m.areas().is_visible(&layer(9))));
        assert!(!ctx.memory(|m| m.areas().is_visible(&layer(11))));
    }

    /// betterFullscreen's background layer (`position: absolute; z-index:
    /// -1`) is painted under its siblings in the flow (the art and title),
    /// not over them.
    #[test]
    fn negative_z_children_paint_under_the_flow() {
        let layer = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                top: Some("0".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                left: Some("0".into()),
                z_index: Some("-1".into()),
                background_color: Some("rgb(1, 2, 3)".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let title = VNode {
            id: 3,
            tag: "#text".into(),
            text: Some("Rosewood".into()),
            ..VNode::default()
        };
        let player = VNode {
            id: 1,
            tag: "div".into(),
            children: vec![layer, title],
            ..VNode::default()
        };
        let overlay = DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![player],
            }],
            ..DomOverlay::default()
        };
        plugin_dom::test_overlay(Some(overlay));
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                inline(ui, "x", Position::Append);
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let fill = shapes.iter().position(
            |s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == Color32::from_rgb(1, 2, 3)),
        );
        let text = shapes
            .iter()
            .position(|s| matches!(&s.shape, egui::Shape::Text(_)));
        assert!(fill.is_some() && text.is_some(), "{fill:?} {text:?}");
        assert!(fill < text, "the layer is under the text");
    }

    /// radiant-lyrics' backdrop: a fixed `#000` box with `z-index: -3` (a
    /// stacking context) holding its canvas at `z-index: -1`. The canvas is
    /// painted over the box's black, as in a browser; under a box that
    /// forms no stacking context the child stays under its background.
    #[test]
    fn negative_z_children_paint_over_their_stacking_contexts_background() {
        let layer = |id| VNode {
            id,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some("100%".into()),
                height: Some("100%".into()),
                z_index: Some("-1".into()),
                background_color: Some("rgb(1, 2, 3)".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let container = |context: bool| VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("100px".into()),
                height: Some("100px".into()),
                background_color: Some("#000".into()),
                transform: context.then(|| "translateZ(0)".into()),
                ..Style::default()
            },
            children: vec![layer(2)],
            ..VNode::default()
        };
        let order = |context: bool| {
            let overlay = DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "x".into(),
                    position: Position::Append,
                    nodes: vec![container(context)],
                }],
                ..DomOverlay::default()
            };
            plugin_dom::test_overlay(Some(overlay));
            let ctx = egui::Context::default();
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    inline(ui, "x", Position::Append);
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            plugin_dom::test_overlay(None);
            let find = |c: Color32| {
                shapes
                    .iter()
                    .position(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == c))
            };
            (find(Color32::BLACK), find(Color32::from_rgb(1, 2, 3)))
        };
        let (black, canvas) = order(true);
        assert!(black.is_some() && canvas.is_some(), "{black:?} {canvas:?}");
        assert!(black < canvas, "the canvas is over its container's black");
        let (black, canvas) = order(false);
        assert!(black.is_some() && canvas.is_some(), "{black:?} {canvas:?}");
        assert!(canvas < black, "no stacking context: under the background");
        // As radiant-lyrics places it: a fixed box in `main`, drawn by
        // [`backdrop`] under the panels.
        let fixed = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                left: Some("0".into()),
                top: Some("0".into()),
                width: Some("100px".into()),
                height: Some("100px".into()),
                z_index: Some("-3".into()),
                background_color: Some("#000".into()),
                transform: Some("translateZ(0)".into()),
                ..Style::default()
            },
            children: vec![layer(2)],
            ..VNode::default()
        };
        let overlay = DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Append,
                nodes: vec![fixed],
            }],
            ..DomOverlay::default()
        };
        plugin_dom::test_overlay(Some(overlay));
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| backdrop(ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let find = |c: Color32| {
            shapes
                .iter()
                .position(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == c))
        };
        let (black, canvas) = (find(Color32::BLACK), find(Color32::from_rgb(1, 2, 3)));
        assert!(black.is_some() && canvas.is_some(), "{black:?} {canvas:?}");
        assert!(black < canvas, "the backdrop's canvas is over its black");
        let mut style = Style {
            position: Some("fixed".into()),
            z_index: Some("-3".into()),
            ..Style::default()
        };
        assert!(stacking_context(&style));
        style.z_index = Some("auto".into());
        assert!(!stacking_context(&style));
        style.opacity = Some("0.75".into());
        assert!(stacking_context(&style));
    }

    /// Draws the slot `x` of `overlay` at each of `times` (seconds) and
    /// returns each pass's shapes.
    fn frames_at(
        ctx: &egui::Context,
        overlay: &DomOverlay,
        times: &[f64],
    ) -> Vec<Vec<egui::epaint::ClippedShape>> {
        plugin_dom::test_overlay(Some(overlay.clone()));
        let mut all = Vec::new();
        for t in times {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(*t),
                    ..Default::default()
                },
                |ui| {
                    inline(ui, "x", Position::Append);
                },
            );
            out.textures_delta.clear();
            all.push(out.shapes);
        }
        plugin_dom::test_overlay(None);
        all
    }

    fn one_box(id: u64, style: Style) -> DomOverlay {
        DomOverlay {
            version: id,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![VNode {
                    id,
                    tag: "div".into(),
                    style,
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }
    }

    /// A plugin box's `box-shadow` lies outside the box only, as a browser
    /// draws one: a see-through box (a 30 % white card over a white page)
    /// shows what is under it, not its own shadow. The box took the shadow
    /// as egui's frame shadow, which also lies under the box's inside: the
    /// card's middle was grey 94 instead of white (the bug round 40 fixed
    /// for the sidebar's card and the player bar).
    #[test]
    fn a_see_through_boxs_shadow_stays_outside_it() {
        let ctx = egui::Context::default();
        let style = Style {
            width: Some("120px".into()),
            height: Some("80px".into()),
            background_color: Some("rgba(255, 255, 255, 0.3)".into()),
            box_shadow: Some("0 0 20px 6px rgba(0, 0, 0, 0.9)".into()),
            ..Style::default()
        };
        let shapes = frames_at(&ctx, &one_box(42, style), &[1.0, 1.1])
            .pop()
            .expect("drawn");
        let card = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == Color32::from_white_alpha(77) => Some(r.rect),
                _ => None,
            })
            .expect("the card's fill");
        let at = |p: egui::Pos2| plugin_dom::test_colour_at(&shapes, p, Color32::WHITE);
        assert_eq!(at(card.center()), Color32::WHITE, "inside the card");
        // The shadow is still drawn, round the card.
        let rings = shapes
            .iter()
            .filter(|s| {
                let mut found = false;
                fn walk(shape: &egui::Shape, card: Rect, found: &mut bool) {
                    match shape {
                        egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, card, found)),
                        egui::Shape::Rect(r) => {
                            *found |= r.stroke.width > 0.0
                                && r.stroke.color.a() > 0
                                && r.rect.contains_rect(card.expand(1.0));
                        }
                        egui::Shape::Mesh(m) => {
                            let bounds = m.calc_bounds();
                            *found |= m.vertices.iter().any(|v| v.color.a() > 0)
                                && bounds.contains_rect(card.expand(1.0));
                        }
                        _ => {}
                    }
                }
                walk(&s.shape, card, &mut found);
                found
            })
            .count();
        assert!(rings > 0, "no shadow round the card");
    }

    /// The alpha of the red box painted in `shapes`.
    fn red_alpha(shapes: &[egui::epaint::ClippedShape]) -> Option<u8> {
        shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill.r() > 0 && r.fill.g() == 0 && r.fill.b() == 0 => {
                Some(r.fill.a())
            }
            _ => None,
        })
    }

    /// `transition: opacity 1s linear` on a plugin element: when the style
    /// changes, the box fades over the second instead of jumping, and a
    /// change half way turns back from where it is.
    #[test]
    fn a_plugin_box_fades_by_its_transition() {
        let style = |opacity: &str| Style {
            width: Some("40px".into()),
            height: Some("40px".into()),
            background_color: Some("rgb(200, 0, 0)".into()),
            opacity: Some(opacity.into()),
            transition: Some("opacity 1 0 linear".into()),
            ..Style::default()
        };
        let ctx = egui::Context::default();
        let shown = frames_at(&ctx, &one_box(41, style("0")), &[10.0, 10.1]);
        assert_eq!(red_alpha(&shown[1]), None, "at opacity 0 nothing shows");
        let shown = frames_at(&ctx, &one_box(41, style("1")), &[10.2, 10.7, 11.3]);
        let half = red_alpha(&shown[1]).expect("half way") as f32;
        assert!((half - 127.0).abs() < 12.0, "{half}");
        assert_eq!(red_alpha(&shown[2]), Some(255));
        // Back to 0 a quarter of the way in: it turns back from a quarter.
        frames_at(&ctx, &one_box(41, style("0")), &[20.0]);
        let shown = frames_at(&ctx, &one_box(41, style("1")), &[21.0, 21.25]);
        let quarter = red_alpha(&shown[1]).unwrap() as f32;
        let shown = frames_at(&ctx, &one_box(41, style("0")), &[21.25, 21.375, 21.6]);
        let back = red_alpha(&shown[1]).unwrap() as f32;
        assert!(
            (quarter - 64.0).abs() < 10.0 && (back - 32.0).abs() < 10.0,
            "{quarter} {back}"
        );
        assert_eq!(red_alpha(&shown[2]), None, "a quarter second back");
    }

    /// The runtime's `from` (the style an element had before the change that
    /// brought it in, 3d-cover's canvas) starts its transition there.
    #[test]
    fn a_new_element_fades_from_its_first_style() {
        let mut overlay = one_box(
            42,
            Style {
                width: Some("40px".into()),
                height: Some("40px".into()),
                background_color: Some("rgb(200, 0, 0)".into()),
                opacity: Some("1".into()),
                transition: Some("opacity 1 0 linear".into()),
                ..Style::default()
            },
        );
        overlay.injected[0].nodes[0].from = Some(Box::new(Style {
            opacity: Some("0".into()),
            ..Style::default()
        }));
        let ctx = egui::Context::default();
        let shown = frames_at(&ctx, &overlay, &[5.0, 5.5]);
        assert_eq!(red_alpha(&shown[0]), None);
        let half = red_alpha(&shown[1]).unwrap() as f32;
        assert!((half - 127.0).abs() < 12.0, "{half}");
    }

    /// 3d-cover's spinner: a 50% round box whose top border is brighter,
    /// turned by `@keyframes { to { transform: rotate(360deg) } }`. Its
    /// bright arc goes round with the time.
    #[test]
    fn a_css_spinner_turns_its_bright_arc() {
        let bright = Color32::from_rgba_unmultiplied(255, 255, 255, 230);
        let dim = "rgba(255, 255, 255, 0.25)";
        let mut overlay = one_box(
            43,
            Style {
                width: Some("40px".into()),
                height: Some("40px".into()),
                border_radius: Some("50%".into()),
                border: Some(format!("4px solid {dim}")),
                border_color: Some(format!("rgba(255, 255, 255, 0.9) {dim} {dim} {dim}")),
                animation: Some("spin 2 0 infinite normal linear running none".into()),
                ..Style::default()
            },
        );
        overlay.keyframes.insert(
            "spin".into(),
            vec![(
                1.0,
                Style {
                    transform: Some("rotate(360deg)".into()),
                    ..Style::default()
                },
            )],
        );
        // Where the bright arc's middle is, in degrees (screen angles: 0 is
        // to the right, 90 down), about the ring's centre.
        let arc = |shapes: &[egui::epaint::ClippedShape]| -> f32 {
            let mut lines = Vec::new();
            for s in shapes {
                if let egui::Shape::Vec(v) = &s.shape {
                    for x in v {
                        if let egui::Shape::Path(p) = x {
                            lines.push(p.clone());
                        }
                    }
                }
            }
            let all: Vec<Pos2> = lines.iter().flat_map(|p| p.points.clone()).collect();
            assert!(!all.is_empty(), "the ring is drawn as arcs");
            let centre = all.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / all.len() as f32;
            let lit = lines
                .iter()
                .find(|p| match &p.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => {
                        c.a() > 200 && (c.a() as i32 - bright.a() as i32).abs() < 20
                    }
                    _ => false,
                })
                .expect("the bright arc");
            let mid = lit.points[lit.points.len() / 2];
            (mid.y - centre.y).atan2(mid.x - centre.x).to_degrees()
        };
        let ctx = egui::Context::default();
        let shown = frames_at(&ctx, &overlay, &[3.0, 3.0, 3.5, 4.0]);
        let (a, b, c) = (arc(&shown[1]), arc(&shown[2]), arc(&shown[3]));
        let turned = |x: f32, y: f32| (y - x).rem_euclid(360.0);
        assert!((a + 90.0).abs() < 2.0, "starts at the top: {a}");
        assert!(
            (turned(a, b) - 90.0).abs() < 2.0,
            "a quarter turn in half a second: {a} {b}"
        );
        assert!((turned(a, c) - 180.0).abs() < 2.0, "{a} {c}");
    }

    #[test]
    fn hidden_nodes_take_no_room() {
        let mut hidden = button(1, "Gone");
        hidden.style.display = Some("none".into());
        let size = layout(
            DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "x".into(),
                    position: Position::Append,
                    nodes: vec![hidden],
                }],
                ..DomOverlay::default()
            },
            "x",
        );
        assert!(size.x < 1.0, "{size:?}");
    }

    /// DownloadManager's taskbar: a bar fixed to the window's bottom edge
    /// with a high `z-index`. Clicks anywhere above it reach the app; before,
    /// its layer stretched from the window's top-left corner to the bar, so
    /// every click in the window went to it and the app looked frozen.
    #[test]
    fn a_fixed_bar_at_the_bottom_leaves_the_window_clickable() {
        let bar = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                left: Some("0".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                height: Some("40px".into()),
                display: Some("flex".into()),
                z_index: Some("99995".into()),
                background_color: Some("#101010".into()),
                ..Style::default()
            },
            children: vec![button(2, "Start")],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![bar],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([1240.0, 800.0]);
        let ctx = app_fonts_ctx();
        let at = Pos2::new(60.0, 40.0);
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240.0, 800.0))),
            events,
            ..egui::RawInput::default()
        };
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
        ];
        let mut clicked = false;
        for events in frames {
            let mut out = ctx.run_ui(input(events), |ui| {
                let r = ui.put(
                    Rect::from_center_size(at, vec2(100.0, 30.0)),
                    egui::Button::new("Explore"),
                );
                clicked |= r.clicked();
                floating(ui);
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        assert!(
            clicked,
            "the app's own button under no plugin element was clicked"
        );
    }

    /// The same for an element stacked over its anchor (`z-index` > 0) in
    /// the anchor's bottom-right corner: the rest of the anchor's box stays
    /// clickable.
    #[test]
    fn a_raised_element_in_a_corner_leaves_its_anchor_clickable() {
        let badge = VNode {
            id: 21,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                width: Some("40px".into()),
                height: Some("40px".into()),
                z_index: Some("10".into()),
                background_color: Some("#101010".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let key = crate::luna::dom_anchors::keys::NOW_PLAYING;
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: key.into(),
                position: Position::Append,
                nodes: vec![badge],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_sent(crate::luna::dom_anchors::sample_tree());
        let container = plugin_dom::host_rect(key).expect("the anchor has a box");
        assert!(container.width() > 120.0 && container.height() > 120.0);
        let at_ = container.min + vec2(40.0, 40.0);
        let ctx = egui::Context::default();
        let press = |pressed| egui::Event::PointerButton {
            pos: at_,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![],
            vec![egui::Event::PointerMoved(at_)],
            vec![press(true)],
            vec![press(false)],
        ];
        let mut clicked = false;
        for events in frames {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let r = ui.put(
                    Rect::from_center_size(at_, vec2(60.0, 30.0)),
                    egui::Button::new("Lyrics"),
                );
                clicked |= r.clicked();
                at(ui, key, Position::Append, container.min, Align2::LEFT_TOP);
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        assert!(
            clicked,
            "the anchor's own button beside the element was clicked"
        );
    }

    /// A button whose style sets no font takes the browser's control font,
    /// not the page's: qr-share's Save and Close inside its 16 px column
    /// are 13.33 px at normal weight before their own `font-size`, and a
    /// `font-size` of their own still wins.
    #[test]
    fn a_button_takes_the_browsers_control_font_not_its_parents() {
        let text = |id, t: &str| VNode {
            id,
            tag: "#text".into(),
            text: Some(t.into()),
            ..VNode::default()
        };
        let modal = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                font_size: Some("20px".into()),
                ..Style::default()
            },
            children: vec![
                VNode {
                    id: 2,
                    tag: "span".into(),
                    children: vec![text(12, "Plain")],
                    ..VNode::default()
                },
                VNode {
                    children: vec![text(13, "Save")],
                    ..button(3, "")
                },
                VNode {
                    style: Style {
                        font_size: Some("16px".into()),
                        ..Style::default()
                    },
                    children: vec![text(14, "Close")],
                    ..button(4, "")
                },
            ],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![modal],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([800.0, 600.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| floating(ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let size = |label: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.galley.job.sections[0].format.font_id.size)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {label}"))
        };
        assert_eq!(size("Plain"), 20.0);
        assert!((size("Save") - 40.0 / 3.0).abs() < 0.01, "{}", size("Save"));
        assert_eq!(size("Close"), 16.0);
    }

    /// A button wearing TIDAL's module classes (LangRomanizer copies the
    /// Lyrics pill's) is styled by TIDAL's stylesheet, not the browser's
    /// control font: it keeps the size it inherits.
    #[test]
    fn a_button_with_tidals_classes_keeps_the_pages_font() {
        let pill = VNode {
            attrs: vec![(
                "class".into(),
                "romanize-button _button_8b3a1f2 _tertiary_c0ffee1".into(),
            )],
            children: vec![text_node(5, "Romanize Lyrics")],
            ..button(4, "")
        };
        let holder = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                font_size: Some("20px".into()),
                ..Style::default()
            },
            children: vec![pill],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![holder]);
        let size = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "Romanize Lyrics" => {
                    Some(t.galley.job.sections[0].format.font_id.size)
                }
                _ => None,
            })
            .expect("the pill's words");
        assert_eq!(size, 20.0);
        assert!(!tidal_styled(&button(9, "Save")));
    }

    /// A button reset with `font: inherit` (koreansearch's result rows)
    /// keeps the size and family it inherits, not the control font.
    #[test]
    fn a_button_reset_with_font_inherit_keeps_its_parents_font() {
        let row = VNode {
            style: Style {
                font_family: Some("inherit".into()),
                font_size: Some("inherit".into()),
                font_weight: Some("inherit".into()),
                font_style: Some("inherit".into()),
                ..Style::default()
            },
            children: vec![text_node(5, "Result")],
            ..button(4, "")
        };
        let holder = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                font_size: Some("18px".into()),
                ..Style::default()
            },
            children: vec![row],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![holder]);
        let font = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "Result" => {
                    Some(t.galley.job.sections[0].format.font_id.clone())
                }
                _ => None,
            })
            .expect("the row's words");
        assert_eq!(font.size, 18.0);
        // The page's weight is TIDAL's body's, 500: the app's medium face.
        assert_eq!(font, crate::theme::medium(18.0));
    }

    /// A box in the flow that is `position: relative` with a `z-index`
    /// stacks over an absolutely placed sibling with a lower one (CSS 2.1
    /// Appendix E): a full-window player's backdrop at `z-index: 10` lies
    /// under its words at `z-index: 1000`, whichever comes first in the
    /// tree, and placed layers stack among themselves by `z-index`.
    #[test]
    fn a_placed_layer_under_a_relative_box_with_a_higher_z_index_paints_under_it() {
        let red = Color32::from_rgb(200, 0, 0);
        let blue = Color32::from_rgb(0, 0, 200);
        let green = Color32::from_rgb(0, 200, 0);
        let layer = |id: u64, z: Option<&str>, colour: &str| VNode {
            id,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                z_index: z.map(str::to_string),
                background_color: Some(colour.into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let words = VNode {
            id: 3,
            tag: "div".into(),
            style: Style {
                position: Some("relative".into()),
                z_index: Some("1000".into()),
                width: Some("100px".into()),
                height: Some("50px".into()),
                background_color: Some("rgb(0, 0, 200)".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let player = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some("400px".into()),
                height: Some("300px".into()),
                ..Style::default()
            },
            children: vec![
                layer(2, Some("10"), "rgb(200, 0, 0)"),
                words,
                layer(4, None, "rgb(0, 200, 0)"),
            ],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![player]);
        let at = |colour: Color32| {
            shapes
                .iter()
                .position(|s| match s {
                    egui::Shape::Rect(r) => same_hue(r.fill, colour),
                    _ => false,
                })
                .unwrap_or_else(|| panic!("{colour:?} not painted: {shapes:?}"))
        };
        assert!(at(red) < at(blue), "the backdrop over the words");
        // A placed layer with no `z-index` stacks at level 0: under the
        // one at 10, though it comes later in the tree.
        assert!(at(green) < at(red));
    }

    /// A transparent flow child (`position: relative; z-index: 1`) sitting
    /// over a solid `position: absolute` sibling pill (`between`) evaluates
    /// `readable()` against the pill's fill rather than the dark container's
    /// background, so dark text over a white active thumb stays dark instead
    /// of flipping to white-on-white.
    #[test]
    fn flow_child_over_positioned_sibling_pill_keeps_contrasting_dark_text() {
        let thumb = VNode {
            id: 102,
            tag: "span".into(),
            style: Style {
                position: Some("absolute".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some("120px".into()),
                height: Some("36px".into()),
                background_color: Some("#f5f6f7".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let active_btn = VNode {
            id: 103,
            tag: "button".into(),
            text: Some("Active".into()),
            style: Style {
                position: Some("relative".into()),
                z_index: Some("1".into()),
                width: Some("120px".into()),
                height: Some("36px".into()),
                background_color: Some("transparent".into()),
                color: Some("#141619".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let inactive_btn = VNode {
            id: 104,
            tag: "button".into(),
            text: Some("Idle".into()),
            style: Style {
                position: Some("relative".into()),
                z_index: Some("1".into()),
                width: Some("120px".into()),
                height: Some("36px".into()),
                background_color: Some("transparent".into()),
                color: Some("#b0b4bb".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let segment = VNode {
            id: 101,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("20px".into()),
                left: Some("20px".into()),
                display: Some("flex".into()),
                width: Some("240px".into()),
                height: Some("36px".into()),
                background_color: Some("#16181c".into()),
                ..Style::default()
            },
            children: vec![thumb, active_btn, inactive_btn],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![segment]);
        let color_of = |label: &str| {
            shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.job.text == label => {
                        t.galley.job.sections.first().map(|sec| sec.format.color)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("text '{label}' not painted"))
        };
        let active_c = color_of("Active");
        let idle_c = color_of("Idle");
        assert!(
            luminance(active_c) < 0.05,
            "dark text over white sibling pill must stay dark, got {active_c:?}"
        );
        assert!(
            luminance(idle_c) > 0.35,
            "light text over dark container outside pill must stay light, got {idle_c:?}"
        );
    }

    /// What a floating overlay of `nodes` paints in an 800 by 600 window.
    fn floating_clipped(nodes: Vec<VNode>) -> Vec<egui::epaint::ClippedShape> {
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes,
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([800.0, 600.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| floating(ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        shapes
    }

    /// The shapes of [`floating_clipped`], nested lists flattened.
    fn floating_shapes(nodes: Vec<VNode>) -> Vec<egui::Shape> {
        let shapes = floating_clipped(nodes);
        fn flat(s: egui::Shape, out: &mut Vec<egui::Shape>) {
            match s {
                egui::Shape::Vec(v) => v.into_iter().for_each(|s| flat(s, out)),
                s => out.push(s),
            }
        }
        let mut out = Vec::new();
        for c in shapes {
            flat(c.shape, &mut out);
        }
        out
    }

    /// The same colour, whatever opacity it was painted at.
    fn same_hue(painted: Color32, colour: Color32) -> bool {
        let [r, g, b, a] = painted.to_srgba_unmultiplied();
        a > 0
            && [r, g, b]
                .iter()
                .zip([colour.r(), colour.g(), colour.b()])
                .all(|(x, y)| x.abs_diff(y) <= 4)
    }

    fn text_node(id: u64, t: &str) -> VNode {
        VNode {
            id,
            tag: "#text".into(),
            text: Some(t.into()),
            ..VNode::default()
        }
    }

    /// lyrics-everywhere's CatJam bubble: its tail is an `::after` box with
    /// no size, `border: 10px solid transparent`, a dark top and no bottom
    /// border, 10 points under the bubble's padding box and 20 in. It is
    /// drawn as a 20 by 10 triangle hanging from inside the bubble's 3-point
    /// border (a box with no size had no height to hang it by, and one
    /// border width all round drew four 10-point lines).
    #[test]
    fn a_css_triangle_is_drawn_from_its_sides_own_widths() {
        let dark = Color32::from_rgb(0x11, 0x11, 0x11);
        let tail = VNode {
            id: 3,
            tag: "::after".into(),
            style: Style {
                position: Some("absolute".into()),
                bottom: Some("-10px".into()),
                left: Some("20px".into()),
                width: Some("0".into()),
                height: Some("0".into()),
                border: Some("10px solid transparent".into()),
                border_color: Some("#111 transparent transparent transparent".into()),
                border_width: Some("10px 10px 0px 10px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let bubble = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("100px".into()),
                left: Some("20px".into()),
                padding: Some("10px 16px".into()),
                border: Some("3px solid #111".into()),
                background_color: Some("#ffffff".into()),
                ..Style::default()
            },
            children: vec![text_node(2, "line"), tail],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![bubble]);
        let frame = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if r.stroke.width == 3.0 => Some(r.rect),
                _ => None,
            })
            .unwrap_or_else(|| {
                let rects: Vec<_> = shapes
                    .iter()
                    .filter(|s| matches!(s, egui::Shape::Rect(_)))
                    .collect();
                panic!("no bubble box: {rects:?}")
            });
        let points: Vec<Pos2> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Path(p) if same_hue(p.fill, dark) => Some(p.points.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(!points.is_empty(), "no filled triangle: {shapes:?}");
        let tri = Rect::from_points(&points);
        assert!((tri.width() - 20.0).abs() < 0.5, "{tri:?}");
        assert!((tri.height() - 10.0).abs() < 0.5, "{tri:?}");
        // The bubble's border box ends at its frame's outer edge; the
        // padding box 3 points above it.
        let border_box_bottom = frame.bottom();
        assert!(
            (tri.top() - (border_box_bottom - 3.0)).abs() < 1.0,
            "{tri:?} under {frame:?}"
        );
        assert!((tri.left() - (20.0 + 3.0 + 20.0)).abs() < 1.0, "{tri:?}");
        // Its tip is at the middle of its foot.
        let tip = points
            .iter()
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .copied()
            .unwrap();
        assert!((tip.x - tri.center().x).abs() < 0.5, "{points:?}");
    }

    /// `filter: blur()` on a line softens the words inside it, its
    /// children's own `filter: none` included (radiant-lyrics blurs the
    /// lines away from the sung one by `.07em`): see-through copies spread
    /// round the words, none of them as solid as the sharp words. A line
    /// without one stays one sharp copy.
    #[test]
    fn a_blurred_line_draws_its_words_soft() {
        let line = |id: u64, words: &str, filter: Option<&str>| VNode {
            id,
            tag: "div".into(),
            style: Style {
                font_size: Some("40px".into()),
                filter: filter.map(Into::into),
                ..Style::default()
            },
            children: vec![VNode {
                id: id + 1,
                tag: "span".into(),
                style: Style {
                    filter: Some("none".into()),
                    ..Style::default()
                },
                children: vec![text_node(id + 2, words)],
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let holder = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some("10px".into()),
                ..Style::default()
            },
            children: vec![
                line(10, "Sung", None),
                line(20, "Coming", Some("blur(.07em)")),
            ],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![holder]);
        let copies = |words: &str| -> Vec<egui::epaint::TextShape> {
            shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.text() == words => Some(t.clone()),
                    _ => None,
                })
                .collect()
        };
        let sharp = copies("Sung");
        assert_eq!(sharp.len(), 1, "{sharp:?}");
        assert!((sharp[0].opacity_factor - 1.0).abs() < 1e-6);
        let soft = copies("Coming");
        assert!(soft.len() > 1, "one sharp copy: {soft:?}");
        assert!(soft.iter().all(|t| t.opacity_factor < 0.9), "{soft:?}");
        // Spread over the blur: 0.07em of 40 points is 2.8 points.
        let xs: Vec<f32> = soft.iter().map(|t| t.pos.x).collect();
        let spread = xs.iter().copied().fold(f32::MIN, f32::max)
            - xs.iter().copied().fold(f32::MAX, f32::min);
        assert!(spread > 4.0 && spread < 10.0, "{xs:?}");
    }

    /// A box's radial background is a round glow fading out where its stops
    /// say, at its opacity, and a background of several gradient layers
    /// paints each, the first on top: betterFullscreen's glow behind the
    /// cover (`radial-gradient(circle at center, <colour> 0, transparent
    /// 70%)` at `opacity: calc(.4 * 0.4)`) was a square of its first colour
    /// at full opacity, and its player's dark radial layer over TIDAL's
    /// profile gradient was one flat colour.
    #[test]
    fn a_radial_background_is_a_glow_and_layers_paint_in_order() {
        let fixed = |id: u64, left: &str, background: &str, opacity: Option<&str>| VNode {
            id,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some(left.into()),
                width: Some("200px".into()),
                height: Some("200px".into()),
                background_image: Some(background.into()),
                opacity: opacity.map(str::to_string),
                ..Style::default()
            },
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![
            fixed(
                1,
                "10px",
                "radial-gradient(circle at center,rgba(255, 255, 255, 0.5) 0,transparent 70%)",
                Some("calc(.4 * 0.4)"),
            ),
            fixed(
                2,
                "300px",
                "radial-gradient(60% 60% at 25% 35%,rgb(255, 0, 0) 0,transparent 70%),linear-gradient(90deg,#0000ff,#00ff00)",
                None,
            ),
        ]);
        let meshes: Vec<&egui::Mesh> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Mesh(m) => Some(&**m),
                _ => None,
            })
            .collect();
        // No box is filled with a gradient's first colour.
        assert!(
            !shapes
                .iter()
                .any(|s| matches!(s, egui::Shape::Rect(r) if r.fill.a() > 0)),
            "{shapes:?}"
        );
        let inside = |m: &egui::Mesh, x0: f32| {
            m.vertices
                .iter()
                .all(|v| v.pos.x >= x0 - 1.0 && v.pos.x <= x0 + 201.0)
        };
        let glow = meshes.iter().find(|m| inside(m, 10.0)).expect("the glow");
        // Its centre: half-white at 0.16; its corners: nothing.
        let at = |m: &egui::Mesh, p: Pos2| {
            m.vertices
                .iter()
                .min_by(|a, b| a.pos.distance(p).total_cmp(&b.pos.distance(p)))
                .map(|v| v.color)
                .unwrap()
        };
        let centre = at(glow, Pos2::new(110.0, 110.0));
        assert_eq!(at(glow, Pos2::new(10.0, 10.0)).a(), 0);
        // The second box: the linear layer under the radial one, which is
        // an ellipse of 120 by 120 at (350, 80).
        let second: Vec<usize> = meshes
            .iter()
            .enumerate()
            .filter(|(_, m)| inside(m, 300.0))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(second.len(), 2, "two layers");
        let (under, over) = (meshes[second[0]], meshes[second[1]]);
        assert!(
            under.vertices.iter().all(|v| v.color.r() == 0)
                && under.vertices.iter().any(|v| v.color.b() > 0),
            "the blue-green ramp first"
        );
        let red = at(over, Pos2::new(350.0, 80.0));
        assert!(red.r() > 3 * red.g().max(1) && red.a() > 0, "{red:?}");
        // The glow's centre is half-white at 0.16 against the red's full
        // colour, both as the new layers fade in (egui's areas do).
        let ratio = f32::from(centre.a()) / f32::from(red.a());
        assert!((0.06..=0.10).contains(&ratio), "{centre:?} against {red:?}");
        // 0.7 of 120 points from the centre the red is gone.
        assert!(at(over, Pos2::new(350.0 + 90.0, 80.0)).a() < 10);
    }

    /// custom-fonts' Comic Sans tag: `transform: rotate(-3deg)` turns the
    /// whole box, its words and their two `text-shadow` copies included
    /// (gold under pink, the first layer on top), and its `2px dashed`
    /// border is drawn as dashes, over its gradient.
    #[test]
    fn a_turned_box_turns_its_words_and_their_shadows() {
        let tag = VNode {
            id: 1,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                color: Some("#1E90FF".into()),
                text_shadow: Some("1px 1px 0 #FFD700,-1px -1px 0 #FF69B4".into()),
                transform: Some("rotate(-3deg) skew(-3deg)".into()),
                padding: Some("0.1em 0.3em".into()),
                border: Some("2px dashed #FF69B4".into()),
                border_radius: Some("8px".into()),
                background_image: Some("linear-gradient(45deg,#FFB6C1,#87CEFA)".into()),
                ..Style::default()
            },
            children: vec![text_node(2, "Edition")],
            ..VNode::default()
        };
        let holder = VNode {
            id: 3,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some("10px".into()),
                ..Style::default()
            },
            children: vec![tag],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![holder]);
        let texts: Vec<&egui::epaint::TextShape> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "Edition" => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 3, "the words and two shadows");
        let turn = (-3.0f32).to_radians();
        for t in &texts {
            assert!((t.angle - turn).abs() < 1e-4, "{}", t.angle);
        }
        let pink = Color32::from_rgb(0xFF, 0x69, 0xB4);
        let gold = Color32::from_rgb(0xFF, 0xD7, 0x00);
        assert_eq!(texts[0].override_text_color, Some(pink));
        assert_eq!(texts[1].override_text_color, Some(gold));
        assert_eq!(texts[2].override_text_color, None);
        let dashes = shapes
            .iter()
            .filter(|s| match s {
                egui::Shape::LineSegment { stroke, .. } => same_hue(stroke.color, pink),
                _ => false,
            })
            .count();
        assert!(dashes > 12, "{dashes} dashes");
        // The dashes come after the gradient.
        let gradient = shapes
            .iter()
            .position(|s| matches!(s, egui::Shape::Mesh(_)))
            .expect("the gradient");
        let first_dash = shapes
            .iter()
            .position(
                |s| matches!(s, egui::Shape::LineSegment { stroke, .. } if same_hue(stroke.color, pink)),
            )
            .expect("a dash");
        assert!(first_dash > gradient);
    }

    /// `background-clip: text` with `color: transparent`: the background
    /// shows through the words only. A red layer half the word's width over
    /// a blue one paints the word's left half red and its right half blue,
    /// and no box is filled. It drew the gradients as a striped box over
    /// words of no colour (radiant-lyrics' sung word, wiped by a gradient,
    /// was a box of stripes).
    #[test]
    fn a_background_clipped_to_text_colours_the_words() {
        let red = Color32::from_rgb(0xff, 0, 0);
        let blue = Color32::from_rgb(0, 0, 0xff);
        let word = VNode {
            id: 1,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                color: Some("transparent".into()),
                font_size: Some("40px".into()),
                background_clip: Some("text".into()),
                background_image: Some(
                    "linear-gradient(90deg,#ff0000 100%,transparent 100%),linear-gradient(90deg,#0000ff,#0000ff)"
                        .into(),
                ),
                background_size: Some("50% 100%,100% 100%".into()),
                background_position: Some("left,left".into()),
                ..Style::default()
            },
            children: vec![text_node(2, "Wiped")],
            ..VNode::default()
        };
        // The same background under words of their own colour: the colour.
        let mut sung = word.clone();
        sung.id = 4;
        sung.style.color = Some("#00ff00".into());
        sung.children = vec![text_node(5, "Sung")];
        let holder = VNode {
            id: 3,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some("10px".into()),
                ..Style::default()
            },
            children: vec![word, sung],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![holder],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([800.0, 600.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| floating(ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let words: Vec<(Rect, Option<Color32>, Rect)> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Wiped" => Some((
                    c.clip_rect,
                    t.override_text_color,
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect();
        assert!(words.len() > 4, "painted in strips: {}", words.len());
        let whole = words[0].2;
        let mid = whole.center().x;
        for (clip, colour, _) in &words {
            let colour = colour.expect("each strip has its colour");
            if clip.max.x < mid - 1.0 {
                assert!(same_hue(colour, red), "left of the middle: {colour:?}");
            } else if clip.min.x > mid + 1.0 {
                assert!(same_hue(colour, blue), "right of the middle: {colour:?}");
            }
        }
        let green = Color32::from_rgb(0, 0xff, 0);
        let sung: Vec<Option<Color32>> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Sung" => Some(t.override_text_color),
                _ => None,
            })
            .collect();
        assert!(!sung.is_empty());
        assert!(
            sung.iter().all(|c| c.is_some_and(|c| same_hue(c, green))),
            "its own colour over the background: {sung:?}"
        );
        let filled = shapes.iter().any(|c| match &c.shape {
            egui::Shape::Mesh(_) => true,
            egui::Shape::Rect(r) => r.fill.a() > 0,
            _ => false,
        });
        assert!(!filled, "no box is filled");
    }

    /// A box at `position: fixed` with `inside` in it.
    fn floating_box(style: Style, inside: Vec<VNode>) -> VNode {
        VNode {
            id: 900,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some("10px".into()),
                ..style
            },
            children: inside,
            ..VNode::default()
        }
    }

    /// The strips `nodes` paint of the words `text`: what each covers and its
    /// colour, and the words' box.
    fn strips_of(nodes: Vec<VNode>, text: &str) -> (Vec<(Rect, Color32)>, Rect) {
        let mut whole = Rect::NOTHING;
        let strips = floating_clipped(nodes)
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    whole = t.galley.rect.translate(t.pos.to_vec2());
                    Some((c.clip_rect, t.override_text_color?))
                }
                _ => None,
            })
            .collect();
        (strips, whole)
    }

    /// A box clipped to its words in another one that is: a browser paints
    /// the inner background over the outer one, in the same letters. Each
    /// strip of the inner box was painted once for every strip of the outer
    /// one, in the outer one's colour alone, and a few more boxes in one
    /// another took all the memory there is.
    #[test]
    fn backgrounds_clipped_to_the_same_words_lie_over_one_another() {
        let clipped = |id: u64, image: &str, color: Option<&str>, inside: VNode| VNode {
            id,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                color: color.map(Into::into),
                font_size: Some("40px".into()),
                background_clip: Some("text".into()),
                background_image: Some(image.into()),
                ..Style::default()
            },
            children: vec![inside],
            ..VNode::default()
        };
        let half = "linear-gradient(90deg, #ff0000 50%, transparent 50%)";
        let blue = "linear-gradient(90deg, #0000ff, #0000ff)";
        let inner = clipped(1, half, None, text_node(2, "Nested"));
        let two = clipped(3, blue, Some("transparent"), inner);
        let mut many = two.clone();
        for id in 10..18 {
            many = clipped(id, "none", None, many);
        }
        for (boxes, what) in [(two, "two boxes"), (many, "ten boxes")] {
            let held = floating_box(Style::default(), vec![boxes]);
            let (strips, whole) = strips_of(vec![held], "Nested");
            assert!(
                (4..=whole.width() as usize).contains(&strips.len()),
                "{what}: {} strips in {whole:?}",
                strips.len()
            );
            let mid = whole.center().x;
            for (clip, colour) in strips {
                if clip.max.x < mid - 1.0 {
                    let red = Color32::from_rgb(0xff, 0, 0);
                    assert!(same_hue(colour, red), "{what}, left: {colour:?}");
                } else if clip.min.x > mid + 1.0 {
                    let blue = Color32::from_rgb(0, 0, 0xff);
                    assert!(same_hue(colour, blue), "{what}, right: {colour:?}");
                }
            }
        }
    }

    /// Ten words side by side in one box clipped to them: each is painted in
    /// the strips it lies in, not in all 128 of the row.
    #[test]
    fn a_word_is_painted_in_the_strips_it_lies_in() {
        let words = (0..10).map(|i| VNode {
            id: 10 + i,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                margin: Some("0 4px".into()),
                ..Style::default()
            },
            children: vec![text_node(100 + i, &format!("word{i}"))],
            ..VNode::default()
        });
        let row = Style {
            color: Some("transparent".into()),
            font_size: Some("20px".into()),
            background_clip: Some("text".into()),
            background_image: Some("linear-gradient(90deg, #ff0000 50%, #0000ff 50%)".into()),
            ..Style::default()
        };
        let row = floating_box(row, words.collect());
        let mut painted = 0;
        for i in 0..10 {
            let (strips, whole) = strips_of(vec![row.clone()], &format!("word{i}"));
            let covered = strips
                .iter()
                .fold(Rect::NOTHING, |all, (r, _)| all.union(*r));
            assert!(
                covered.x_range().contains(whole.left() + 1.0)
                    && covered.x_range().contains(whole.right() - 1.0),
                "word{i} at {whole:?} painted in {covered:?}"
            );
            painted += strips.len();
        }
        assert!((60..300).contains(&painted), "{painted} strips");
    }

    #[test]
    fn background_clip_text_with_background_color_and_calc_stop_paints_text_not_rect() {
        let red = Color32::from_rgb(0xff, 0, 0);
        let white = Color32::WHITE;
        let green = Color32::from_rgb(0, 0xff, 0);
        let wiped = VNode {
            id: 10,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                color: Some("transparent".into()),
                font_size: Some("40px".into()),
                background_clip: Some("text !important".into()),
                background_color: Some("#ffffff".into()),
                background_image: Some(
                    "linear-gradient(90deg, #ff0000 0, #ff0000 calc(100% - 2em), transparent 85%)"
                        .into(),
                ),
                ..Style::default()
            },
            children: vec![text_node(11, "Lyrics")],
            ..VNode::default()
        };
        let solid_only = VNode {
            id: 12,
            tag: "span".into(),
            style: Style {
                display: Some("inline-block".into()),
                color: Some("transparent".into()),
                font_size: Some("40px".into()),
                background_clip: Some("text".into()),
                background_color: Some("#00ff00".into()),
                ..Style::default()
            },
            children: vec![text_node(13, "Solid")],
            ..VNode::default()
        };
        let holder = VNode {
            id: 14,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("10px".into()),
                left: Some("10px".into()),
                ..Style::default()
            },
            children: vec![wiped, solid_only],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![holder],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([800.0, 600.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| floating(ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let filled = shapes.iter().any(|c| match &c.shape {
            egui::Shape::Mesh(_) => true,
            egui::Shape::Rect(r) => r.fill.a() > 0,
            _ => false,
        });
        assert!(
            !filled,
            "background-clip: text must not paint an opaque background block"
        );
        let wiped_strips: Vec<(Rect, Option<Color32>, Rect)> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Lyrics" => Some((
                    c.clip_rect,
                    t.override_text_color,
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect();
        assert!(wiped_strips.len() > 4, "wiped word painted in strips");
        let whole = wiped_strips[0].2;
        assert!(
            wiped_strips
                .iter()
                .any(|(clip, c, _)| clip.max.x < whole.center().x
                    && c.is_some_and(|c| same_hue(c, red))),
            "left side should show red gradient: {wiped_strips:?}"
        );
        assert!(
            wiped_strips
                .iter()
                .any(|(clip, c, _)| clip.min.x > whole.right() - 10.0
                    && c.is_some_and(|c| same_hue(c, white))),
            "right side after calc(100% - 2em) / 85% should reveal white background-color: {wiped_strips:?}"
        );
        let solid: Vec<Option<Color32>> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Solid" => Some(t.override_text_color),
                _ => None,
            })
            .collect();
        assert!(
            !solid.is_empty() && solid.iter().all(|c| c.is_some_and(|c| same_hue(c, green))),
            "solid background-color with background-clip: text must paint text in that color: {solid:?}"
        );
    }

    /// `mask-image: linear-gradient(to bottom, transparent, #fff 50%)`
    /// fades the box and its words in from its top, as in Chromium: at its
    /// top edge nothing shows, at its middle and below all of it, between
    /// them part of it; nothing is painted outside the box. The mask was
    /// left out, so the box showed whole (radiant-lyrics fades the lyrics
    /// in at the top of their box, tidal-genres its scrolling genres at
    /// both ends).
    #[test]
    fn a_mask_image_fades_the_box_and_its_words() {
        let red = Color32::from_rgb(0xff, 0, 0);
        let boxed = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("20px".into()),
                left: Some("20px".into()),
                width: Some("200px".into()),
                height: Some("100px".into()),
                background_color: Some("#ff0000".into()),
                font_size: Some("20px".into()),
                mask_image: Some("linear-gradient(to bottom, transparent 0%, #fff 50%)".into()),
                ..Style::default()
            },
            children: vec![text_node(2, "Masked")],
            ..VNode::default()
        };
        // The same box without a mask, beside it: the red it shows whole.
        let mut twin = boxed.clone();
        twin.id = 3;
        twin.style.mask_image = None;
        twin.style.left = Some("400px".into());
        twin.children = vec![text_node(4, "Whole")];
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![boxed, twin],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([800.0, 600.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| floating(ui),
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        // The red box's pieces: where each is shown and how opaque it is.
        let fills: Vec<(Rect, u8)> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 && same_hue(r.fill, red) => {
                    Some((c.clip_rect.intersect(r.rect), r.fill.a()))
                }
                _ => None,
            })
            .filter(|(r, _)| r.is_positive())
            .collect();
        let (whole, fills): (Vec<_>, Vec<_>) =
            fills.into_iter().partition(|(r, _)| r.left() > 300.0);
        assert_eq!(whole.len(), 1, "the twin is one box: {whole:?}");
        let full = whole[0].1;
        assert!(fills.len() > 4, "painted in strips: {fills:?}");
        let top = fills
            .iter()
            .map(|(r, _)| r.top())
            .fold(f32::INFINITY, f32::min);
        let bottom = fills.iter().map(|(r, _)| r.bottom()).fold(0.0, f32::max);
        assert!((bottom - top - 100.0).abs() < 2.0, "{top} {bottom}");
        let alpha_at = |y: f32| {
            fills
                .iter()
                .find(|(r, _)| r.top() <= y && y < r.bottom())
                .map_or(0, |(_, a)| *a)
        };
        assert!(alpha_at(top + 1.0) < full / 10, "{full}: {fills:?}");
        let quarter = f32::from(alpha_at(top + 25.0)) / f32::from(full);
        assert!((0.4..0.6).contains(&quarter), "{quarter}: {fills:?}");
        assert_eq!(alpha_at(top + 60.0), full);
        assert_eq!(alpha_at(top + 99.0), full);
        // The words fade with the box.
        let words: Vec<f32> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Masked" => Some(t.opacity_factor),
                _ => None,
            })
            .collect();
        assert!(words.len() > 1, "{words:?}");
        assert!(words.iter().any(|o| *o < 0.5), "{words:?}");
        assert!(
            shapes
                .iter()
                .filter(|c| match &c.shape {
                    egui::Shape::Text(t) => t.galley.text() == "Masked",
                    egui::Shape::Rect(r) => same_hue(r.fill, red) && r.rect.left() < 300.0,
                    _ => false,
                })
                .all(|c| c.clip_rect.top() >= top - 0.5 && c.clip_rect.bottom() <= bottom + 0.5),
            "nothing outside the box"
        );
    }

    /// The strips a mask lets through: a ramp `to right` across a box,
    /// backwards `to top`, and none for what the renderer does not apply.
    #[test]
    fn a_mask_gradient_is_read_into_strips() {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 40.0));
        let across = mask_bands(r, 1.0, "linear-gradient(to right, transparent 0px, black 12px, black calc(100% - 12px), transparent 100%)")
            .expect("a horizontal mask");
        // Strips meet on whole pixels, with no gap and no overlap.
        let tall = Rect::from_min_size(Pos2::new(0.0, 10.3), vec2(50.0, 97.0));
        let down = mask_bands(tall, 1.5, "linear-gradient(transparent, #fff)").unwrap();
        assert!(down.len() > 10, "{down:?}");
        assert_eq!(down.last().unwrap().0.bottom(), tall.bottom());
        for pair in down.windows(2) {
            let (top, next) = (pair[0].0, pair[1].0);
            assert_eq!(top.bottom(), next.top(), "{down:?}");
            let px = next.top() * 1.5;
            assert!((px - px.round()).abs() < 1e-3, "{down:?}");
        }
        assert!(across.iter().all(|(b, _)| b.height() == 40.0));
        let middle = across
            .iter()
            .find(|(b, _)| b.contains(Pos2::new(50.0, 20.0)));
        assert_eq!(middle.map(|m| m.1), Some(1.0), "{across:?}");
        assert!(across.iter().any(|(b, a)| b.left() < 4.0 && *a < 0.5));
        assert!(across.iter().any(|(b, a)| b.right() > 96.0 && *a < 0.5));
        let up = mask_bands(r, 1.0, "linear-gradient(to top, #fff, transparent)").unwrap();
        let near_top = up.iter().find(|(b, _)| b.contains(Pos2::new(50.0, 1.0)));
        assert!(near_top.is_none_or(|(_, a)| *a < 0.1), "{up:?}");
        assert!(up.iter().any(|(b, a)| b.bottom() >= 40.0 && *a > 0.9));
        for none in [
            "none",
            "url(a.png)",
            "linear-gradient(45deg, #fff, transparent)",
            "radial-gradient(#fff, transparent)",
        ] {
            assert!(mask_bands(r, 1.0, none).is_none(), "{none}");
        }
    }

    /// An animation moves each layer of a `background-size` or
    /// `background-position` list (a wipe grows its middle layer from `0`
    /// to `100%` and slides its soft edge from before the box to past it);
    /// only a single position moved, so the wipe stood still.
    #[test]
    fn an_animation_moves_each_background_layer() {
        use css_motion::Lerp as _;
        let size = BgList(".75em 100%,0 100%,100% 100%".into())
            .lerp(&BgList(".75em 100%,100% 100%,100% 100%".into()), 0.25);
        let layers = css::split_top(&size.0, ',');
        let width = |v: &str| {
            let w = css::words(v)[0];
            css::length(w, 20.0, 200.0, [800.0, 600.0]).expect(w)
        };
        assert!((width(layers[0]) - 15.0).abs() < 0.01, "{}", layers[0]);
        assert!((width(layers[1]) - 50.0).abs() < 0.01, "{}", layers[1]);
        assert!((width(layers[2]) - 200.0).abs() < 0.01, "{}", layers[2]);
        let at = BgList("calc(.75em / -2) 0,left,left".into())
            .lerp(&BgList("calc(100% + .75em / 2) 0,left,left".into()), 0.5);
        let first = css::words(css::split_top(&at.0, ',')[0])[0];
        // Half way from 7.5 points before the box to 7.5 past its 200.
        assert!(
            (css::length(first, 20.0, 200.0, [800.0, 600.0]).expect(first) - 100.0).abs() < 0.01,
            "{first}"
        );
    }

    /// An image keeps the corners its `border-radius` gives it: qr-share's
    /// card is rounded 12 points (only `50%` rounded an image), `50%` is
    /// still a circle, and a radius never passes half the shorter side.
    #[test]
    fn an_image_is_rounded_by_its_border_radius() {
        let (vars, keyframes) = (BTreeMap::new(), BTreeMap::new());
        let cx = Cx {
            vars: &vars,
            viewport: [1400.0, 900.0],
            keyframes: &keyframes,
        };
        let radius = |r: Option<&str>, size: Vec2| {
            let style = Style {
                border_radius: r.map(Into::into),
                ..Style::default()
            };
            image_radius(&style, size, 14.0, &cx)
        };
        assert_eq!(
            radius(Some("12px"), vec2(600.0, 600.0)),
            Some(CornerRadius::same(12))
        );
        assert_eq!(
            radius(Some("50%"), vec2(40.0, 40.0)),
            Some(CornerRadius::same(20))
        );
        assert_eq!(
            radius(Some("1em"), vec2(100.0, 100.0)),
            Some(CornerRadius::same(14))
        );
        assert_eq!(
            radius(Some("80px"), vec2(60.0, 100.0)),
            Some(CornerRadius::same(30))
        );
        assert_eq!(
            radius(Some("12px 12px 0 0"), vec2(100.0, 40.0)),
            Some(CornerRadius {
                nw: 12,
                ne: 12,
                se: 0,
                sw: 0,
            })
        );
        assert_eq!(radius(Some("0"), vec2(60.0, 100.0)), None);
        assert_eq!(radius(None, vec2(60.0, 100.0)), None);
    }

    /// qr-share's dialog: a fixed backdrop over the window, a flex column
    /// that centres an `<img>` with no CSS size (its natural 600 x 600
    /// QR code) and a row of two buttons. The picture takes its natural
    /// size and everything is centred.
    #[test]
    fn a_modal_centres_a_naturally_sized_image_and_its_buttons() {
        let text = |id, t: &str| VNode {
            id,
            tag: "#text".into(),
            text: Some(t.into()),
            ..VNode::default()
        };
        let modal = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some("100vw".into()),
                height: Some("100vh".into()),
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                justify_content: Some("center".into()),
                align_items: Some("center".into()),
                z_index: Some("999999".into()),
                background_color: Some("rgba(0,0,0,0.7)".into()),
                ..Style::default()
            },
            children: vec![
                VNode {
                    id: 2,
                    tag: "img".into(),
                    natural: Some([600.0, 600.0]),
                    attrs: vec![("title".into(), "Right click to copy image".into())],
                    style: Style {
                        max_width: Some("90%".into()),
                        height: Some("auto".into()),
                        border_radius: Some("12px".into()),
                        // Not qr-share's: shows where the picture's box is.
                        background_color: Some("#ff0000".into()),
                        ..Style::default()
                    },
                    ..VNode::default()
                },
                VNode {
                    id: 3,
                    tag: "div".into(),
                    style: Style {
                        display: Some("flex".into()),
                        gap: Some("16px".into()),
                        ..Style::default()
                    },
                    children: vec![
                        VNode {
                            children: vec![text(11, "Download")],
                            ..button(4, "")
                        },
                        VNode {
                            children: vec![text(12, "Close")],
                            ..button(5, "")
                        },
                    ],
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let overlay = |modal: VNode| DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![modal],
            }],
            ..DomOverlay::default()
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        let ctx = app_fonts_ctx();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
            ..egui::RawInput::default()
        };
        let mut shapes = Vec::new();
        // The picture's size arrives once it decoded, frames after the
        // dialog first showed.
        let mut loading = modal.clone();
        loading.children[0].natural = None;
        for (modal, frames) in [(loading, 3), (modal, 4)] {
            plugin_dom::test_overlay(Some(overlay(modal)));
            for _ in 0..frames {
                let mut out = ctx.run_ui(input(), |ui| floating(ui));
                out.textures_delta.clear();
                shapes = out.shapes;
            }
        }
        plugin_dom::test_overlay(None);
        let texts: Vec<(String, Rect)> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect();
        let find = |label: &str| {
            texts
                .iter()
                .find(|(t, _)| t == label)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("no {label} in {texts:?}"))
        };
        let picture = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill.r() > 100 && r.fill.g() == 0 => Some(r.rect),
                _ => None,
            })
            .unwrap_or_else(|| {
                let rects: Vec<_> = shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r) => Some((r.fill, r.rect)),
                        _ => None,
                    })
                    .collect();
                panic!("no picture box in {rects:?}")
            });
        assert!(
            (picture.center().x - 700.0).abs() < 2.0 && (picture.width() - 600.0).abs() < 2.0,
            "the picture is centred at its natural width: {picture:?}"
        );
        let (download, close) = (find("Download"), find("Close"));
        // Below the 600-point picture, which is centred on the window.
        assert!(download.top() > 600.0, "{download:?}");
        let middle = (download.left() + close.right()) / 2.0;
        assert!(
            (middle - 700.0).abs() < 40.0,
            "centred: {download:?} {close:?}"
        );
    }
    /// star-ratings: five star SVGs in a span that listens for clicks (and
    /// each star for pointer moves, its hover preview). A click lands on the
    /// star under the pointer, as `event.target`, with that star's box, and
    /// moves over a star reach it; before, the span took every click (it is
    /// laid over its children) and no move was sent.
    #[test]
    fn clicks_and_moves_reach_the_deepest_element_with_its_box() {
        let star = |id: u64| {
            VNode {
            id,
            tag: "svg".into(),
            markup: Some(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M0 0h32v32H0z"/></svg>"#.into(),
            ),
            attrs: vec![("width".into(), "20px".into()), ("height".into(), "20px".into())],
            style: Style {
                cursor: Some("pointer".into()),
                ..Style::default()
            },
            listens: vec!["click".into(), "mousemove".into()],
            ..VNode::default()
        }
        };
        let stars = VNode {
            id: 1,
            tag: "span".into(),
            style: Style {
                display: Some("flex".into()),
                ..Style::default()
            },
            listens: vec!["click".into()],
            children: vec![star(2), star(3)],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![stars],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let second = ctx
            .read_response(egui::Id::new(("luna-node", 3u64)))
            .expect("the second star")
            .rect;
        let at = second.center();
        plugin_dom::take_test_events();
        frame(vec![egui::Event::PointerMoved(at)]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);
        let click = events.iter().find(|e| e.kind == "click").expect("a click");
        assert_eq!(click.target, DomTarget::Node(3), "{events:?}");
        let rect = click.data["rect"]
            .as_array()
            .expect("the star's box")
            .clone();
        assert_eq!(rect[2], json!(second.width()), "{events:?}");
        let moved = events
            .iter()
            .find(|e| e.kind == "mousemove")
            .expect("a move");
        assert_eq!(moved.target, DomTarget::Node(3), "{events:?}");
    }
    /// A sheet with an `:active` rule: the primary button's press on an
    /// element and its release reach the document (`active` events), so
    /// the rule holds while the press is held, as in Chromium.
    #[test]
    fn a_press_held_reaches_the_document_for_active_rules() {
        let button = VNode {
            id: 1,
            tag: "button".into(),
            style: Style {
                width: Some("40px".into()),
                height: Some("20px".into()),
                ..Style::default()
            },
            listens: vec!["click".into()],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            active: true,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![button],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let at = ctx
            .read_response(egui::Id::new(("luna-node", 1u64)))
            .expect("the button")
            .rect
            .center();
        frame(vec![egui::Event::PointerMoved(at)]);
        plugin_dom::take_test_events();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![press(true)]);
        frame(vec![press(false)]);
        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);
        let active: Vec<_> = events
            .iter()
            .filter(|e| e.kind == "active")
            .map(|e| (e.target.clone(), e.data["down"].clone()))
            .collect();
        assert_eq!(
            active,
            [
                (DomTarget::Node(1), json!(true)),
                (DomTarget::Host(String::new()), json!(false))
            ],
            "{events:?}"
        );
    }
    /// HorizontalVolumeSlider's number box filters keys in a `keydown`
    /// listener. A plugin text field sends each key to the document before
    /// it acts on it, leaves a key a listener cancelled, keeps the focus on
    /// Enter, and reports focus and blur (the document sends `change`). It
    /// sent only `input`, and `change` when it lost the focus.
    #[test]
    fn a_text_field_sends_keys_before_it_acts_on_them() {
        let field = VNode {
            id: 7,
            tag: "input".into(),
            attrs: vec![("type".into(), "text".into())],
            listens: vec!["keydown".into()],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![field],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let id = egui::Id::new(("luna-field", 7u64));
        let at = ctx.read_response(id).expect("the field").rect.center();
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        plugin_dom::take_test_events();
        frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
        frame(vec![press(at, false)]);
        frame(Vec::new());
        plugin_dom::test_key_verdict(Some(false));
        frame(vec![key(egui::Key::A, true), egui::Event::Text("a".into())]);
        frame(vec![key(egui::Key::A, false)]);
        plugin_dom::test_key_verdict(Some(true));
        frame(vec![key(egui::Key::B, true), egui::Event::Text("b".into())]);
        plugin_dom::test_key_verdict(Some(false));
        frame(vec![key(egui::Key::Enter, true)]);
        frame(Vec::new());
        let focused = ctx.memory(|m| m.has_focus(id));
        let away = at + vec2(0.0, 300.0);
        frame(vec![egui::Event::PointerMoved(away), press(away, true)]);
        frame(vec![press(away, false)]);
        frame(Vec::new());
        plugin_dom::test_key_verdict(None);
        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);
        let mine: Vec<String> = events
            .iter()
            .filter(|e| e.target == DomTarget::Node(7))
            .map(|e| match e.kind.as_str() {
                "keystroke" | "keyup" => format!(
                    "{}:{}:{}",
                    e.kind,
                    e.data["key"].as_str().unwrap_or(""),
                    e.data["inputType"].as_str().unwrap_or("")
                ),
                "input" => format!("input:{}", e.data["value"].as_str().unwrap_or("")),
                other => other.to_string(),
            })
            .collect();
        assert!(focused, "Enter keeps the focus: {mine:?}");
        assert_eq!(
            mine,
            [
                "focus",
                "keystroke:a:insertText",
                "input:a",
                "keyup:a:",
                "keystroke:b:insertText",
                "keystroke:Enter:insertLineBreak",
                "blur",
            ],
            "{events:?}"
        );
    }
    /// What a plugin's script makes of a field while the user types in it
    /// shows at once: a hex colour in capitals, a box emptied by Enter to
    /// take the next name. The field kept what was typed until it was left.
    /// Text the script has not heard of yet is not lost to what it had before.
    #[test]
    fn a_field_shows_what_its_script_makes_of_the_text_typed() {
        let version = std::cell::Cell::new(0);
        let overlay = |value: &str, heard: u64| {
            version.set(version.get() + 1);
            plugin_dom::test_overlay(Some(DomOverlay {
                version: version.get(),
                injected: vec![Injected {
                    anchor: "x".into(),
                    position: Position::Append,
                    nodes: vec![VNode {
                        id: 7,
                        tag: "input".into(),
                        attrs: vec![("type".into(), "text".into())],
                        value: Some(value.into()),
                        heard,
                        focused: version.get() > 1,
                        ..VNode::default()
                    }],
                }],
                ..DomOverlay::default()
            }));
        };
        let ctx = egui::Context::default();
        // The text drawn, and the edits said of it: the text and the number.
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            plugin_dom::take_test_events();
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
            let shown = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            });
            let edits: Vec<_> = plugin_dom::take_test_events()
                .into_iter()
                .filter(|e| e.kind == "input")
                .map(|e| {
                    let text = e.data["value"].as_str().unwrap().to_owned();
                    (text, e.data["edit"].as_u64().unwrap())
                })
                .collect();
            (shown.unwrap_or_default(), edits)
        };
        let text = |t: &str| vec![egui::Event::Text(t.into())];
        overlay("", 0);
        frame(Vec::new());
        overlay("", 0);
        frame(Vec::new());
        plugin_dom::test_key_verdict(Some(false));
        let (_, edits) = frame(text("f"));
        let [(typed, first)] = &edits[..] else {
            panic!("one edit: {edits:?}");
        };
        assert_eq!(typed, "f");
        assert_eq!(frame(Vec::new()).0, "f", "the script has not heard yet");
        overlay("#F", *first);
        assert_eq!(frame(Vec::new()).0, "#F");
        // The next letter goes after what the script put there.
        let (_, edits) = frame(text("a"));
        let [(typed, second)] = &edits[..] else {
            panic!("one edit: {edits:?}");
        };
        assert_eq!(typed, "#Fa");
        overlay("#F", *first);
        assert_eq!(frame(Vec::new()).0, "#Fa", "an overlay from before");
        overlay("", *second);
        assert_eq!(frame(Vec::new()).0, "");
        plugin_dom::test_key_verdict(None);
        plugin_dom::test_overlay(None);
    }

    /// A letter slipped into a number field, or pasted with the number, is
    /// left out, as in a browser. The field took it, and the script read no
    /// number at all.
    #[test]
    fn a_number_field_takes_a_numbers_characters_only() {
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![VNode {
                    id: 7,
                    tag: "input".into(),
                    attrs: vec![("type".into(), "number".into())],
                    focused: true,
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut said = Vec::new();
        let typed = |t: &str| egui::Event::Text(t.into());
        for event in [
            None,
            None,
            Some(typed("1")),
            Some(typed("x")),
            Some(typed("2")),
            Some(egui::Event::Paste("3a4".into())),
        ] {
            let input = egui::RawInput {
                events: event.into_iter().collect(),
                ..egui::RawInput::default()
            };
            plugin_dom::take_test_events();
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
            for e in plugin_dom::take_test_events() {
                if e.kind == "input" {
                    said.push(e.data["value"].as_str().unwrap().to_owned());
                }
            }
        }
        plugin_dom::test_overlay(None);
        assert_eq!(said, ["1", "12", "1234"]);
    }

    /// A click on one plugin field, then Tab to the next before the page
    /// answered: the overlay built before the page heard of the Tab still
    /// marks the first field focused, and that stale mark must not pull
    /// the focus back (in Chromium the focus stays where Tab put it). The
    /// page's answer (the second field marked) keeps it there. The stale
    /// mark took the focus back to the first field.
    #[test]
    fn a_stale_focus_mark_does_not_pull_the_focus_back_after_tab() {
        let overlay = |version: u64, first: bool, second: bool| {
            let field = |id: u64, focused: bool| VNode {
                id,
                tag: "input".into(),
                attrs: vec![("type".into(), "text".into())],
                value: Some(String::new()),
                focused,
                ..VNode::default()
            };
            plugin_dom::test_overlay(Some(DomOverlay {
                version,
                injected: vec![Injected {
                    anchor: "x".into(),
                    position: Position::Append,
                    nodes: vec![field(21, first), field(22, second)],
                }],
                ..DomOverlay::default()
            }));
        };
        overlay(1, false, false);
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let first = egui::Id::new(("luna-field", 21u64));
        let second = egui::Id::new(("luna-field", 22u64));
        let at = ctx
            .read_response(first)
            .expect("the first field")
            .rect
            .center();
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        plugin_dom::test_key_verdict(Some(false));
        frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
        frame(vec![press(at, false)]);
        frame(Vec::new());
        let clicked = ctx.memory(|m| m.has_focus(first));
        frame(vec![key(egui::Key::Tab, true)]);
        frame(vec![key(egui::Key::Tab, false)]);
        frame(Vec::new());
        let tabbed = ctx.memory(|m| m.has_focus(second));
        // The page's overlay from before the Tab: the click's focus.
        overlay(2, true, false);
        frame(Vec::new());
        frame(Vec::new());
        let after_stale = ctx.memory(|m| m.has_focus(second));
        // Its answer to the Tab.
        overlay(3, false, true);
        frame(Vec::new());
        frame(Vec::new());
        let after_answer = ctx.memory(|m| m.has_focus(second));
        plugin_dom::test_key_verdict(None);
        plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);
        assert_eq!(
            (clicked, tabbed, after_stale, after_answer),
            (true, true, true, true)
        );
    }

    /// A field a script focused (`focus()`, the overlay's mark) takes the
    /// keyboard, and gives it up when the script blurs it. Escape leaves
    /// the focus where it is, as in Chromium, and in a search field with
    /// text clears it with an `input` and a `search`; in an empty one it
    /// does nothing more (measured in TIDAL 2.47.0). The field took the
    /// keyboard only from a click, and Escape took the focus away.
    #[test]
    fn a_script_focused_field_takes_the_keyboard_and_keeps_it_on_escape() {
        let overlay = |version: u64, focused: bool| {
            plugin_dom::test_overlay(Some(DomOverlay {
                version,
                injected: vec![Injected {
                    anchor: "x".into(),
                    position: Position::Append,
                    nodes: vec![VNode {
                        id: 9,
                        tag: "input".into(),
                        attrs: vec![("type".into(), "search".into())],
                        value: Some("ab".into()),
                        focused,
                        ..VNode::default()
                    }],
                }],
                ..DomOverlay::default()
            }));
        };
        overlay(1, false);
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let id = egui::Id::new(("luna-field", 9u64));
        let focus = || ctx.memory(|m| m.has_focus(id));
        frame(Vec::new());
        frame(Vec::new());
        let before = focus();
        plugin_dom::take_test_events();
        overlay(2, true);
        frame(Vec::new());
        frame(Vec::new());
        let took = focus();
        plugin_dom::test_key_verdict(Some(false));
        frame(vec![key(egui::Key::Escape, true)]);
        frame(vec![key(egui::Key::Escape, false)]);
        frame(Vec::new());
        let kept = focus();
        frame(vec![key(egui::Key::Escape, true)]);
        frame(vec![key(egui::Key::Escape, false)]);
        frame(Vec::new());
        overlay(3, false);
        frame(Vec::new());
        frame(Vec::new());
        let left = focus();
        plugin_dom::test_key_verdict(None);
        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);
        let mine: Vec<String> = events
            .iter()
            .filter(|e| e.target == DomTarget::Node(9))
            .map(|e| match e.kind.as_str() {
                "keystroke" | "keyup" => {
                    format!("{}:{}", e.kind, e.data["key"].as_str().unwrap_or(""))
                }
                "input" => format!(
                    "input:{}:{}",
                    e.data["value"].as_str().unwrap_or("-"),
                    e.data["inputType"].as_str().unwrap_or("-")
                ),
                other => other.to_string(),
            })
            .collect();
        assert_eq!(
            (before, took, kept, left),
            (false, true, true, false),
            "{mine:?}"
        );
        assert_eq!(
            mine,
            [
                "focus",
                "keystroke:Escape",
                "input::",
                "search",
                "keyup:Escape",
                "keystroke:Escape",
                "keyup:Escape",
                "blur",
            ],
            "{events:?}"
        );
    }
    #[test]
    fn svg_markup_gets_a_namespace_and_colour() {
        let node = VNode {
            tag: "svg".into(),
            markup: Some("<svg viewBox=\"0 0 24 24\"><path fill=\"currentColor\" d=\"M0 0h24v24H0z\"/></svg>".into()),
            ..VNode::default()
        };
        let Some(ImageSource::Bytes(uri, bytes)) =
            image_source(&node, Color32::from_rgb(255, 0, 0), None, Color32::BLACK)
        else {
            panic!("svg source");
        };
        assert!(uri.ends_with(".svg"));
        let svg = String::from_utf8(bytes).unwrap();
        assert!(svg.contains("xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("#ff0000"));
        // AltPlay's icon in its 55 % white link: `currentColor` keeps the
        // alpha (it was drawn white).
        let Some(ImageSource::Bytes(_, bytes)) = image_source(
            &node,
            Color32::from_rgba_unmultiplied(255, 255, 255, 140),
            None,
            Color32::BLACK,
        ) else {
            panic!("svg source");
        };
        let svg = String::from_utf8(bytes).unwrap();
        assert!(svg.contains("rgba(255,255,255,0.549)"), "{svg}");
    }

    /// The audiovisualiser's bars: `flex: 1 1 0` items of a fixed-width row,
    /// each `height: 100%` and `scaleY(level)`, bottom-aligned.
    #[test]
    fn growing_bars_share_the_row_and_scale_their_height() {
        assert_eq!(axis_scale("scaleY(0.25)"), vec2(1.0, 0.25));
        assert_eq!(
            axis_scale("translateX(2px) scaleX(-2) scaleY(50%)"),
            vec2(2.0, 0.5)
        );
        assert_eq!(
            axis_scale("scale(2)"),
            Vec2::ONE,
            "uniform scale stays visual"
        );
        let grow = |f: &str| {
            flex_grow(&Style {
                flex: Some(f.into()),
                ..Style::default()
            })
        };
        assert_eq!(
            (grow("1 1 0"), grow("2"), grow("auto"), grow("none")),
            (1.0, 2.0, 1.0, 0.0)
        );
        let bar = |id: u64, level: f32| VNode {
            id,
            tag: "div".into(),
            style: Style {
                flex: Some("1 1 0".into()),
                height: Some("100%".into()),
                background_color: Some("#33ffee".into()),
                transform: Some(format!("scaleY({level})")),
                ..Style::default()
            },
            ..VNode::default()
        };
        let row = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("flex-end".into()),
                gap: Some("2px".into()),
                width: Some("100px".into()),
                height: Some("40px".into()),
                ..Style::default()
            },
            children: vec![bar(2, 0.5), bar(3, 1.0), bar(4, 0.25)],
            ..VNode::default()
        };
        let overlay = DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "bars".into(),
                position: Position::Append,
                nodes: vec![row],
            }],
            ..DomOverlay::default()
        };
        let size = layout(overlay, "bars");
        assert!(
            (size.x - 100.0).abs() < 1.0 && (size.y - 40.0).abs() < 1.0,
            "{size:?}"
        );
    }

    fn text(id: u64, t: &str) -> VNode {
        VNode {
            id,
            tag: "span".into(),
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some(t.into()),
                ..VNode::default()
            }],
            ..VNode::default()
        }
    }

    /// The size of `node` drawn in `main` in an 800 x 600 window, after a
    /// few passes.
    fn drawn_size(node: VNode) -> Vec2 {
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Prepend,
                nodes: vec![node],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut size = Vec2::ZERO;
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let before = ui.cursor().min;
                inline(ui, "main", Position::Prepend);
                size = ui.min_rect().max - before;
            });
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        size
    }

    /// DownloadManager's start menu: `width: 400px` with a larger
    /// `max-width: calc(100vw - 16px)`. The width holds; what fills the
    /// room inside (its search row, a grown flex item) fills 400 points,
    /// not the room up to the window's edge, which the larger `max-width`
    /// gave it after the width had set it.
    #[test]
    fn a_larger_max_width_does_not_undo_a_width() {
        let filler = VNode {
            id: 3,
            tag: "div".into(),
            style: Style {
                flex: Some("1".into()),
                height: Some("10px".into()),
                background_color: Some("#0078d7".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let row = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                ..Style::default()
            },
            children: vec![filler],
            ..VNode::default()
        };
        let menu = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("400px".into()),
                max_width: Some("calc(100vw - 16px)".into()),
                ..Style::default()
            },
            children: vec![row],
            ..VNode::default()
        };
        plugin_dom::test_viewport([800.0, 600.0]);
        let size = drawn_size(menu);
        assert!(size.x <= 400.5, "the menu kept its width: {size:?}");
        assert!(size.x >= 399.5, "{size:?}");
    }

    /// `node` drawn in `main` in an 800 x 600 window after a few passes:
    /// the rect of each box filled with a colour, by colour.
    fn filled_rects(node: VNode) -> Vec<(Color32, Rect)> {
        filled_rects_in(node, &egui::Context::default())
    }

    /// A context with the app's faces at every weight: what `body`
    /// elements draw in (TIDAL's weight 500 is the app's medium face).
    fn app_fonts_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::install_plugin_fonts(&ctx, &[], None);
        ctx
    }

    /// [`filled_rects`] with the app's 28-point interactive rows, which
    /// egui's own 18 points would hide.
    fn filled_rects_app(node: VNode) -> Vec<(Color32, Rect)> {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| s.spacing.interact_size = vec2(40.0, 28.0));
        filled_rects_in(node, &ctx)
    }

    fn filled_rects_in(node: VNode, ctx: &egui::Context) -> Vec<(Color32, Rect)> {
        plugin_dom::test_viewport([800.0, 600.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Prepend,
                nodes: vec![node],
            }],
            ..DomOverlay::default()
        }));
        let mut rects = Vec::new();
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "main", Position::Prepend);
            });
            out.textures_delta.clear();
            fn walk(shape: &egui::Shape, out: &mut Vec<(Color32, Rect)>) {
                match shape {
                    egui::Shape::Rect(r) if r.fill.a() > 0 => out.push((r.fill, r.rect)),
                    egui::Shape::Path(p) if p.fill.a() > 0 => {
                        out.push((p.fill, Rect::from_points(&p.points)));
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    _ => {}
                }
            }
            rects.clear();
            for s in &out.shapes {
                walk(&s.shape, &mut rects);
            }
        }
        plugin_dom::test_overlay(None);
        rects
    }

    fn filled_rect(rects: &[(Color32, Rect)], colour: Color32) -> Rect {
        rects
            .iter()
            .find(|(c, _)| *c == colour)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("no box filled {colour:?} in {rects:?}"))
    }

    fn filled(id: u64, colour: &str, style: Style, children: Vec<VNode>) -> VNode {
        VNode {
            id,
            tag: "div".into(),
            style: Style {
                background_color: Some(colour.into()),
                ..style
            },
            children,
            ..VNode::default()
        }
    }

    /// DownloadManager's start menu tiles: `flex-wrap: wrap` puts the
    /// second 104-point tile under the first in the 188 points they have
    /// (they ran side by side and widened the 400-point menu to 490). Each
    /// tile keeps its 104-point height.
    #[test]
    fn a_wrapping_flex_row_runs_its_items_onto_new_lines() {
        let tile = |id: u64, colour: &str| {
            let icon = VNode {
                id: id * 10,
                tag: "span".into(),
                style: Style {
                    display: Some("inline-flex".into()),
                    line_height: Some("0".into()),
                    ..Style::default()
                },
                children: vec![VNode {
                    id: id * 10 + 1,
                    tag: "svg".into(),
                    markup: Some(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30"></svg>"#
                            .into(),
                    ),
                    style: Style {
                        width: Some("30px".into()),
                        height: Some("30px".into()),
                        ..Style::default()
                    },
                    ..VNode::default()
                }],
                ..VNode::default()
            };
            let label = VNode {
                id: id * 10 + 2,
                tag: "span".into(),
                style: Style {
                    position: Some("absolute".into()),
                    left: Some("8px".into()),
                    right: Some("8px".into()),
                    bottom: Some("6px".into()),
                    ..Style::default()
                },
                children: vec![text_node(id * 10 + 3, "Tile")],
                ..VNode::default()
            };
            VNode {
                tag: "button".into(),
                ..filled(
                    id,
                    colour,
                    Style {
                        width: Some("104px".into()),
                        height: Some("104px".into()),
                        display: Some("flex".into()),
                        flex_direction: Some("column".into()),
                        align_items: Some("center".into()),
                        justify_content: Some("center".into()),
                        gap: Some("8px".into()),
                        padding: Some("0 0 18px".into()),
                        position: Some("relative".into()),
                        ..Style::default()
                    },
                    vec![icon, label],
                )
            }
        };
        let tiles = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_wrap: Some("wrap".into()),
                gap: Some("8px".into()),
                width: Some("188px".into()),
                ..Style::default()
            },
            children: vec![tile(2, "#ff0000"), tile(3, "#0000ff")],
            ..VNode::default()
        };
        let rects = filled_rects(tiles);
        let first = filled_rect(&rects, Color32::from_rgb(255, 0, 0));
        let second = filled_rect(&rects, Color32::from_rgb(0, 0, 255));
        assert!((first.height() - 104.0).abs() < 0.5, "{first:?}");
        assert!((second.height() - 104.0).abs() < 0.5, "{second:?}");
        assert!(
            (second.left() - first.left()).abs() < 0.5,
            "{first:?} {second:?}"
        );
        assert!(
            (second.top() - (first.bottom() + 8.0)).abs() < 0.5,
            "the second tile starts a line 8 points under the first: {first:?} {second:?}"
        );
        assert_eq!(
            wrap_lines(&[104.0, 104.0, 50.0], 220.0, 8.0),
            vec![0..2, 2..3]
        );
        assert_eq!(wrap_lines(&[300.0, 10.0], 100.0, 8.0), vec![0..1, 1..2]);
    }

    /// DownloadManager's start menu is a 540-point column whose app list
    /// grows (`flex: 1`): its footer sits at the menu's foot, not right
    /// under the two apps.
    #[test]
    fn a_growing_item_takes_a_columns_free_height() {
        let column = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("100px".into()),
                height: Some("300px".into()),
                ..Style::default()
            },
            children: vec![
                filled(
                    2,
                    "#00ff00",
                    Style {
                        height: Some("20px".into()),
                        ..Style::default()
                    },
                    vec![],
                ),
                filled(
                    3,
                    "#ff0000",
                    Style {
                        flex: Some("1".into()),
                        ..Style::default()
                    },
                    vec![text_node(30, "Apps")],
                ),
                filled(
                    4,
                    "#0000ff",
                    Style {
                        height: Some("30px".into()),
                        ..Style::default()
                    },
                    vec![],
                ),
            ],
            ..VNode::default()
        };
        let rects = filled_rects(column);
        let top = filled_rect(&rects, Color32::from_rgb(0, 255, 0));
        let grown = filled_rect(&rects, Color32::from_rgb(255, 0, 0));
        let foot = filled_rect(&rects, Color32::from_rgb(0, 0, 255));
        assert!((grown.height() - 250.0).abs() < 0.5, "{grown:?}");
        assert!(
            (foot.bottom() - (top.top() + 300.0)).abs() < 0.5,
            "{foot:?}"
        );
    }

    /// DownloadManager's window: its nav is an item of a flex row with no
    /// `align-items` (stretch) that is as tall as the window leaves, and
    /// runs that whole height; the caption buttons fill their title bar
    /// (`align-items: stretch`). A row that centres keeps its item's size.
    #[test]
    fn a_flex_row_of_a_set_height_stretches_its_items() {
        let row = |align: Option<&str>| VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: align.map(Into::into),
                width: Some("300px".into()),
                height: Some("200px".into()),
                ..Style::default()
            },
            children: vec![filled(
                2,
                "#ff0000",
                Style {
                    width: Some("50px".into()),
                    ..Style::default()
                },
                vec![text_node(20, "Nav")],
            )],
            ..VNode::default()
        };
        for align in [None, Some("stretch")] {
            let nav = filled_rect(&filled_rects(row(align)), Color32::from_rgb(255, 0, 0));
            assert!((nav.height() - 200.0).abs() < 0.5, "{align:?}: {nav:?}");
        }
        let nav = filled_rect(
            &filled_rects(row(Some("center"))),
            Color32::from_rgb(255, 0, 0),
        );
        assert!(nav.height() < 50.0, "{nav:?}");
    }

    /// DownloadManager's window nav: a flex column whose buttons stretch
    /// across it (the open item's grey runs the nav's width, not its
    /// words'), and the open item's `border: none; border-left: 3px solid`
    /// draws its 3-point blue bar down the item's left edge.
    #[test]
    fn a_flex_columns_buttons_fill_it_and_keep_a_side_border() {
        let item = VNode {
            id: 2,
            tag: "button".into(),
            style: Style {
                display: Some("flex".into()),
                background_color: Some("#e6e6e6".into()),
                border: Some("none".into()),
                border_width: Some("0px 0px 0px 3px".into()),
                border_color: Some("currentcolor currentcolor currentcolor #0078d7".into()),
                color: Some("#000".into()),
                ..Style::default()
            },
            children: vec![text_node(20, "Downloads")],
            ..VNode::default()
        };
        let nav = filled(
            1,
            "#f3f3f3",
            Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("160px".into()),
                ..Style::default()
            },
            vec![item],
        );
        let rects = filled_rects(nav);
        let column = filled_rect(&rects, Color32::from_rgb(0xf3, 0xf3, 0xf3));
        let row = filled_rect(&rects, Color32::from_rgb(0xe6, 0xe6, 0xe6));
        assert!((column.width() - 160.0).abs() < 0.5, "{column:?}");
        assert!(
            (row.width() - column.width()).abs() < 0.5,
            "{row:?} in {column:?}"
        );
        let bar = filled_rect(&rects, Color32::from_rgb(0x00, 0x78, 0xd7));
        assert!((bar.width() - 3.0).abs() < 0.5, "{bar:?}");
        assert!((bar.left() - row.left()).abs() < 0.5, "{bar:?} {row:?}");
    }

    /// DownloadManager's window nav item: a flex row (`align-items:
    /// center`, `padding: 9px 12px 9px 9px`) of a glyph and a 12-point
    /// label is its padding and its line tall, 34 points as in TIDAL, not
    /// egui's 28-point row plus padding.
    #[test]
    fn a_centred_flex_row_is_as_tall_as_its_words() {
        let span = |id: u64, text: &str| VNode {
            id,
            tag: "span".into(),
            children: vec![text_node(id * 10, text)],
            ..VNode::default()
        };
        let item = VNode {
            id: 2,
            tag: "button".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("center".into()),
                gap: Some("10px".into()),
                padding: Some("9px 12px 9px 9px".into()),
                font_size: Some("12px".into()),
                background_color: Some("#e6e6e6".into()),
                ..Style::default()
            },
            children: vec![span(3, "v"), span(4, "Downloads")],
            ..VNode::default()
        };
        let nav = filled(
            1,
            "#f3f3f3",
            Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("160px".into()),
                ..Style::default()
            },
            vec![item],
        );
        let content = VNode {
            id: 9,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                width: Some("500px".into()),
                height: Some("400px".into()),
                ..Style::default()
            },
            children: vec![nav],
            ..VNode::default()
        };
        let rects = filled_rects_app(content);
        let row = filled_rect(&rects, Color32::from_rgb(0xe6, 0xe6, 0xe6));
        // Its padding and one line of the test's 12-point face (about 14),
        // not a 28-point row: 46 before.
        assert!((30.0..36.0).contains(&row.height()), "{row:?}");
    }

    /// DownloadManager's empty queue: a plain block with `text-align:
    /// center` is as wide as its column, and its words stand in the middle.
    #[test]
    fn a_centred_block_takes_its_columns_width_and_centres_its_words() {
        let note = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                text_align: Some("center".into()),
                ..Style::default()
            },
            children: vec![text_node(3, "Queue is empty.")],
            ..VNode::default()
        };
        let body = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("400px".into()),
                ..Style::default()
            },
            children: vec![note],
            ..VNode::default()
        };
        plugin_dom::test_viewport([800.0, 600.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Prepend,
                nodes: vec![body],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut words = None;
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "main", Position::Prepend);
            });
            out.textures_delta.clear();
            words = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            });
        }
        plugin_dom::test_overlay(None);
        let words = words.expect("the words are drawn");
        assert!(
            (words.center().x - 200.0).abs() < 2.0,
            "centred in the 400-point column: {words:?}"
        );
    }

    /// Words drawn and where, and filled boxes and where.
    type Parts = (Vec<(String, Rect)>, Vec<(Color32, Rect)>);

    /// The words and the filled boxes `node` draws in the app's `main`
    /// (1200 x 800), after a few frames for sizes kept from the last one.
    fn drawn_parts(node: VNode) -> Parts {
        plugin_dom::test_viewport([1200.0, 800.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Prepend,
                nodes: vec![node],
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let (mut words, mut boxes) = (Vec::new(), Vec::new());
        for _ in 0..6 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "main", Position::Prepend);
            });
            out.textures_delta.clear();
            fn walk(shape: &egui::Shape, out: &mut Parts) {
                match shape {
                    egui::Shape::Text(t) => out.0.push((
                        t.galley.text().to_string(),
                        t.galley.rect.translate(t.pos.to_vec2()),
                    )),
                    egui::Shape::Rect(r) if r.fill.a() > 0 => out.1.push((r.fill, r.rect)),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    _ => {}
                }
            }
            let mut parts = (Vec::new(), Vec::new());
            for s in &out.shapes {
                walk(&s.shape, &mut parts);
            }
            (words, boxes) = parts;
        }
        plugin_dom::test_overlay(None);
        (words, boxes)
    }

    fn words_at(words: &[(String, Rect)], text: &str) -> Rect {
        words
            .iter()
            .find(|(t, _)| t == text)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("{text:?} not drawn: {words:?}"))
    }

    fn block_of(id: u64, tag: &str, style: Style, text: &str) -> VNode {
        VNode {
            id,
            tag: tag.into(),
            style,
            children: vec![text_node(id * 10, text)],
            ..VNode::default()
        }
    }

    /// A flex row that centres its items (`align-items: center`) puts the
    /// shorter ones in its middle, beside a tall one, as Chromium does: a
    /// growing column of words beside a 200-point picture (betterFullscreen's
    /// header, whose song words hung from the picture's top), and a plain
    /// block of words that does not grow.
    #[test]
    fn a_centring_row_puts_its_shorter_items_in_its_middle() {
        let art = |id: u64, colour: &str| {
            filled(
                id,
                colour,
                Style {
                    width: Some("200px".into()),
                    height: Some("200px".into()),
                    ..Style::default()
                },
                vec![],
            )
        };
        let row = |id: u64, children: Vec<VNode>| VNode {
            id,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("center".into()),
                gap: Some("24px".into()),
                width: Some("900px".into()),
                ..Style::default()
            },
            children,
            ..VNode::default()
        };
        let info = VNode {
            id: 3,
            tag: "div".into(),
            style: Style {
                flex: Some("1".into()),
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                min_width: Some("0".into()),
                ..Style::default()
            },
            children: vec![
                block_of(4, "h1", Style::default(), "Song title"),
                block_of(5, "div", Style::default(), "Artist name"),
            ],
            ..VNode::default()
        };
        let plain = block_of(7, "div", Style::default(), "Plain words");
        let page = VNode {
            id: 100,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("40px".into()),
                ..Style::default()
            },
            children: vec![
                row(1, vec![art(2, "#ff0000"), info]),
                row(6, vec![art(8, "#0000ff"), plain]),
            ],
            ..VNode::default()
        };
        let (words, boxes) = drawn_parts(page);
        let red = filled_rect(&boxes, Color32::from_rgb(255, 0, 0));
        let title = words_at(&words, "Song title");
        let artist = words_at(&words, "Artist name");
        let middle = (title.top() + artist.bottom()) / 2.0;
        assert!(
            (middle - red.center().y).abs() < 3.0,
            "the growing column's words in the row's middle ({}): {title:?} {artist:?}",
            red.center().y
        );
        let blue = filled_rect(&boxes, Color32::from_rgb(0, 0, 255));
        let plain = words_at(&words, "Plain words");
        assert!(
            (plain.center().y - blue.center().y).abs() < 3.0,
            "the plain block's words in the row's middle ({}): {plain:?}",
            blue.center().y
        );
    }

    /// A flex column that centres its items (`align-items: center`) puts
    /// each block, as wide as what it holds, in its middle, and
    /// `justify-content: center` puts them all in the middle of its height:
    /// betterFullscreen's "No lyrics available" under its note symbol, in
    /// the middle of the lyrics area (the words sat at the column's left
    /// edge).
    #[test]
    fn a_centring_column_puts_its_blocks_in_its_middle() {
        let note = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                flex: Some("1".into()),
                gap: Some("24px".into()),
                ..Style::default()
            },
            children: vec![
                block_of(
                    3,
                    "div",
                    Style {
                        font_size: Some("40px".into()),
                        ..Style::default()
                    },
                    "♪",
                ),
                block_of(4, "div", Style::default(), "No lyrics available"),
            ],
            ..VNode::default()
        };
        let area = filled(
            1,
            "#00ff00",
            Style {
                display: Some("flex".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                width: Some("600px".into()),
                height: Some("300px".into()),
                ..Style::default()
            },
            vec![note],
        );
        let (words, boxes) = drawn_parts(area);
        let area = filled_rect(&boxes, Color32::from_rgb(0, 255, 0));
        let symbol = words_at(&words, "♪");
        let line = words_at(&words, "No lyrics available");
        for w in [symbol, line] {
            assert!(
                (w.center().x - area.center().x).abs() < 3.0,
                "in the middle of the 600-point area ({}): {w:?}",
                area.center().x
            );
        }
        let middle = (symbol.top() + line.bottom()) / 2.0;
        assert!(
            (middle - area.center().y).abs() < 4.0,
            "the pair in the middle of its height ({}): {symbol:?} {line:?}",
            area.center().y
        );
    }

    /// A `height: 100%` is a share of its containing box's definite height,
    /// however tall (it was a share of at most 400 points): a fullscreen
    /// view's column fills its 600-point player, and the growing lyrics
    /// area under its header puts its note in its own middle
    /// (betterFullscreen's "No lyrics available" sat under the header).
    #[test]
    fn a_percent_height_is_a_share_of_its_containers_height() {
        let note = VNode {
            id: 5,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                flex: Some("1".into()),
                ..Style::default()
            },
            children: vec![block_of(6, "div", Style::default(), "Nothing here")],
            ..VNode::default()
        };
        let lyrics = filled(
            4,
            "#00ff00",
            Style {
                flex: Some("1".into()),
                display: Some("flex".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                min_height: Some("0".into()),
                ..Style::default()
            },
            vec![note],
        );
        let header = filled(
            3,
            "#ff0000",
            Style {
                width: Some("100px".into()),
                height: Some("100px".into()),
                ..Style::default()
            },
            vec![],
        );
        let content = filled(
            2,
            "#0000ff",
            Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                height: Some("100%".into()),
                padding: Some("20px".into()),
                gap: Some("20px".into()),
                ..Style::default()
            },
            vec![header, lyrics],
        );
        let player = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("800px".into()),
                height: Some("600px".into()),
                ..Style::default()
            },
            children: vec![content],
            ..VNode::default()
        };
        let (words, boxes) = drawn_parts(player);
        let content = filled_rect(&boxes, Color32::from_rgb(0, 0, 255));
        assert!(
            (content.height() - 600.0).abs() < 2.0,
            "the column fills the player: {content:?}"
        );
        let area = filled_rect(&boxes, Color32::from_rgb(0, 255, 0));
        assert!(
            (area.bottom() - 580.0).abs() < 2.0,
            "the lyrics area runs to the column's padding: {area:?}"
        );
        let line = words_at(&words, "Nothing here");
        assert!(
            (line.center().y - area.center().y).abs() < 3.0,
            "in the middle of the lyrics area ({}): {line:?}",
            area.center().y
        );
        assert!(
            (line.center().x - area.center().x).abs() < 3.0,
            "and of its width ({}): {line:?}",
            area.center().x
        );
    }

    /// `align-items: flex-end` puts a row's shorter items at its foot and a
    /// column's items at its right; `justify-content: space-between` puts a
    /// row's first item at its start, its last at its end and shares the
    /// rest between them, in the app as in a plugin window.
    #[test]
    fn flex_end_and_space_between_place_items_as_css_does() {
        let tall = filled(
            2,
            "#ff0000",
            Style {
                width: Some("100px".into()),
                height: Some("120px".into()),
                ..Style::default()
            },
            vec![],
        );
        let foot = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("flex-end".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            children: vec![tall, block_of(3, "div", Style::default(), "At the foot")],
            ..VNode::default()
        };
        let right = filled(
            4,
            "#00ff00",
            Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                align_items: Some("flex-end".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            vec![block_of(5, "div", Style::default(), "At the right")],
        );
        let spread = filled(
            6,
            "#0000ff",
            Style {
                display: Some("flex".into()),
                justify_content: Some("space-between".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            vec![
                block_of(7, "span", Style::default(), "First"),
                block_of(8, "span", Style::default(), "Middle"),
                block_of(9, "span", Style::default(), "Last"),
            ],
        );
        let page = VNode {
            id: 100,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("30px".into()),
                ..Style::default()
            },
            children: vec![foot, right, spread],
            ..VNode::default()
        };
        let (words, boxes) = drawn_parts(page);
        let red = filled_rect(&boxes, Color32::from_rgb(255, 0, 0));
        let at_foot = words_at(&words, "At the foot");
        assert!(
            (at_foot.bottom() - red.bottom()).abs() < 3.0,
            "at the row's foot ({}): {at_foot:?}",
            red.bottom()
        );
        let green = filled_rect(&boxes, Color32::from_rgb(0, 255, 0));
        let at_right = words_at(&words, "At the right");
        assert!(
            (at_right.right() - green.right()).abs() < 3.0,
            "at the column's right ({}): {at_right:?}",
            green.right()
        );
        let blue = filled_rect(&boxes, Color32::from_rgb(0, 0, 255));
        let (first, middle, last) = (
            words_at(&words, "First"),
            words_at(&words, "Middle"),
            words_at(&words, "Last"),
        );
        assert!(
            (first.left() - blue.left()).abs() < 3.0,
            "{first:?} {blue:?}"
        );
        assert!(
            (last.right() - blue.right()).abs() < 3.0,
            "{last:?} {blue:?}"
        );
        let before = middle.left() - first.right();
        let after = last.left() - middle.right();
        assert!(
            (before - after).abs() < 3.0 && before > 50.0,
            "the room shared out between them: {first:?} {middle:?} {last:?}"
        );
    }

    /// `align-self` places one flex item across its line against its
    /// container's `align-items`, as CSS does: in a row that starts its
    /// items, one in the row's middle and one at its foot; in a row that
    /// centres them, one at its top; in a column that stretches its items,
    /// one in the middle of the column's width and one at its right. Every
    /// item followed its container (`align-self` never reached the layout).
    #[test]
    fn align_self_places_an_item_against_its_containers_alignment() {
        let own = |id: u64, align: &str, text: &str| {
            block_of(
                id,
                "div",
                Style {
                    align_self: Some(align.into()),
                    ..Style::default()
                },
                text,
            )
        };
        let tall = |id: u64, colour: &str| {
            filled(
                id,
                colour,
                Style {
                    width: Some("100px".into()),
                    height: Some("120px".into()),
                    ..Style::default()
                },
                vec![],
            )
        };
        let starts = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("flex-start".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            children: vec![
                tall(2, "#ff0000"),
                own(3, "center", "In the middle"),
                own(4, "flex-end", "At the foot"),
            ],
            ..VNode::default()
        };
        let centres = VNode {
            id: 5,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("center".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            children: vec![tall(6, "#0000ff"), own(7, "flex-start", "At the top")],
            ..VNode::default()
        };
        let column = filled(
            8,
            "#00ff00",
            Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("500px".into()),
                ..Style::default()
            },
            vec![
                own(9, "center", "Centred"),
                own(10, "flex-end", "On the right"),
            ],
        );
        let page = VNode {
            id: 100,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("30px".into()),
                ..Style::default()
            },
            children: vec![starts, centres, column],
            ..VNode::default()
        };
        let (words, boxes) = drawn_parts(page);
        let red = filled_rect(&boxes, Color32::from_rgb(255, 0, 0));
        let middle = words_at(&words, "In the middle");
        assert!(
            (middle.center().y - red.center().y).abs() < 3.0,
            "in the row's middle ({}): {middle:?}",
            red.center().y
        );
        let foot = words_at(&words, "At the foot");
        assert!(
            (foot.bottom() - red.bottom()).abs() < 3.0,
            "at the row's foot ({}): {foot:?}",
            red.bottom()
        );
        let blue = filled_rect(&boxes, Color32::from_rgb(0, 0, 255));
        let top = words_at(&words, "At the top");
        assert!(
            (top.top() - blue.top()).abs() < 3.0,
            "at the centring row's top ({}): {top:?}",
            blue.top()
        );
        let green = filled_rect(&boxes, Color32::from_rgb(0, 255, 0));
        let centred = words_at(&words, "Centred");
        assert!(
            (centred.center().x - green.center().x).abs() < 3.0,
            "in the column's middle ({}): {centred:?}",
            green.center().x
        );
        let right = words_at(&words, "On the right");
        assert!(
            (right.right() - green.right()).abs() < 3.0,
            "at the column's right ({}): {right:?}",
            green.right()
        );
    }

    /// element-hider's own menu listens for clicks (its document listener
    /// reaches it) and its "Hide This Element" item for `mouseenter`, which
    /// rings the element it would hide. The plugins hear that the pointer is
    /// over the item, though the menu round it is the widget egui counts as
    /// hovered, with the boxes of both.
    #[test]
    fn the_pointer_is_over_an_item_inside_a_box_that_listens_too() {
        let item = VNode {
            id: 2,
            tag: "button".into(),
            listens: vec!["click".into(), "mouseenter".into(), "mouseleave".into()],
            style: Style {
                display: Some("flex".into()),
                width: Some("100%".into()),
                padding: Some("8px 16px".into()),
                ..Style::default()
            },
            children: vec![text(102, "Hide This Element")],
            ..VNode::default()
        };
        let menu = VNode {
            id: 1,
            tag: "div".into(),
            listens: vec!["click".into()],
            style: Style {
                position: Some("fixed".into()),
                left: Some("300px".into()),
                top: Some("100px".into()),
                min_width: Some("180px".into()),
                padding: Some("8px 0".into()),
                background_color: Some("#2a2a2a".into()),
                z_index: Some("999999".into()),
                ..Style::default()
            },
            children: vec![item],
            ..VNode::default()
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![menu],
            }],
            hover: true,
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let _ = plugin_dom::take_test_events();
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                events: vec![egui::Event::PointerMoved(egui::pos2(340.0, 120.0))],
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| floating(ui));
            out.textures_delta.clear();
            plugin_dom::end_frame(&ctx);
        }
        let mut over = plugin_dom::take_test_events();
        over.retain(|e| e.kind == "hover");
        plugin_dom::test_overlay(None);
        let last = over.pop().expect("the pointer is over the item");
        assert_eq!(last.target, DomTarget::Node(102), "the item's text");
        assert!(over.iter().all(|e| e.target != last.target), "{over:?}");
        assert_eq!(last.data["clientX"], json!(340.0));
        let boxes = last.data["boxes"].as_array().unwrap();
        let ids: Vec<_> = boxes.iter().map(|b| b[0].as_u64().unwrap()).collect();
        assert_eq!(ids, [102, 2, 1]);
        assert_eq!((&boxes[2][1], &boxes[2][2]), (&json!(300.0), &json!(100.0)));
    }

    /// A card that opens on a click, with a picture and a button laid over
    /// it: a click on the button is the button's, as what is drawn last is
    /// on top. It went to the picture under it.
    #[test]
    fn a_click_goes_to_the_button_laid_over_a_picture_in_a_card() {
        let over = |id, tag: &str, at: &str, size: &str, color: &str| VNode {
            id,
            tag: tag.into(),
            listens: vec!["click".into()],
            style: Style {
                position: Some("absolute".into()),
                left: Some(at.into()),
                top: Some(at.into()),
                width: Some(size.into()),
                height: Some(size.into()),
                background_color: Some(color.into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let card = VNode {
            children: vec![
                over(2, "div", "0px", "200px", "#336699"),
                over(3, "button", "80px", "40px", "#ffffff"),
            ],
            ..over(1, "div", "100px", "200px", "#222222")
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![card],
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let _ = plugin_dom::take_test_events();
        let clicked = |at: Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![],
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
            ] {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                    events,
                    ..egui::RawInput::default()
                };
                let mut out = ctx.run_ui(input, |ui| floating(ui));
                out.textures_delta.clear();
                plugin_dom::end_frame(&ctx);
            }
            let mut events = plugin_dom::take_test_events();
            events.retain(|e| e.kind == "click");
            events.into_iter().map(|e| e.target).collect::<Vec<_>>()
        };
        let button = clicked(egui::pos2(200.0, 200.0));
        let picture = clicked(egui::pos2(120.0, 120.0));
        plugin_dom::test_overlay(None);
        assert_eq!(button, [DomTarget::Node(3)]);
        assert_eq!(picture, [DomTarget::Node(2)]);
    }

    /// What came of input over a page of plugin elements ([`played`]).
    struct Played {
        ctx: egui::Context,
        /// What the last frame showed.
        out: egui::FullOutput,
        /// The element the pointer is on.
        over: Option<DomTarget>,
        /// What plugins were sent.
        events: Vec<crate::luna::dom::DomEvent>,
    }

    /// `nodes` in the window's body, a frame for each of `frames`.
    fn played(nodes: serde_json::Value, frames: Vec<Vec<egui::Event>>) -> Played {
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            hover: true,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: serde_json::from_value(nodes).unwrap(),
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let _ = plugin_dom::take_test_events();
        let mut out = egui::FullOutput::default();
        for (i, events) in frames.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                time: Some(i as f64 * 0.1),
                events,
                ..egui::RawInput::default()
            };
            out = ctx.run_ui(input, |ui| floating(ui));
            out.textures_delta.clear();
            plugin_dom::end_frame(&ctx);
        }
        let over = plugin_dom::test_hover();
        plugin_dom::test_overlay(None);
        Played {
            ctx,
            out,
            over,
            events: plugin_dom::take_test_events(),
        }
    }

    const LEFT: egui::PointerButton = egui::PointerButton::Primary;

    /// The frames of a click at `at` with `button`, by a pointer that comes
    /// there first, or by a `touch`.
    fn click_at(at: Pos2, button: egui::PointerButton, touch: bool) -> Vec<Vec<egui::Event>> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let there = egui::Event::PointerMoved(at);
        if touch {
            return vec![vec![], vec![], vec![there, press(true)], vec![press(false)]];
        }
        vec![
            vec![],
            vec![],
            vec![there],
            vec![],
            vec![press(true)],
            vec![press(false)],
        ]
    }

    /// `nodes` in the window's body, clicked at `at`: the element under the
    /// pointer, and the clicks plugins were sent.
    fn pointed_at(
        nodes: serde_json::Value,
        at: Pos2,
    ) -> (Option<DomTarget>, Vec<crate::luna::dom::DomEvent>) {
        let mut done = played(nodes, click_at(at, LEFT, false));
        done.events.retain(|e| e.kind == "click");
        (done.over, done.events)
    }

    /// A panel at 100, 100 that hears `kinds`, with `held` in it.
    fn panel(kinds: &[&str], held: serde_json::Value) -> serde_json::Value {
        json!([{
            "id": 1, "tag": "div", "listens": kinds, "attrs": [["title", "The panel"]],
            "style": {
                "position": "fixed", "left": "100px", "top": "100px",
                "width": "300px", "height": "200px",
            },
            "children": [held],
        }])
    }

    /// A click in a field of a panel that hears clicks (a dialog's card that
    /// stops them, any panel once a script listens on the document) leaves
    /// the focus there, a touch too, and what is typed next is the field's.
    /// The focus went to the panel with the release.
    #[test]
    fn a_field_in_a_panel_that_hears_clicks_keeps_the_focus() {
        let at = egui::pos2(150.0, 115.0);
        let mut typed = Vec::new();
        for kind in ["click", "dblclick", "contextmenu"] {
            for touch in [false, true] {
                let field = json!({
                    "id": 2, "tag": "input", "listens": [kind],
                    "style": { "width": "200px", "height": "30px" },
                });
                let mut frames = click_at(at, LEFT, touch);
                frames.push(vec![egui::Event::Text("z".into())]);
                let done = played(panel(&[kind], field), frames);
                let input = done.events.iter().find(|e| e.kind == "input");
                typed.push(input.map(|e| e.data["value"].clone()));
            }
        }
        assert_eq!(typed, vec![Some(json!("z")); 6]);
    }

    /// A list and a colour box in such a panel open under a click. They
    /// could not be opened.
    #[test]
    fn a_list_in_a_panel_that_hears_clicks_opens() {
        let list = json!({
            "id": 2, "tag": "select", "value": "a", "listens": ["click"],
            "style": { "width": "120px", "height": "30px" },
            "children": [
                { "id": 3, "tag": "option", "attrs": [["value", "a"]], "text": "First" },
                { "id": 4, "tag": "option", "attrs": [["value", "b"]], "text": "Second" },
            ],
        });
        let colour = json!({
            "id": 2, "tag": "input", "value": "#ff0000", "listens": ["click"],
            "attrs": [["type", "color"]],
            "style": { "width": "60px", "height": "30px" },
        });
        let open = [list, colour].map(|control| {
            let click = click_at(egui::pos2(115.0, 112.0), LEFT, false);
            let done = played(panel(&["click"], control), click);
            egui::Popup::is_any_open(&done.ctx)
        });
        assert_eq!(open, [true, true]);
    }

    /// A row that hears one kind of click does not keep the others from what
    /// is in it: a button in a row with a menu of its own (`contextmenu`) is
    /// clicked, and a right-click on something in a row that is clicked goes
    /// there. Both were lost.
    #[test]
    fn a_click_reaches_what_hears_it_in_a_row_that_hears_another() {
        let heard = [
            ("contextmenu", "click", LEFT),
            ("click", "contextmenu", egui::PointerButton::Secondary),
        ]
        .map(|(row, own, button)| {
            [false, true].map(|touch| {
                let held = json!({
                    "id": 2, "tag": "div", "listens": [own, row],
                    "style": { "width": "80px", "height": "30px" },
                });
                let frames = click_at(egui::pos2(120.0, 115.0), button, touch);
                let mut done = played(panel(&[row], held), frames);
                done.events.retain(|e| e.kind == own);
                let to = done.events.into_iter().map(|e| e.target);
                to.collect::<Vec<_>>()
            })
        });
        let there = || vec![DomTarget::Node(2)];
        assert_eq!(heard, [[there(), there()], [there(), there()]]);
    }

    /// A button in a panel that hears clicks shows its hand and its title,
    /// and only its own: the page shows the title of the innermost element
    /// that has one. The panel's was shown, or both, and no hand.
    #[test]
    fn a_button_in_a_panel_shows_its_own_hand_and_title() {
        fn words(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(all) => all.iter().for_each(|s| words(s, out)),
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let shown = [&["click"][..], &[]].map(|kinds| {
            let button = json!({
                "id": 2, "tag": "button", "listens": ["click"],
                "attrs": [["title", "The button"]],
                "style": { "width": "80px", "height": "30px" },
            });
            let mut frames = vec![Vec::new(); 14];
            frames[2] = vec![egui::Event::PointerMoved(egui::pos2(120.0, 115.0))];
            let done = played(panel(kinds, button), frames);
            let mut titles = Vec::new();
            for s in &done.out.shapes {
                words(&s.shape, &mut titles);
            }
            (done.out.platform_output.cursor_icon, titles)
        });
        let own = || {
            (
                egui::CursorIcon::PointingHand,
                vec!["The button".to_string()],
            )
        };
        assert_eq!(shown, [own(), own()]);
    }

    /// A click on the words of a label goes to the plugins, whether or not
    /// one listens for it: the page ticks the box in the label (or the one
    /// it names) for it, as a browser does. A label with neither is just
    /// words.
    #[test]
    fn a_click_on_a_labels_words_is_one_on_its_box() {
        let ticked = json!([{ "id": 3, "tag": "input", "attrs": [["type", "checkbox"]] }]);
        let clicked = [
            json!({ "children": ticked }),
            json!({ "attrs": [["for", "box"]] }),
            json!({}),
        ]
        .map(|mut label| {
            label["id"] = json!(2);
            label["tag"] = json!("label");
            label["style"] = json!({ "display": "block", "width": "200px", "height": "30px" });
            let (_, events) = pointed_at(panel(&[], label), egui::pos2(250.0, 115.0));
            events.into_iter().map(|e| e.target).collect::<Vec<_>>()
        });
        let label = || vec![DomTarget::Node(2)];
        assert_eq!(clicked, [label(), label(), vec![]]);
    }

    /// A stack of notices over the whole window lets the pointer through
    /// (`pointer-events: none`), its notices take it (`auto`): a button in
    /// one is clicked, and beside them the window is.
    #[test]
    fn a_button_in_a_layer_that_lets_the_pointer_through_is_clicked() {
        let page = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "0px", "top": "0px", "right": "0px",
                "bottom": "0px", "pointer-events": "none",
            },
            "children": [{
                "id": 2, "tag": "div",
                "style": {
                    "position": "absolute", "left": "500px", "top": "100px",
                    "width": "200px", "height": "50px", "pointer-events": "auto",
                },
                "children": [{
                    "id": 3, "tag": "button", "listens": ["click"],
                    "style": { "width": "80px", "height": "30px" },
                }],
            }],
        }]);
        let mut frames = click_at(egui::pos2(520.0, 115.0), LEFT, false);
        frames.push(vec![egui::Event::PointerMoved(egui::pos2(300.0, 300.0))]);
        frames.extend([vec![], vec![]]);
        let mut done = played(page, frames);
        done.events.retain(|e| e.kind == "click");
        let clicked: Vec<_> = done.events.into_iter().map(|e| e.target).collect();
        assert_eq!(clicked, [DomTarget::Node(3)]);
        let on_top = done.ctx.layer_id_at(egui::pos2(300.0, 300.0));
        assert_eq!(on_top, Some(egui::LayerId::background()));
    }

    /// The pointer that comes onto an element in the middle of a drag says
    /// which button is held: a list marks the rows a drag goes over. It said
    /// none.
    #[test]
    fn coming_onto_an_element_in_a_drag_tells_the_button_held() {
        let row = json!({
            "id": 2, "tag": "div", "listens": ["mouseenter"],
            "style": { "width": "80px", "height": "30px" },
        });
        let mut frames = click_at(egui::pos2(700.0, 400.0), LEFT, false);
        let there = egui::pos2(120.0, 115.0);
        frames.insert(5, vec![egui::Event::PointerMoved(there)]);
        let done = played(panel(&[], row), frames);
        let mut held = done.events;
        held.retain(|e| e.kind == "hover" && e.target == DomTarget::Node(2));
        let held: Vec<_> = held.iter().map(|e| e.data["buttons"].clone()).collect();
        assert_eq!(held, [json!(1)]);
    }

    /// The `pointerup` and `mouseup` of a release come before its click, as
    /// in a browser: a script that ends a drag there knows at the click
    /// whether there was one. They came after it.
    #[test]
    fn a_click_comes_after_the_end_of_its_press() {
        let kinds = [
            "pointerdown",
            "mousedown",
            "pointerup",
            "mouseup",
            "click",
            "dblclick",
        ];
        let held = json!({
            "id": 2, "tag": "div", "listens": kinds,
            "style": { "width": "80px", "height": "30px" },
        });
        let mut frames = click_at(egui::pos2(120.0, 115.0), LEFT, false);
        frames.extend(frames[4..].to_vec());
        let done = played(panel(&[], held), frames);
        let mut heard: Vec<_> = done.events.iter().map(|e| e.kind.as_str()).collect();
        heard.retain(|k| kinds.contains(k));
        let mut twice = [&kinds[..5], &kinds[..5]].concat();
        twice.push("dblclick");
        assert_eq!(heard, twice);
    }

    /// Lines in a box that a `transform` scrolls (a karaoke view's, each
    /// seeking on a click): a click is the line's that is shown there. It
    /// was looked for where the lines were before they moved.
    #[test]
    fn a_click_goes_to_the_line_a_transform_moved_there() {
        let line = |id: u64| {
            json!({
                "id": id, "tag": "div", "listens": ["click"],
                "style": { "width": "200px", "height": "30px" },
            })
        };
        let view = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "100px", "top": "100px",
                "width": "200px", "height": "60px", "overflow": "hidden",
            },
            "children": [{
                "id": 2, "tag": "div",
                "style": { "transform": "translateY(-60px)" },
                "children": [line(3), line(4), line(5), line(6)],
            }],
        }]);
        let clicked = [115.0, 145.0, 175.0].map(|y| {
            let (_, events) = pointed_at(view.clone(), egui::pos2(150.0, y));
            events.into_iter().map(|e| e.target).collect::<Vec<_>>()
        });
        assert_eq!(
            clicked,
            [vec![DomTarget::Node(5)], vec![DomTarget::Node(6)], vec![]]
        );
    }

    /// The pointer finds what an element holds beside its own box (a submenu
    /// at a menu's edge, which its script closes once the pointer is on
    /// neither) and in a layer that lets it through (a notice), unless
    /// something lies over it there.
    #[test]
    fn the_pointer_finds_what_lies_beside_a_panels_box() {
        let page = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "100px", "top": "100px",
                "width": "120px", "height": "90px",
            },
            "children": [{
                "id": 2, "tag": "div",
                "style": { "position": "relative", "width": "120px", "height": "30px" },
                "children": [{
                    "id": 3, "tag": "div",
                    "style": {
                        "position": "absolute", "left": "100%", "top": "0px",
                        "width": "100px", "height": "60px",
                    },
                }],
            }],
        }, {
            "id": 4, "tag": "div",
            "style": {
                "position": "fixed", "left": "280px", "top": "100px",
                "width": "100px", "height": "30px",
            },
        }, {
            "id": 5, "tag": "div",
            "style": {
                "position": "fixed", "left": "0px", "top": "0px", "right": "0px",
                "bottom": "0px", "pointer-events": "none",
            },
            "children": [{
                "id": 6, "tag": "div",
                "style": {
                    "position": "absolute", "left": "500px", "top": "100px",
                    "width": "100px", "height": "50px", "pointer-events": "auto",
                },
            }],
        }]);
        let over = [
            (250.0, 145.0),
            (300.0, 115.0),
            (550.0, 120.0),
            (700.0, 700.0),
        ]
        .map(|(x, y)| pointed_at(page.clone(), egui::pos2(x, y)).0);
        assert_eq!(
            over,
            [
                Some(DomTarget::Node(3)),
                Some(DomTarget::Node(4)),
                Some(DomTarget::Node(6)),
                Some(DomTarget::Host(String::new())),
            ]
        );
    }

    /// The margins round an element are not it: a click there is the box's
    /// round it (an overlay that closes under one), and an event on the
    /// element says where it is itself.
    #[test]
    fn a_click_in_the_margin_is_not_the_elements() {
        let page = json!([{
            "id": 1, "tag": "div", "listens": ["click"],
            "style": {
                "position": "fixed", "left": "0px", "top": "0px",
                "width": "400px", "height": "300px",
            },
            "children": [{
                "id": 2, "tag": "div", "listens": ["click"],
                "style": { "margin": "40px", "width": "100px", "height": "50px" },
            }],
        }]);
        let clicked = [(20.0, 65.0), (90.0, 65.0)].map(|(x, y)| {
            let (_, events) = pointed_at(page.clone(), egui::pos2(x, y));
            events
                .into_iter()
                .map(|e| (e.target, e.data["rect"].clone()))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            clicked,
            [
                vec![(DomTarget::Node(1), json!([0.0, 0.0, 400.0, 300.0]))],
                vec![(DomTarget::Node(2), json!([40.0, 40.0, 100.0, 50.0]))],
            ]
        );
    }

    /// element-hider appends a 1-point divider and two `display: flex`,
    /// `width: 100%` buttons to TIDAL's context menu: they stack under its
    /// rows, the divider across the menu (less its margins) and the buttons
    /// as wide as the menu, one under the other. They sat side by side in a
    /// row, the divider not drawn.
    #[test]
    fn blocks_appended_to_a_menu_stack_and_fill_its_width() {
        let st = |f: &dyn Fn(&mut Style)| {
            let mut s = Style::default();
            f(&mut s);
            s
        };
        let divider = VNode {
            id: 1,
            tag: "div".into(),
            style: st(&|s| {
                s.height = Some("1px".into());
                s.background_color = Some("#444444".into());
                s.margin = Some("4px 8px".into());
            }),
            ..VNode::default()
        };
        let item = |id, label: &str| VNode {
            id,
            tag: "button".into(),
            style: st(&|s| {
                s.display = Some("flex".into());
                s.width = Some("100%".into());
                s.padding = Some("8px 16px".into());
                s.background_color = Some("#00ff00".into());
            }),
            children: vec![text(id + 100, label)],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "contextmenu".into(),
                position: Position::Append,
                nodes: vec![divider, item(2, "Hide This Element"), item(3, "Unhide All")],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(240.0, 400.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(240.0);
                        column(ui, "contextmenu", Position::Append);
                    },
                );
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let fills = |c: Color32| {
            shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == c => Some(r.rect),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let line = fills(Color32::from_rgb(0x44, 0x44, 0x44));
        assert_eq!(line.len(), 1, "the divider is drawn: {line:?}");
        assert!((line[0].width() - 224.0).abs() < 2.0, "{line:?}");
        assert!(line[0].height() <= 1.5, "{line:?}");
        let items = fills(Color32::from_rgb(0, 255, 0));
        assert_eq!(items.len(), 2, "{items:?}");
        for i in &items {
            assert!((i.width() - 240.0).abs() < 2.0, "{i:?}");
        }
        assert!(
            items[0].top() > line[0].bottom(),
            "{items:?} under {line:?}"
        );
        assert!(
            items[1].top() >= items[0].bottom() - 0.5,
            "stacked: {items:?}"
        );
    }

    /// tidal-genres' pills are `font-family: monospace, system-ui,
    /// sans-serif` spans: their text is drawn in the system's monospace
    /// face (Consolas on Windows), as a browser draws it, not in the app's
    /// own. A list with no installed family keeps the app's face.
    #[test]
    fn a_generic_monospace_family_draws_text_in_the_system_face() {
        let pill = |family: &str| VNode {
            id: 1,
            tag: "span".into(),
            style: Style {
                font_family: Some(family.into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 2,
                tag: "#text".into(),
                text: Some("R&B/Soul".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let families = |family: &str| {
            plugin_dom::test_overlay(Some(DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "main".into(),
                    position: Position::Prepend,
                    nodes: vec![pill(family)],
                }],
                ..DomOverlay::default()
            }));
            plugin_dom::test_font_families(&["Consolas"]);
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            let mono = fonts.families[&egui::FontFamily::Monospace].clone();
            fonts
                .families
                .insert(egui::FontFamily::Name("Consolas".into()), mono);
            ctx.set_fonts(fonts);
            let mut found = Vec::new();
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..egui::RawInput::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    inline(ui, "main", Position::Prepend);
                });
                out.textures_delta.clear();
                found = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == "R&B/Soul" => {
                            Some(t.galley.job.sections[0].format.font_id.family.clone())
                        }
                        _ => None,
                    })
                    .collect();
            }
            plugin_dom::test_overlay(None);
            found
        };
        assert_eq!(
            families("monospace, system-ui, sans-serif"),
            vec![egui::FontFamily::Name("Consolas".into())]
        );
        assert!(
            !families("system-ui, sans-serif").contains(&egui::FontFamily::Name("Consolas".into()))
        );
    }

    /// up-next's title and artist: two lines in a `flex-direction: column`
    /// box with no gap and `line-height: 1.3`, so each line is 1.3 times its
    /// font size tall (TIDAL: 16 points between a 12 and an 11 point line)
    /// and the box is as tall as the two together.
    #[test]
    fn line_height_sets_each_lines_height_and_a_flex_column_has_no_gap() {
        let line = |id, size: &str, block: bool| {
            let mut s = text(id, "Tears in the Rain");
            s.style.font_size = Some(size.into());
            s.style.white_space = Some("nowrap".into());
            if block {
                s.style.display = Some("block".into());
            }
            s
        };
        let column = |line_height: Option<&str>| VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                line_height: line_height.map(Into::into),
                ..Style::default()
            },
            children: vec![line(10, "12px", false), line(20, "11px", true)],
            ..VNode::default()
        };
        // egui lays rows out on whole points.
        let tall = drawn_size(column(Some("1.3")));
        assert!(
            (tall.y - (12.0 + 11.0) * 1.3).abs() < 2.5,
            "two lines of 1.3 em: {tall:?}"
        );
        let wide = drawn_size(column(Some("30px")));
        assert!((wide.y - 60.0).abs() < 2.5, "two 30-point lines: {wide:?}");
        // `normal` is the face's own height.
        let normal = drawn_size(column(Some("normal")));
        assert!(normal.y < 40.0, "{normal:?}");
        let double = drawn_size(column(Some("2")));
        assert!(
            (double.y - 46.0).abs() < 2.5,
            "two lines of 2 em: {double:?}"
        );
        // Lines shorter than the face's own row take only their height.
        let tight = drawn_size(column(Some("1")));
        assert!((tight.y - 23.0).abs() < 1.5, "two lines of 1 em: {tight:?}");
    }

    /// radiant-lyrics' words are `display: inline-block` spans in a `<p>`:
    /// they flow along a line and wrap at its width, not one per row.
    #[test]
    fn inline_block_children_of_a_block_flow_in_lines() {
        let words = |display: Option<&str>| VNode {
            id: 1,
            tag: "p".into(),
            style: Style {
                width: Some("200px".into()),
                ..Style::default()
            },
            children: (0..8)
                .map(|i| {
                    let mut w = text(10 + i, "word");
                    w.style.display = display.map(Into::into);
                    w
                })
                .collect(),
            ..VNode::default()
        };
        let flowing = drawn_size(words(Some("inline-block")));
        let stacked = drawn_size(words(None));
        assert!(flowing.y > 5.0, "{flowing:?}");
        assert!(
            flowing.y * 3.0 < stacked.y,
            "a few lines, not eight rows: {flowing:?} vs {stacked:?}"
        );
        assert!(flowing.x <= 201.0, "{flowing:?}");
        // One narrow line is not taller than a single word's row.
        let one = drawn_size(VNode {
            children: vec![{
                let mut w = text(10, "word");
                w.style.display = Some("inline-block".into());
                w
            }],
            ..words(None)
        });
        assert!(one.y < flowing.y, "{one:?} vs {flowing:?}");
    }

    /// A `" "` text node between two inline-block words is a space in the
    /// line (radiant-lyrics: "I won't leave", not "Iwon'tleave"); in a
    /// flex row it is nothing, as in a browser.
    #[test]
    fn white_space_between_inline_words_is_a_gap_only_in_a_line() {
        let space = |id| VNode {
            id,
            tag: "#text".into(),
            text: Some(" ".into()),
            ..VNode::default()
        };
        let line = |display: Option<&str>, spaced: bool| {
            let mut children = Vec::new();
            for i in 0..3 {
                let mut w = text(10 + i, "word");
                w.style.display = Some("inline-block".into());
                if spaced && i > 0 {
                    children.push(space(50 + i));
                }
                children.push(w);
            }
            VNode {
                id: 1,
                tag: "div".into(),
                style: Style {
                    display: display.map(Into::into),
                    ..Style::default()
                },
                children,
                ..VNode::default()
            }
        };
        // In a flex row, which sizes the line by what it holds.
        let words = |display, spaced| {
            let mut wrap = VNode {
                id: 2,
                tag: "div".into(),
                style: Style {
                    display: Some("flex".into()),
                    ..Style::default()
                },
                children: vec![line(display, spaced)],
                ..VNode::default()
            };
            wrap.children[0].id = 3;
            drawn_size(wrap)
        };
        let joined = words(None, false);
        let spaced = words(None, true);
        assert!(
            spaced.x > joined.x + 4.0,
            "two spaces in the line: {spaced:?} vs {joined:?}"
        );
        assert!((spaced.y - joined.y).abs() < 1.0, "still one line");
        let row = words(Some("flex"), false);
        let row_spaced = words(Some("flex"), true);
        assert!(
            (row.x - row_spaced.x).abs() < 0.5,
            "nothing in a flex row: {row_spaced:?} vs {row:?}"
        );
    }

    #[test]
    fn inline_lines_wrap_at_the_width_and_keep_spaces() {
        let w = |n: usize| vec![Some(40.0); n];
        // Five 40px words with 4px gaps: four fit in 180px (4*40+3*4=172).
        let lines = inline_lines(&w(5), &[false, true, true, true, true], 4.0, 180.0);
        assert_eq!(lines, vec![vec![0, 1, 2, 3], vec![4]]);
        // Without gaps five 40px boxes need 200px.
        let lines = inline_lines(&w(5), &[false; 5], 4.0, 200.0);
        assert_eq!(lines, vec![vec![0, 1, 2, 3, 4]]);
        // A box wider than the line is alone on its own.
        let lines = inline_lines(
            &[Some(40.0), Some(300.0), Some(40.0)],
            &[false; 3],
            0.0,
            100.0,
        );
        assert_eq!(lines, vec![vec![0], vec![1], vec![2]]);
        // Unknown widths: one line until they are measured.
        let lines = inline_lines(&[None, None], &[false, true], 4.0, 10.0);
        assert_eq!(lines, vec![vec![0, 1]]);
    }

    /// AltPlay's library table: `display: grid` with
    /// `grid-template-columns` puts its cells in rows of that many columns.
    #[test]
    fn grid_items_go_in_rows_of_their_columns() {
        let table = |display: &str| VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some(display.into()),
                width: Some("600px".into()),
                grid_template_columns: Some("40px repeat(2, minmax(0, 1fr))".into()),
                ..Style::default()
            },
            children: (0..6).map(|i| text(10 + i, "cell")).collect(),
            ..VNode::default()
        };
        let grid = drawn_size(table("grid"));
        let block = drawn_size(table("block"));
        assert!(grid.y > 5.0, "{grid:?}");
        assert!(
            grid.y * 2.5 < block.y,
            "two rows, not six: {grid:?} vs {block:?}"
        );
        assert!(grid.x <= 601.0, "{grid:?}");
        let cols = grid_columns(
            "40px repeat(2, minmax(0, 1fr))",
            600.0,
            10.0,
            16.0,
            [800.0, 600.0],
            &[],
        );
        assert_eq!(cols, Some(vec![40.0, 270.0, 270.0]));
        // `auto` tracks are as wide as their items beside an `fr` track,
        // and share the room among them without one.
        let cols = grid_columns(
            "auto 1fr auto",
            250.0,
            6.0,
            16.0,
            [800.0; 2],
            &[20.0, 0.0, 30.0],
        );
        assert_eq!(cols, Some(vec![20.0, 188.0, 30.0]));
        let cols = grid_columns("auto auto", 100.0, 0.0, 16.0, [800.0; 2], &[20.0, 40.0]);
        assert_eq!(cols, Some(vec![40.0, 60.0]));
    }

    /// AltPlay's library header: status, a `flex: 1` spacer, then Sync and
    /// close buttons, in a row of a set width. The spacer takes what the
    /// others leave, so the buttons stay inside the row.
    #[test]
    fn a_growing_spacer_leaves_room_for_the_items_after_it() {
        let row = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                width: Some("400px".into()),
                ..Style::default()
            },
            children: vec![
                text(2, "Not connected"),
                VNode {
                    id: 3,
                    tag: "div".into(),
                    style: Style {
                        flex: Some("1".into()),
                        ..Style::default()
                    },
                    ..VNode::default()
                },
                button(4, "Sync now"),
                button(5, "Close"),
            ],
            ..VNode::default()
        };
        let size = drawn_size(row);
        assert!(size.x > 100.0 && size.x <= 401.0, "{size:?}");
    }

    /// TIDAL's CSS sizes boxes `border-box`: a `width: 100%` field with
    /// padding stays inside its parent (AltPlay's library filter).
    #[test]
    fn a_share_width_includes_the_padding() {
        let page = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("300px".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 2,
                tag: "div".into(),
                style: Style {
                    width: Some("100%".into()),
                    padding: Some("0 30px".into()),
                    ..Style::default()
                },
                children: vec![text(3, "Filter")],
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let size = drawn_size(page);
        assert!(size.x > 100.0 && size.x <= 301.0, "{size:?}");
    }

    /// multipleplaylists' dialog: a card of `width: 90%; max-width: 500px`
    /// in a fixed backdrop that centres it. The card is 500 points wide, in
    /// the middle (it took 90% of the window).
    #[test]
    fn a_width_gives_way_to_max_width() {
        let card = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                width: Some("90%".into()),
                max_width: Some("500px".into()),
                background_color: Some("#ff0000".into()),
                ..Style::default()
            },
            children: vec![text(3, "Add to Multiple Playlists")],
            ..VNode::default()
        };
        let backdrop = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                right: Some("0".into()),
                bottom: Some("0".into()),
                display: Some("flex".into()),
                align_items: Some("center".into()),
                justify_content: Some("center".into()),
                z_index: Some("10000".into()),
                ..Style::default()
            },
            children: vec![card],
            ..VNode::default()
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![backdrop],
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| floating(ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let card = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill.r() > 100 && r.fill.g() == 0 => Some(r.rect),
                _ => None,
            })
            .expect("the card");
        assert!((card.width() - 500.0).abs() < 2.0, "{card:?}");
    }

    /// element-hider's right-click menu: an auto-width `position: fixed` box
    /// of `min-width: 180px` holding buttons of `width: 100%`. The box is as
    /// wide as its widest button wants, the buttons fill it; it took the
    /// whole window's width.
    #[test]
    fn a_percent_wide_child_of_an_auto_width_fixed_box_fills_the_box_not_the_window() {
        let st = |f: &dyn Fn(&mut Style)| {
            let mut s = Style::default();
            f(&mut s);
            s
        };
        let item = |id, label: &str| VNode {
            id,
            tag: "button".into(),
            style: st(&|s| {
                s.display = Some("flex".into());
                s.width = Some("100%".into());
                s.padding = Some("8px 16px".into());
                s.background_color = Some("#00ff00".into());
            }),
            children: vec![text(id + 100, label)],
            ..VNode::default()
        };
        let menu = VNode {
            id: 1,
            tag: "div".into(),
            style: st(&|s| {
                s.position = Some("fixed".into());
                s.left = Some("300px".into());
                s.top = Some("100px".into());
                s.min_width = Some("180px".into());
                s.padding = Some("8px 0".into());
                s.background_color = Some("#ff0000".into());
                s.z_index = Some("999999".into());
            }),
            children: vec![
                item(2, "Hide This Element"),
                item(3, "Unhide All Elements, then show every page again"),
            ],
            ..VNode::default()
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![menu],
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| floating(ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let fills = |red: bool| {
            shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if (red && r.fill.r() > 100 && r.fill.g() == 0)
                            || (!red && r.fill.g() > 100 && r.fill.r() == 0) =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let menu = *fills(true).first().expect("the menu box");
        let items = fills(false);
        // Wider than the minimum (the long label), far from the window's 1400.
        assert!(menu.width() > 200.0 && menu.width() < 600.0, "{menu:?}");
        assert!(items.len() >= 2, "{items:?}");
        for i in &items {
            assert!((i.width() - menu.width()).abs() < 2.0, "{i:?} in {menu:?}");
        }
    }

    /// multipleplaylists' dialog, as it builds it: a backdrop that centres
    /// a card both ways; in the card a song box with a background and rows
    /// of a checkbox and a title. As in a browser the card sits in the
    /// middle of the window, the song box (a block) is as wide as the card,
    /// and the checkboxes can be seen on the dark card.
    #[test]
    fn a_dialog_card_is_centred_and_its_boxes_and_checkboxes_show() {
        let st = |f: &dyn Fn(&mut Style)| {
            let mut s = Style::default();
            f(&mut s);
            s
        };
        let div = |id, style: Style, children: Vec<VNode>| VNode {
            id,
            tag: "div".into(),
            style,
            children,
            ..VNode::default()
        };
        let row = |id: u64, title: &str| VNode {
            id,
            tag: "label".into(),
            listens: vec!["click".into()],
            style: st(&|s| {
                s.display = Some("flex".into());
                s.align_items = Some("center".into());
                s.padding = Some("8px".into());
            }),
            children: vec![
                VNode {
                    id: id + 1,
                    tag: "input".into(),
                    attrs: vec![("type".into(), "checkbox".into())],
                    value: Some("false".into()),
                    listens: vec!["click".into()],
                    style: st(&|s| s.margin = Some("0 12px 0 0".into())),
                    ..VNode::default()
                },
                div(
                    id + 2,
                    Style::default(),
                    vec![div(id + 3, Style::default(), vec![text(id + 4, title)])],
                ),
            ],
            ..VNode::default()
        };
        let card = div(
            2,
            st(&|s| {
                s.background_color = Some("#1a1a1a".into());
                s.padding = Some("24px".into());
                s.max_width = Some("500px".into());
                s.width = Some("90%".into());
                s.max_height = Some("80vh".into());
                s.overflow = Some("auto".into());
            }),
            vec![
                div(
                    3,
                    Style::default(),
                    vec![text(4, "Add to Multiple Playlists")],
                ),
                div(
                    5,
                    st(&|s| {
                        s.padding = Some("12px".into());
                        s.background_color = Some("rgba(0,255,0,0.05)".into());
                    }),
                    vec![div(6, Style::default(), vec![text(7, "Homicide")])],
                ),
                div(10, Style::default(), vec![row(20, "Body"), row(30, "e2")]),
            ],
        );
        let backdrop = VNode {
            id: 1,
            tag: "div".into(),
            listens: vec!["click".into()],
            style: st(&|s| {
                s.position = Some("fixed".into());
                s.top = Some("0".into());
                s.left = Some("0".into());
                s.right = Some("0".into());
                s.bottom = Some("0".into());
                s.display = Some("flex".into());
                s.align_items = Some("center".into());
                s.justify_content = Some("center".into());
                s.z_index = Some("10000".into());
            }),
            children: vec![card],
            ..VNode::default()
        };
        plugin_dom::test_viewport([1400.0, 900.0]);
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![backdrop],
            }],
            ..DomOverlay::default()
        }));
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| floating(ui));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let rects: Vec<&egui::epaint::RectShape> = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        let card = rects
            .iter()
            // #1a1a1a, faded in (premultiplied) while the layer appears.
            .find(|r| {
                r.fill.a() > 0
                    && r.fill.r() == r.fill.g()
                    && r.fill.g() == r.fill.b()
                    && r.rect.width() > 400.0
                    && r.rect.width() < 600.0
            })
            .unwrap_or_else(|| panic!("no card in {rects:#?}"))
            .rect;
        assert!((card.width() - 500.0).abs() < 2.0, "{card:?}");
        assert!(
            (card.center().y - 450.0).abs() < 4.0 && card.height() < 400.0,
            "centred on the window: {card:?}"
        );
        let song = rects
            .iter()
            .find(|r| r.fill.g() > 0 && r.fill.r() == 0 && r.fill.a() < 40)
            .expect("the song box")
            .rect;
        assert!(
            (song.width() - (500.0 - 48.0)).abs() < 2.0,
            "as wide as the card's content: {song:?}"
        );
        // Each checkbox draws a box that stands out from the dark card.
        let boxes = rects
            .iter()
            .filter(|r| {
                r.rect.width() < 24.0
                    && r.rect.height() < 24.0
                    && card.contains_rect(r.rect)
                    // (premultiplied, while the layer fades in)
                    && (r.stroke.width > 0.0 && r.stroke.color.r() >= 60
                        || r.fill.r() >= 60)
            })
            .count();
        assert!(boxes >= 2, "{rects:#?}");
    }

    /// Plugin columns in a track table (Tidal Tags' clones of the time
    /// heading): each node gets its own cell of the given width, side by
    /// side, and `text-transform: uppercase` (CSS, inherited) or the
    /// host's heading look writes capitals; `none` turns them off again.
    /// Before, `text-transform` was ignored and the clones ran together.
    #[test]
    fn plugin_columns_sit_in_their_cells_and_honour_text_transform() {
        let cell = |id: u64, label: &str, transform: Option<&str>| VNode {
            id,
            tag: "span".into(),
            style: Style {
                text_transform: transform.map(str::to_string),
                ..Style::default()
            },
            children: vec![text(id + 100, label)],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "cols".into(),
                position: Position::After,
                nodes: vec![
                    cell(1, "Bitrate", None),
                    cell(2, "Sample Rate", Some("uppercase")),
                    cell(3, "kept", Some("none")),
                ],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for upper in [true, false] {
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 200.0))),
                    ..egui::RawInput::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    columns(
                        ui,
                        "cols",
                        Position::After,
                        egui::pos2(100.0, 50.0),
                        &[100.0, 110.0, 77.0],
                        Look {
                            color: Color32::WHITE,
                            size: 12.0,
                            weight: 600,
                            upper,
                        },
                    );
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let mut texts: Vec<(String, f32)> = shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos.x)),
                    _ => None,
                })
                .collect();
            texts.sort_by(|a, b| a.1.total_cmp(&b.1));
            let first = if upper { "BITRATE" } else { "Bitrate" };
            assert_eq!(
                texts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
                vec![first, "SAMPLE RATE", "kept"],
                "upper {upper}"
            );
            for ((_, x), left) in texts.iter().zip([100.0, 200.0, 310.0]) {
                assert!((x - left).abs() < 1.0, "{texts:?}");
            }
        }
        plugin_dom::test_overlay(None);
    }

    /// TIDAL's sprite icons take the CSS `fill` an ancestor sets (LuckyLP's
    /// 60 % white), with its alpha as an opacity, else the text colour.
    #[test]
    fn sprite_icons_take_the_inherited_fill_else_the_text_colour() {
        let node = VNode {
            tag: "svg".into(),
            markup: Some(
                r#"<svg viewBox="0 0 20 20"><svg viewBox="0 0 24 24" width="100%" height="100%"><path d="M0 0" fill="none" stroke="__luna-paint__"/></svg></svg>"#.into(),
            ),
            ..VNode::default()
        };
        let svg = |fill| match image_source(&node, Color32::from_rgb(1, 2, 3), fill, Color32::BLACK)
        {
            Some(ImageSource::Bytes(_, bytes)) => String::from_utf8(bytes).unwrap(),
            _ => panic!("no svg"),
        };
        let filled = svg(Some(Color32::from_rgba_unmultiplied(255, 255, 255, 153)));
        assert!(
            filled.contains(r##"stroke="#ffffff" stroke-opacity="0.600""##),
            "{filled}"
        );
        let plain = svg(None);
        assert!(
            plain.contains(r##"stroke="#010203" stroke-opacity="1.000""##),
            "{plain}"
        );
    }

    /// A bare `<button>` looks as TIDAL draws one: no background (TIDAL's
    /// stylesheet takes it away), not even on hover. Tidalfast gave it a
    /// grey rounded box, so LuckyLP's shuffle sat on a tile.
    #[test]
    fn a_bare_button_has_no_background() {
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "bare".into(),
                position: Position::After,
                nodes: vec![VNode {
                    id: 1,
                    tag: "button".into(),
                    children: vec![text(2, "Go")],
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for pointer in [None, Some(egui::pos2(110.0, 50.0))] {
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                    events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..egui::RawInput::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    at(
                        ui,
                        "bare",
                        Position::After,
                        egui::pos2(100.0, 50.0),
                        Align2::LEFT_CENTER,
                    );
                });
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let fills: Vec<Color32> = shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill.a() > 0 => Some(r.fill),
                    _ => None,
                })
                .collect();
            assert!(fills.is_empty(), "hover {pointer:?}: {fills:?}");
        }
        plugin_dom::test_overlay(None);
    }

    /// multipleplaylists' dialog: the song box's `margin-bottom: 16px`
    /// (a longhand, apart from `margin`) and the button row's
    /// `display: flex; justify-content: flex-end`, which puts the buttons
    /// at the card's right edge. Both were ignored: no gap under the box,
    /// buttons on the left.
    #[test]
    fn margin_longhands_and_an_end_justified_flex_row() {
        let boxed = |id, f: &dyn Fn(&mut Style)| {
            let mut style = Style::default();
            f(&mut style);
            VNode {
                id,
                tag: "div".into(),
                style,
                ..VNode::default()
            }
        };
        let card = VNode {
            children: vec![
                boxed(2, &|s| {
                    s.height = Some("20px".into());
                    s.margin_bottom = Some("16px".into());
                    s.background_color = Some("#ff0000".into());
                }),
                boxed(3, &|s| {
                    s.height = Some("20px".into());
                    s.background_color = Some("#00ff00".into());
                }),
                VNode {
                    children: vec![boxed(5, &|s| {
                        s.width = Some("50px".into());
                        s.height = Some("10px".into());
                        s.background_color = Some("#0000ff".into());
                    })],
                    ..boxed(4, &|s| {
                        s.display = Some("flex".into());
                        s.justify_content = Some("flex-end".into());
                    })
                },
            ],
            ..boxed(1, &|s| s.width = Some("400px".into()))
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "card".into(),
                position: Position::After,
                nodes: vec![card],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                at(
                    ui,
                    "card",
                    Position::After,
                    egui::pos2(100.0, 20.0),
                    Align2::LEFT_TOP,
                );
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let rect_of = |c: Color32| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == c => Some(r.rect),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {c:?} box"))
        };
        let red = rect_of(Color32::from_rgb(255, 0, 0));
        let green = rect_of(Color32::from_rgb(0, 255, 0));
        let blue = rect_of(Color32::from_rgb(0, 0, 255));
        // 16 under the box, besides the column's own few points of spacing.
        let gap = green.top() - red.bottom();
        assert!((15.5..20.0).contains(&gap), "{red:?} {green:?}");
        assert!((blue.right() - 500.0).abs() < 1.0, "{blue:?}");
    }

    /// star-ratings' five stars sit in `display: flex` with no `gap`:
    /// they touch, 16 + 16 + ..., as in TIDAL. Tidalfast put 4 points
    /// between them.
    #[test]
    fn a_flex_row_without_a_gap_puts_its_items_side_by_side() {
        let star = |id, c: &str| VNode {
            id,
            tag: "div".into(),
            style: Style {
                width: Some("16px".into()),
                height: Some("16px".into()),
                background_color: Some(c.into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "stars".into(),
                position: Position::After,
                nodes: vec![VNode {
                    id: 1,
                    tag: "span".into(),
                    style: Style {
                        display: Some("flex".into()),
                        ..Style::default()
                    },
                    children: vec![star(2, "#ff0000"), star(3, "#00ff00")],
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                at(
                    ui,
                    "stars",
                    Position::After,
                    egui::pos2(10.0, 50.0),
                    Align2::LEFT_CENTER,
                );
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let rect_of = |c: Color32| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == c => Some(r.rect),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {c:?} box"))
        };
        let (a, b) = (
            rect_of(Color32::from_rgb(255, 0, 0)),
            rect_of(Color32::from_rgb(0, 255, 0)),
        );
        assert!((b.left() - a.right()).abs() < 0.5, "{a:?} {b:?}");
    }

    /// Draws the nodes at `anchor` After for a few frames and returns the
    /// last frame's shapes.
    fn shapes_of(nodes: Vec<VNode>) -> Vec<egui::epaint::ClippedShape> {
        shapes_in(nodes, false)
    }

    /// [`shapes_of`] on a light panel (`light`) or the dark one.
    fn shapes_in(nodes: Vec<VNode>, light: bool) -> Vec<egui::epaint::ClippedShape> {
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "slot".into(),
                position: Position::After,
                nodes,
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                if light {
                    ui.visuals_mut().panel_fill = Color32::from_gray(0xf5);
                }
                at(
                    ui,
                    "slot",
                    Position::After,
                    egui::pos2(10.0, 50.0),
                    Align2::LEFT_CENTER,
                );
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        shapes
    }

    /// HorizontalVolumeSlider's bar: the track and thumb its CSS gives the
    /// range input (a 4-point bar, white up to the value and 30 % white
    /// after it, a 3 x 12 white thumb centred on it), not egui's slider.
    #[test]
    fn a_styled_range_draws_its_track_and_thumb() {
        let range = VNode {
            id: 1,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "range".into()),
                ("min".into(), "0".into()),
                ("max".into(), "100".into()),
            ],
            value: Some("50".into()),
            style: Style {
                width: Some("86px".into()),
                height: Some("24px".into()),
                ..Style::default()
            },
            track: Some(Box::new(Style {
                height: Some("4px".into()),
                border_radius: Some("2px".into()),
                background_image: Some(
                    "linear-gradient(to right, white 50%, rgba(255,255,255,0.3) 50%)".into(),
                ),
                ..Style::default()
            })),
            thumb: Some(Box::new(Style {
                width: Some("3px".into()),
                height: Some("12px".into()),
                background_color: Some("white".into()),
                border_radius: Some("1px".into()),
                margin_top: Some("-4px".into()),
                ..Style::default()
            })),
            ..VNode::default()
        };
        let shapes = shapes_of(vec![range]);
        let thumb = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
                _ => None,
            })
            .expect("a white thumb");
        assert!((thumb.width() - 3.0).abs() < 0.01, "{thumb:?}");
        assert!((thumb.height() - 12.0).abs() < 0.01, "{thumb:?}");
        // The track: a mesh 4 high (solid interior inset by 0.5 px + 1 px AA
        // fringe centered on the mathematical edge), white at its left end,
        // 30 % white at its right end.
        let mesh = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if !m.vertices.is_empty() => Some(m.clone()),
                _ => None,
            })
            .expect("a track");
        let bounds = |pred: &dyn Fn(&egui::epaint::Vertex) -> bool| {
            mesh.vertices.iter().filter(|v| pred(v)).fold(
                (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
                |(l, r, t, b), v| {
                    (
                        l.min(v.pos.x),
                        r.max(v.pos.x),
                        t.min(v.pos.y),
                        b.max(v.pos.y),
                    )
                },
            )
        };
        let (in_left, in_right, in_top, in_bottom) = bounds(&|v| v.color.a() > 0);
        let (out_left, out_right, out_top, out_bottom) = bounds(&|_| true);
        let (left, right, top, bottom) = (
            0.5 * (in_left + out_left),
            0.5 * (in_right + out_right),
            0.5 * (in_top + out_top),
            0.5 * (in_bottom + out_bottom),
        );
        assert!((bottom - top - 4.0).abs() < 0.01, "{top} {bottom}");
        assert!((right - left - 86.0).abs() < 0.01, "{left} {right}");
        let at = |x: f32| {
            mesh.vertices
                .iter()
                .find(|v| v.color.a() > 0 && (v.pos.x - x).abs() < 0.01)
                .map(|v| v.color)
                .unwrap()
        };
        assert_eq!(at(in_left), Color32::WHITE);
        assert!(at(in_right).a() < 0x60, "{:?}", at(in_right));
        // Centred: the thumb's middle is the track's.
        let track_mid = (top + bottom) / 2.0;
        assert!((thumb.center().y - track_mid).abs() < 0.01);
        // The thumb is at the value, inside the track's ends.
        assert!((thumb.left() - (left + (86.0 - 3.0) * 0.5)).abs() < 0.01);
    }

    /// The same bar in Light: its white would vanish into the light bar,
    /// so it takes dark ink, as plugin text does (the fill, its 30 % rest
    /// and the thumb). egui's slider read there; the styled bar did not.
    #[test]
    fn a_styled_range_reads_on_a_light_panel() {
        let range = VNode {
            id: 1,
            tag: "input".into(),
            attrs: vec![("type".into(), "range".into())],
            value: Some("50".into()),
            style: Style {
                width: Some("86px".into()),
                height: Some("24px".into()),
                ..Style::default()
            },
            track: Some(Box::new(Style {
                height: Some("4px".into()),
                background_image: Some(
                    "linear-gradient(to right, white 50%, rgba(255,255,255,0.3) 50%)".into(),
                ),
                ..Style::default()
            })),
            thumb: Some(Box::new(Style {
                width: Some("3px".into()),
                height: Some("12px".into()),
                background_color: Some("white".into()),
                ..Style::default()
            })),
            ..VNode::default()
        };
        let shapes = shapes_in(vec![range], true);
        for s in &shapes {
            match &s.shape {
                egui::Shape::Rect(r) if r.rect.width() < 4.0 => {
                    assert!(r.fill.r() < 0x40, "thumb {:?}", r.fill);
                }
                egui::Shape::Mesh(m) => {
                    for v in &m.vertices {
                        assert!(
                            v.color.a() == 0 || v.color.r() < 0x40 || v.color.a() < 0x60,
                            "{:?}",
                            v.color
                        );
                    }
                }
                _ => {}
            }
        }
        assert!(
            shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Mesh(m) if !m.vertices.is_empty()))
        );
    }

    /// star-ratings' empty stars are 28 % white, made for TIDAL's dark
    /// window: in Light they vanished into the bar. On a light backdrop an
    /// SVG paint that would not read takes dark ink with its opacity; on a
    /// dark one the plugin's colours are kept as written.
    #[test]
    fn svg_paints_that_would_not_read_take_dark_ink_in_light() {
        let node = VNode {
            id: 1,
            tag: "svg".into(),
            markup: Some(
                "<svg viewBox=\"0 0 32 32\"><path fill=\"rgba(255,255,255,0.28)\" d=\"M0 0h32v32H0z\"/><path style=\"stroke:#fff;fill:#1565c0\" d=\"M0 0h1v1H0z\"/></svg>".into(),
            ),
            ..VNode::default()
        };
        let svg = |back| match image_source(&node, Color32::WHITE, None, back) {
            Some(ImageSource::Bytes(_, bytes)) => String::from_utf8(bytes).unwrap(),
            _ => panic!("no svg"),
        };
        let light = svg(Color32::from_gray(0xf5));
        assert!(light.contains("fill=\"rgba(25,25,25,0.278)\""), "{light}");
        assert!(light.contains("stroke:rgba(26,26,26,1.000)"), "{light}");
        assert!(
            light.contains("fill:#1565c0"),
            "a blue that reads is kept: {light}"
        );
        let dark = svg(Color32::from_gray(0x10));
        assert!(dark.contains("fill=\"rgba(255,255,255,0.28)\""), "{dark}");
        assert!(dark.contains("stroke:#fff"), "{dark}");
    }

    /// HorizontalVolumeSlider's volume number: `border: none`, transparent,
    /// white, centred. Tidalfast drew egui's text field box around it.
    #[test]
    fn a_text_field_without_a_border_has_no_box() {
        let field = VNode {
            id: 1,
            tag: "input".into(),
            attrs: vec![("type".into(), "text".into())],
            value: Some("0".into()),
            style: Style {
                border: Some("none".into()),
                background_color: Some("transparent".into()),
                color: Some("white".into()),
                text_align: Some("center".into()),
                min_width: Some("28px".into()),
                max_width: Some("28px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let shapes = shapes_of(vec![field]);
        let boxed = shapes.iter().any(|s| match &s.shape {
            egui::Shape::Rect(r) => {
                r.fill.a() > 0 || r.stroke.width > 0.0 && r.stroke.color.a() > 0
            }
            _ => false,
        });
        assert!(!boxed, "{shapes:?}");
    }

    /// A `position: fixed` box `width` points wide at the window's corner,
    /// holding `children`.
    fn fixed_box(width: &str, children: Vec<VNode>) -> VNode {
        VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                top: Some("0".into()),
                left: Some("0".into()),
                width: Some(width.into()),
                ..Style::default()
            },
            children,
            ..VNode::default()
        }
    }

    /// Each text shape's words, box on the screen and font.
    fn texts(shapes: &[egui::Shape]) -> Vec<(String, Rect, egui::FontId)> {
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                    t.galley.job.sections[0].format.font_id.clone(),
                )),
                _ => None,
            })
            .collect()
    }

    /// DownloadManager's About text: words and a `<strong>` in a `<p>` flow
    /// on one line, the bold word between the others (the line broke before
    /// and after each element), and the `<strong>` is bolder.
    #[test]
    fn words_and_a_strong_word_flow_on_one_line() {
        let strong = VNode {
            id: 3,
            tag: "strong".into(),
            children: vec![text_node(30, "FLAC")],
            ..VNode::default()
        };
        let p = VNode {
            id: 2,
            tag: "p".into(),
            children: vec![
                text_node(20, "save as "),
                strong,
                text_node(21, ", with lyrics"),
            ],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![fixed_box("400px", vec![p])]);
        let texts = texts(&shapes);
        let find = |w: &str| {
            texts
                .iter()
                .find(|(t, ..)| t == w)
                .unwrap_or_else(|| panic!("{w:?} in {texts:?}"))
                .clone()
        };
        let (_, save, plain) = find("save");
        let (_, flac, bold) = find("FLAC");
        let (_, with, _) = find(",");
        assert!(
            (save.center().y - flac.center().y).abs() < 2.0,
            "{save:?} {flac:?}"
        );
        assert!(
            (flac.center().y - with.center().y).abs() < 2.0,
            "{flac:?} {with:?}"
        );
        assert!(flac.left() > save.right() && with.left() >= flac.right() - 0.5);
        assert_eq!(plain, crate::theme::medium(plain.size));
        assert_eq!(bold, crate::theme::bold(bold.size));
    }

    /// The lines of a flowing paragraph follow one another at its
    /// `line-height` (DownloadManager's 18.6-point lines were egui's
    /// 28-point rows apart).
    #[test]
    fn flowing_lines_are_their_line_height_apart() {
        let strong = VNode {
            id: 3,
            tag: "strong".into(),
            children: vec![text_node(30, "bold")],
            ..VNode::default()
        };
        let p = VNode {
            id: 2,
            tag: "p".into(),
            style: Style {
                font_size: Some("12px".into()),
                line_height: Some("1.25".into()),
                ..Style::default()
            },
            children: vec![
                text_node(20, "one two three four five six seven eight nine ten "),
                strong,
                text_node(21, " eleven twelve thirteen fourteen fifteen sixteen"),
            ],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![fixed_box("150px", vec![p])]);
        let mut tops: Vec<f32> = texts(&shapes).iter().map(|(_, r, _)| r.top()).collect();
        tops.sort_by(f32::total_cmp);
        tops.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        assert!(tops.len() >= 3, "{tops:?}");
        for pair in tops.windows(2) {
            assert!((pair[1] - pair[0] - 15.0).abs() < 1.0, "{tops:?}");
        }
    }

    /// A list's items have their marker: a disc a little before each item
    /// of a `<ul>` (DownloadManager's About list had none), and none for
    /// `list-style: none`, which the items inherit.
    #[test]
    fn list_items_have_discs_unless_their_list_says_none() {
        let list = |style: Style| VNode {
            id: 2,
            tag: "ul".into(),
            style: Style {
                padding_left: Some("20px".into()),
                ..style
            },
            children: vec![VNode {
                id: 3,
                tag: "li".into(),
                children: vec![text_node(30, "Item")],
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let discs = |style: Style| -> Vec<(Pos2, f32)> {
            let shapes = floating_shapes(vec![fixed_box("200px", vec![list(style)])]);
            shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Circle(c) if c.fill.a() > 0 => Some((c.center, c.radius)),
                    _ => None,
                })
                .collect()
        };
        let shown = discs(Style::default());
        assert_eq!(shown.len(), 1, "{shown:?}");
        let (centre, radius) = shown[0];
        assert!((1.5..4.0).contains(&radius), "{radius}");
        // Before the item's words (20 points in), inside the list.
        assert!(centre.x > 3.0 && centre.x < 17.0, "{centre:?}");
        let none = discs(Style {
            list_style_type: Some("none".into()),
            ..Style::default()
        });
        assert!(none.is_empty(), "{none:?}");
    }

    /// `overflow-y: auto` on a box of a set height scrolls what it holds:
    /// the box keeps its height (DownloadManager's About window grew past
    /// its 540 points and the taskbar).
    #[test]
    fn an_overflowing_box_of_a_set_height_scrolls() {
        let tall = filled(
            3,
            "#00ff00",
            Style {
                height: Some("300px".into()),
                ..Style::default()
            },
            vec![],
        );
        let scroller = filled(
            2,
            "#ff0000",
            Style {
                height: Some("100px".into()),
                overflow_y: Some("auto".into()),
                ..Style::default()
            },
            vec![tall],
        );
        let rects = filled_rects(VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                width: Some("200px".into()),
                ..Style::default()
            },
            children: vec![scroller],
            ..VNode::default()
        });
        let outer = filled_rect(&rects, Color32::from_rgb(255, 0, 0));
        assert!((outer.height() - 100.0).abs() < 0.5, "{outer:?}");
    }

    /// Words in a block with `text-overflow: ellipsis` end in "…" at its
    /// edge, words in its spans too (DownloadManager's start menu tile
    /// label ran past its tile).
    #[test]
    fn words_in_an_ellipsised_block_end_in_an_ellipsis() {
        let label = VNode {
            id: 2,
            tag: "div".into(),
            style: Style {
                white_space: Some("nowrap".into()),
                overflow: Some("hidden".into()),
                text_overflow: Some("ellipsis".into()),
                ..Style::default()
            },
            children: vec![text_node(20, "Downloader Manager with a long name")],
            ..VNode::default()
        };
        let shapes = floating_shapes(vec![fixed_box("80px", vec![label])]);
        let galley = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) => Some(t.galley.clone()),
                _ => None,
            })
            .expect("the label");
        assert!(galley.elided, "cut with an ellipsis: {:?}", galley.rect);
        assert!(galley.rect.width() <= 80.5, "{:?}", galley.rect);
    }

    /// TIDAL's body text is weight 500: words a plugin appends to `body`
    /// with no weight of their own are drawn at it (DownloadManager's
    /// window title and its "Output:" row are semibold in Segoe UI there),
    /// and a button keeps the browser's normal weight.
    #[test]
    fn body_text_takes_tidals_weight_and_a_button_the_browsers() {
        let shapes = floating_shapes(vec![fixed_box(
            "300px",
            vec![
                VNode {
                    id: 2,
                    tag: "span".into(),
                    children: vec![text_node(20, "Output")],
                    ..VNode::default()
                },
                VNode {
                    children: vec![text_node(30, "Choose")],
                    style: Style {
                        font_family: Some("inherit".into()),
                        ..Style::default()
                    },
                    ..button(3, "")
                },
            ],
        )]);
        let texts = texts(&shapes);
        let font = |w: &str| {
            texts
                .iter()
                .find(|(t, ..)| t == w)
                .map(|(.., f)| f.clone())
                .unwrap_or_else(|| panic!("{w:?} in {texts:?}"))
        };
        assert_eq!(font("Output"), crate::theme::medium(13.0));
        assert_eq!(font("Choose").size, 40.0 / 3.0);
        assert_eq!(font("Choose"), crate::theme::regular(40.0 / 3.0));
    }

    /// A growing flex item with padding fills its share of the row with
    /// its border box, padding inside (DownloadManager's About body ran its
    /// words 48 points past the window's right edge).
    #[test]
    fn a_growing_item_keeps_its_padding_inside_the_row() {
        let body = filled(
            2,
            "#ff0000",
            Style {
                flex: Some("1".into()),
                padding: Some("10px 24px".into()),
                ..Style::default()
            },
            vec![text_node(20, "Words")],
        );
        let row = filled(
            1,
            "#0000ff",
            Style {
                display: Some("flex".into()),
                width: Some("300px".into()),
                ..Style::default()
            },
            vec![body],
        );
        let rects = filled_rects(row);
        let outer = filled_rect(&rects, Color32::from_rgb(0, 0, 255));
        let grown = filled_rect(&rects, Color32::from_rgb(255, 0, 0));
        assert!(
            (grown.width() - outer.width()).abs() < 0.5,
            "{grown:?} in {outer:?}"
        );
    }

    #[test]
    fn background_source_cache_hits_and_shares_bytes() {
        let data_svg =
            "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A//www.w3.org/2000/svg%22%3E%3C/svg%3E";
        let first = cached_bg_source(data_svg, Color32::WHITE).expect("cached svg");
        let second = cached_bg_source(data_svg, Color32::WHITE).expect("cached svg hit");
        match (first, second) {
            (
                CachedBgSource::Bytes(u1, egui::load::Bytes::Shared(b1)),
                CachedBgSource::Bytes(u2, egui::load::Bytes::Shared(b2)),
            ) => {
                assert_eq!(u1, u2);
                assert!(std::sync::Arc::ptr_eq(&b1, &b2));
            }
            _ => panic!("expected shared bytes from cache"),
        }
    }

    #[test]
    fn sanitize_svg_transforms_normalizes_css_units_and_1d_shorthands() {
        let raw = r#"<svg viewBox="0 0 24 24"><path transform="rotate(180deg) translateX(4px) scaleY(-1)" d="M0 0"/></svg>"#;
        let fixed = sanitize_svg_transforms(raw);
        assert!(
            fixed.contains(r#"transform="rotate(180) translate(4 0) scale(1 -1)""#),
            "{fixed}"
        );
        let turns = r#"<svg><g transform="rotate(0.5turn, 12px, 12px)"/></svg>"#;
        assert!(sanitize_svg_transforms(turns).contains(r#"transform="rotate(180 12 12)""#));
        let plain = r#"<svg><path d="M0 0"/></svg>"#;
        assert!(matches!(
            sanitize_svg_transforms(plain),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn grid_place_items_center_without_columns_centers_text_both_axes() {
        let label = VNode {
            id: 41,
            tag: "#text".into(),
            text: Some("DJ".into()),
            ..VNode::default()
        };
        let orb = VNode {
            id: 40,
            tag: "button".into(),
            style: Style {
                display: Some("grid".into()),
                align_items: Some("center".into()),
                justify_items: Some("center".into()),
                width: Some("40px".into()),
                height: Some("40px".into()),
                padding: Some("0".into()),
                border: Some("none".into()),
                background_color: Some("#111111".into()),
                ..Style::default()
            },
            children: vec![label],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        let mut last = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let vars = BTreeMap::new();
                let kf = BTreeMap::new();
                let cx = Cx {
                    vars: &vars,
                    viewport: [400.0, 400.0],
                    keyframes: &kf,
                };
                draw(ui, &orb, Inherit::root(ui), &cx);
            });
            out.textures_delta.clear();
            last = out.shapes;
        }
        let mut box_rect = None;
        let mut text_rect = None;
        for s in &last {
            match &s.shape {
                egui::Shape::Rect(r) if r.fill == Color32::from_rgb(17, 17, 17) => {
                    box_rect = Some(r.rect);
                }
                egui::Shape::Text(t) if t.galley.text().contains("DJ") => {
                    text_rect = Some(Rect::from_min_size(t.pos, t.galley.size()));
                }
                _ => {}
            }
        }
        let box_rect = box_rect.expect("grid button rect");
        let text_rect = text_rect.expect("centered text rect");
        assert!(
            (text_rect.center().x - box_rect.center().x).abs() <= 2.0,
            "expected centered X: text={text_rect:?} in box={box_rect:?}"
        );
        assert!(
            (text_rect.center().y - box_rect.center().y).abs() <= 2.5,
            "expected centered Y: text={text_rect:?} in box={box_rect:?}"
        );
    }

    #[test]
    fn conic_gradient_with_radial_mask_paints_hollow_ring_mesh() {
        let ring = VNode {
            id: 50,
            tag: "div".into(),
            style: Style {
                width: Some("26px".into()),
                height: Some("26px".into()),
                border_radius: Some("50%".into()),
                background_image: Some(
                    "conic-gradient(from var(--spin), #33ffee 0%, #ff4499 50%, #33ffee 100%)"
                        .into(),
                ),
                mask_image: Some(
                    "radial-gradient(farthest-side, transparent calc(100% - 3.2px), #000 calc(100% - 2.6px))"
                        .into(),
                ),
                ..Style::default()
            },
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut vars = BTreeMap::new();
            vars.insert("@property --spin".into(), "0deg".into());
            let kf = BTreeMap::new();
            let cx = Cx {
                vars: &vars,
                viewport: [400.0, 400.0],
                keyframes: &kf,
            };
            draw(ui, &ring, Inherit::root(ui), &cx);
        });
        out.textures_delta.clear();
        let mut meshes = Vec::new();
        fn collect_meshes(shape: &egui::Shape, out: &mut Vec<egui::Mesh>) {
            match shape {
                egui::Shape::Mesh(m) => out.push((**m).clone()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect_meshes(s, out);
                    }
                }
                _ => {}
            }
        }
        for s in &out.shapes {
            collect_meshes(&s.shape, &mut meshes);
        }
        assert!(!meshes.is_empty(), "expected conic ring mesh");
        let m = &meshes[0];
        let mut xs: Vec<f32> = m.vertices.iter().map(|v| v.pos.x).collect();
        let mut ys: Vec<f32> = m.vertices.iter().map(|v| v.pos.y).collect();
        xs.sort_by(f32::total_cmp);
        ys.sort_by(f32::total_cmp);
        let center = egui::pos2(
            (xs[0] + xs[xs.len() - 1]) * 0.5,
            (ys[0] + ys[ys.len() - 1]) * 0.5,
        );
        // Center of the hollow ring must have ZERO opaque vertices (radius < 8px).
        let center_opaque = m
            .vertices
            .iter()
            .any(|v| (v.pos - center).length() < 8.0 && v.color.a() > 0);
        assert!(
            !center_opaque,
            "center of radial-masked conic ring must stay hollow"
        );
        // Outer ring must contain multiple distinct rainbow hues (both cyan and magenta).
        let has_cyan = m
            .vertices
            .iter()
            .any(|v| v.color.a() > 200 && v.color.g() > 200 && v.color.r() < 120);
        let has_magenta = m
            .vertices
            .iter()
            .any(|v| v.color.a() > 200 && v.color.r() > 200 && v.color.g() < 120);
        assert!(
            has_cyan && has_magenta,
            "expected multi-hue conic gradient stops"
        );
    }

    #[test]
    fn overflow_hidden_clips_positioned_blurred_conic_glow_inside_card() {
        let glow = VNode {
            id: 61,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                right: Some("-60px".into()),
                top: Some("-90px".into()),
                width: Some("320px".into()),
                height: Some("320px".into()),
                border_radius: Some("50%".into()),
                background_image: Some(
                    "conic-gradient(from 40deg, #33ffee, #5b8cff, #b45cff, #ff5ea8, #33ffee)"
                        .into(),
                ),
                filter: Some("blur(70px)".into()),
                opacity: Some("0.32".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let card = VNode {
            id: 60,
            tag: "div".into(),
            style: Style {
                position: Some("relative".into()),
                overflow: Some("hidden".into()),
                width: Some("400px".into()),
                height: Some("90px".into()),
                border_radius: Some("16px".into()),
                background_color: Some("#10131c".into()),
                ..Style::default()
            },
            children: vec![glow],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        let mut last_shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let vars = BTreeMap::new();
                let kf = BTreeMap::new();
                let cx = Cx {
                    vars: &vars,
                    viewport: [800.0, 600.0],
                    keyframes: &kf,
                };
                draw(ui, &card, Inherit::root(ui), &cx);
            });
            out.textures_delta.clear();
            last_shapes = out.shapes;
        }
        let mut meshes = Vec::new();
        fn collect(shape: &egui::Shape, out: &mut Vec<egui::Mesh>) {
            match shape {
                egui::Shape::Mesh(m) => out.push((**m).clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        for s in &last_shapes {
            collect(&s.shape, &mut meshes);
        }
        assert!(!meshes.is_empty(), "expected blurred conic glow mesh");
        let card_rect = last_shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.width() > 350.0 => Some(r.rect),
                _ => None,
            })
            .expect("card rect");
        for m in &meshes {
            let b = m.calc_bounds();
            assert!(
                b.top() >= card_rect.top() - 1.0
                    && b.bottom() <= card_rect.bottom() + 1.0
                    && b.left() >= card_rect.left() - 1.0
                    && b.right() <= card_rect.right() + 1.0,
                "overflow:hidden must clip blurred glow mesh ({b:?}) inside card ({card_rect:?})"
            );
        }
    }

    #[test]
    fn sanitize_svg_transforms_normalizes_inline_style_transforms() {
        let raw = r#"<svg style="transform: rotate(180deg); opacity: 0.9"><g style="transform: rotate(90deg)"><path transform="translateX(4px)" d="M0 0"/></g></svg>"#;
        let fixed = sanitize_svg_transforms(raw);
        assert!(
            !fixed.contains("rotate(180"),
            "root <svg> CSS transform is handled by leaf() and must be stripped from style: {fixed}"
        );
        assert!(fixed.contains("opacity: 0.9"), "{fixed}");
        assert!(
            fixed.contains(r#"style="transform: rotate(90)""#),
            "{fixed}"
        );
        assert!(fixed.contains(r#"transform="translate(4 0)""#), "{fixed}");
    }

    #[test]
    fn svg_css_stroke_and_fill_none_apply_to_inline_svg() {
        let mut node = VNode {
            tag: "svg".into(),
            markup: Some(
                r#"<svg viewBox="0 0 24 24"><path d="M6 6L18 18M18 6L6 18"/></svg>"#.into(),
            ),
            ..VNode::default()
        };
        let svg_style = SvgStyle {
            fill: SvgPaint::None,
            stroke: SvgPaint::CurrentColor,
            stroke_width: Some(1.8),
            stroke_linecap: Some("round"),
            stroke_linejoin: Some("round"),
        };
        let Some(ImageSource::Bytes(_, bytes)) = image_source_styled(
            &node,
            Color32::from_rgb(240, 240, 245),
            None,
            Color32::BLACK,
            &svg_style,
        ) else {
            panic!("expected svg bytes");
        };
        let svg = String::from_utf8(bytes).unwrap();
        assert!(svg.contains(r##"fill="none""##), "{svg}");
        assert!(svg.contains(r##"stroke="#f0f0f5""##), "{svg}");
        assert!(svg.contains(r##"stroke-width="1.8""##), "{svg}");
        assert!(svg.contains(r##"stroke-linecap="round""##), "{svg}");
        assert!(svg.contains(r##"stroke-linejoin="round""##), "{svg}");

        // Existing attributes on `<svg>` are not duplicated (avoids XML parse errors).
        node.markup = Some(r#"<svg viewBox="0 0 24 24" fill="none"><path d="M0 0"/></svg>"#.into());
        let Some(ImageSource::Bytes(_, bytes2)) =
            image_source_styled(&node, Color32::WHITE, None, Color32::BLACK, &svg_style)
        else {
            panic!("expected svg bytes");
        };
        let svg2 = String::from_utf8(bytes2).unwrap();
        assert_eq!(svg2.matches("fill=").count(), 1, "{svg2}");
        assert_eq!(svg2.matches("stroke=").count(), 1, "{svg2}");
    }

    #[test]
    fn grid_template_rows_lays_out_fixed_fr_and_zero_tracks() {
        let make_row = |id: u64, bg: &str, overflow: Option<&str>| VNode {
            id,
            tag: "div".into(),
            style: Style {
                background_color: Some(bg.into()),
                overflow: overflow.map(str::to_string),
                ..Style::default()
            },
            ..VNode::default()
        };
        let frame = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                display: Some("grid".into()),
                width: Some("400px".into()),
                height: Some("600px".into()),
                grid_template_columns: Some("minmax(0, 1fr)".into()),
                grid_template_rows: Some("64px 1fr 0px 120px 72px".into()),
                ..Style::default()
            },
            children: vec![
                make_row(2, "#ff0000", None),
                make_row(3, "#00ff00", None),
                make_row(4, "#ffff00", Some("hidden")),
                make_row(5, "#0000ff", None),
                make_row(6, "#ff00ff", None),
            ],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let mut last_shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    draw(ui, &frame, Inherit::root(ui), &cx);
                },
            );
            out.textures_delta.clear();
            last_shapes = out.shapes;
        }
        let rect_of = |c: Color32| {
            last_shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == c => Some(r.rect),
                _ => None,
            })
        };
        let r_top = rect_of(Color32::from_rgb(255, 0, 0)).expect("row 0");
        let r_hero = rect_of(Color32::from_rgb(0, 255, 0)).expect("row 1");
        let r_notice = rect_of(Color32::from_rgb(255, 255, 0));
        let r_lyrics = rect_of(Color32::from_rgb(0, 0, 255)).expect("row 3");
        let r_dock = rect_of(Color32::from_rgb(255, 0, 255)).expect("row 4");
        assert!((r_top.height() - 64.0).abs() <= 1.0, "{r_top:?}");
        assert!(
            (r_hero.height() - 344.0).abs() <= 1.5,
            "1fr should take 600 - 64 - 0 - 120 - 72 = 344: {r_hero:?}"
        );
        assert!(
            r_notice.is_none(),
            "0px overflow:hidden row should collapse"
        );
        assert!((r_lyrics.height() - 120.0).abs() <= 1.0, "{r_lyrics:?}");
        assert!((r_dock.height() - 72.0).abs() <= 1.0, "{r_dock:?}");
        assert!(
            (r_dock.bottom() - (r_top.top() + 600.0)).abs() <= 2.0,
            "dock should sit at bottom of 600px grid: top={r_top:?} dock={r_dock:?}"
        );
    }

    #[test]
    fn wide_inline_block_span_wraps_inside_narrow_column() {
        let line = VNode {
            id: 10,
            tag: "div".into(),
            style: Style {
                display: Some("block".into()),
                width: Some("360px".into()),
                line_height: Some("1.15".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 11,
                tag: "span".into(),
                style: Style {
                    display: Some("inline-block".into()),
                    font_size: Some("40px".into()),
                    font_weight: Some("700".into()),
                    ..Style::default()
                },
                text: Some("Your mighty love has set me free".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [1280.0, 800.0],
            keyframes: &keyframes,
        };
        let mut last_rows = 0usize;
        let mut last_right = 0.0f32;
        for _ in 0..4 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(360.0, 400.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            draw(ui, &line, Inherit::root(ui), &cx);
                        },
                    );
                },
            );
            out.textures_delta.clear();
            last_rows = 0;
            last_right = 0.0;
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    last_rows += t.galley.rows.len();
                    last_right = last_right.max(t.pos.x + t.galley.size().x);
                }
            }
        }
        assert!(
            last_rows >= 2,
            "40px inline-block line wider than 360px should wrap onto 2+ rows, got {last_rows} (right={last_right})"
        );
        assert!(
            last_right <= 368.0,
            "wrapped inline-block line should stay within 360px column, right={last_right}"
        );
    }

    #[test]
    fn svg_zero_dimension_clip_rects_are_omitted_while_nonzero_stay() {
        let svg = r#"<svg viewBox="0 0 32 32"><defs><clipPath id="s1"><rect x="0" y="0" width="0" height="32"/></clipPath><clipPath id="s2"><rect x="0" y="0" width="16" height="32"/></clipPath><clipPath id="s3"><rect x="0" y="0" width="32" height="0px"></rect></clipPath></defs><path d="M0 0h32v32H0z"/></svg>"#;
        let Some(ImageSource::Bytes(_, bytes)) = source_of(svg, Color32::WHITE) else {
            panic!("no svg source");
        };
        let out = String::from_utf8(bytes).unwrap();
        assert!(!out.contains(r#"width="0""#), "{out}");
        assert!(!out.contains(r#"height="0px""#), "{out}");
        assert!(out.contains(r#"width="16""#), "{out}");
    }

    #[test]
    fn sibling_text_nodes_in_block_render_on_one_line() {
        let node = VNode {
            id: 201,
            tag: "div".into(),
            style: Style {
                font_size: Some("11px".into()),
                white_space: Some("nowrap".into()),
                overflow: Some("hidden".into()),
                text_overflow: Some("ellipsis".into()),
                width: Some("220px".into()),
                ..Style::default()
            },
            children: vec![
                VNode {
                    id: 202,
                    tag: "#text".into(),
                    text: Some("Khruangbin".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 203,
                    tag: "#text".into(),
                    text: Some(" · ".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 204,
                    tag: "#text".into(),
                    text: Some("TIDAL".into()),
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [1280.0, 800.0],
            keyframes: &keyframes,
        };
        let mut texts: Vec<(String, Rect)> = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                draw(ui, &node, Inherit::root(ui), &cx);
            },
        );
        out.textures_delta.clear();
        for s in &out.shapes {
            if let egui::Shape::Text(t) = &s.shape {
                texts.push((
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                ));
            }
        }
        assert_eq!(
            texts.len(),
            1,
            "sibling #text nodes must join into one line: {texts:?}"
        );
        assert_eq!(texts[0].0, "Khruangbin · TIDAL");
        assert!(
            texts[0].1.height() < 22.0,
            "single line height expected: {:?}",
            texts[0].1
        );
    }

    #[test]
    fn nested_auto_height_shared_flex_row_preserves_multiline_child_height() {
        let make_item = |base_id: u64, title: &str, artist: &str| VNode {
            id: base_id,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                align_items: Some("center".into()),
                gap: Some("8px".into()),
                padding: Some("6px 8px".into()),
                ..Style::default()
            },
            children: vec![
                VNode {
                    id: base_id + 1,
                    tag: "button".into(),
                    style: Style {
                        flex: Some("1".into()),
                        min_width: Some("0".into()),
                        display: Some("flex".into()),
                        align_items: Some("center".into()),
                        padding: Some("0".into()),
                        ..Style::default()
                    },
                    children: vec![VNode {
                        id: base_id + 2,
                        tag: "div".into(),
                        style: Style {
                            flex: Some("1".into()),
                            min_width: Some("0".into()),
                            ..Style::default()
                        },
                        children: vec![
                            VNode {
                                id: base_id + 3,
                                tag: "div".into(),
                                style: Style {
                                    font_size: Some("12px".into()),
                                    ..Style::default()
                                },
                                children: vec![VNode {
                                    id: base_id + 4,
                                    tag: "#text".into(),
                                    text: Some(title.into()),
                                    ..VNode::default()
                                }],
                                ..VNode::default()
                            },
                            VNode {
                                id: base_id + 5,
                                tag: "div".into(),
                                style: Style {
                                    font_size: Some("11px".into()),
                                    ..Style::default()
                                },
                                children: vec![
                                    VNode {
                                        id: base_id + 6,
                                        tag: "#text".into(),
                                        text: Some(artist.into()),
                                        ..VNode::default()
                                    },
                                    VNode {
                                        id: base_id + 7,
                                        tag: "#text".into(),
                                        text: Some(" · ".into()),
                                        ..VNode::default()
                                    },
                                    VNode {
                                        id: base_id + 8,
                                        tag: "#text".into(),
                                        text: Some("TIDAL".into()),
                                        ..VNode::default()
                                    },
                                ],
                                ..VNode::default()
                            },
                        ],
                        ..VNode::default()
                    }],
                    ..VNode::default()
                },
                VNode {
                    id: base_id + 9,
                    tag: "div".into(),
                    style: Style {
                        width: Some("20px".into()),
                        height: Some("20px".into()),
                        ..Style::default()
                    },
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let list = VNode {
            id: 300,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("4px".into()),
                width: Some("260px".into()),
                ..Style::default()
            },
            children: vec![
                make_item(310, "Otomo", "Bonobo"),
                make_item(330, "Shadows", "Khruangbin"),
            ],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [1280.0, 800.0],
            keyframes: &keyframes,
        };
        let mut rects: BTreeMap<String, Rect> = BTreeMap::new();
        for _ in 0..4 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                    ..Default::default()
                },
                |ui| {
                    draw(ui, &list, Inherit::root(ui), &cx);
                },
            );
            out.textures_delta.clear();
            rects.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    rects.insert(
                        t.galley.text().to_string(),
                        t.galley.rect.translate(t.pos.to_vec2()),
                    );
                }
            }
        }
        let otomo_sub = rects["Bonobo · TIDAL"];
        let shadows_title = rects["Shadows"];
        assert!(
            shadows_title.top() >= otomo_sub.bottom() + 4.0,
            "second queue row must not overlap first row's subtitle: first_sub={otomo_sub:?} second_title={shadows_title:?}"
        );
    }

    #[test]
    fn scroll_container_vertical_padding_scrolls_and_counts_in_scroll_height() {
        let mut children = Vec::new();
        for i in 0..8u64 {
            children.push(VNode {
                id: 500 + i,
                tag: "div".into(),
                style: Style {
                    height: Some("30px".into()),
                    ..Style::default()
                },
                children: vec![VNode {
                    id: 600 + i,
                    tag: "#text".into(),
                    text: Some(format!("Line {i}")),
                    ..VNode::default()
                }],
                ..VNode::default()
            });
        }
        let scroller = VNode {
            id: 499,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                width: Some("240px".into()),
                height: Some("120px".into()),
                padding: Some("40px 10px 40px 10px".into()),
                overflow_y: Some("auto".into()),
                ..Style::default()
            },
            children,
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [1280.0, 800.0],
            keyframes: &keyframes,
        };
        plugin_dom::test_overlay(Some(DomOverlay::default()));
        let _ = plugin_dom::take_test_events();
        let mut box_h = 0.0f32;
        let mut line0_y = 0.0f32;
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                    ..Default::default()
                },
                |ui| {
                    let top = ui.cursor().top();
                    draw(ui, &scroller, Inherit::root(ui), &cx);
                    box_h = ui.min_rect().max.y - top;
                },
            );
            out.textures_delta.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape
                    && t.galley.text() == "Line 0"
                {
                    line0_y = t.pos.y;
                }
            }
        }
        assert!(
            (box_h - 120.0).abs() <= 2.0,
            "outer border-box height must stay 120px, got {box_h}"
        );
        assert!(
            line0_y >= 38.0,
            "top padding (40px) must offset first line inside scrollport, got y={line0_y}"
        );
        let scroll_height = plugin_dom::take_test_events()
            .into_iter()
            .filter(|e| e.kind == "scroll")
            .filter_map(|e| e.data.get("scrollHeight").and_then(|v| v.as_f64()))
            .next_back()
            .expect("scroll event emitted with scrollHeight");
        plugin_dom::test_overlay(None);
        // 8 lines * 30px = 240px + 40px top pad + 40px bottom pad = 320px.
        assert!(
            scroll_height >= 310.0,
            "scrollHeight must include vertical padding (>= 310), got {scroll_height}"
        );
    }

    #[test]
    fn inline_button_with_relative_position_renders_text_and_background() {
        let btn = VNode {
            id: 901,
            tag: "button".into(),
            style: Style {
                border: Some("none".into()),
                background_color: Some("gray".into()),
                border_radius: Some("4px".into()),
                color: Some("white".into()),
                position: Some("relative".into()),
                padding: Some("6px 20px".into()),
                margin_left: Some("8px".into()),
                margin_top: Some("4px".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 902,
                tag: "#text".into(),
                text: Some("Open Miniplayer".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: crate::luna::dom_anchors::keys::FIXED_NAV.into(),
                position: Position::Append,
                nodes: vec![btn],
            }],
            ..DomOverlay::default()
        }));
        plugin_dom::test_viewport([1280.0, 800.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(240.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            inline(
                                ui,
                                crate::luna::dom_anchors::keys::FIXED_NAV,
                                Position::Append,
                            );
                        });
                    });
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        plugin_dom::test_overlay(None);
        let has_text = shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text().contains("Open Miniplayer"),
            _ => false,
        });
        fn shape_has_fill(s: &egui::Shape, fill: Color32) -> bool {
            match s {
                egui::Shape::Rect(r) => r.fill == fill,
                egui::Shape::Vec(v) => v.iter().any(|c| shape_has_fill(c, fill)),
                _ => false,
            }
        }
        let has_bg = shapes
            .iter()
            .any(|s| shape_has_fill(&s.shape, Color32::from_rgb(128, 128, 128)));
        assert!(has_text, "sidebar inline button must render its label text");
        assert!(
            has_bg,
            "sidebar inline button must render its gray background"
        );
    }

    #[test]
    fn now_playing_container_append_backdrop_container_and_canvas_measure_nonzero() {
        let cid = 9_000_002u64;
        crate::luna::canvas::test_frame(
            cid,
            Some(crate::luna::canvas::Frame::Gl(std::sync::Arc::new(
                crate::luna::canvas::GlFrame {
                    w: 640,
                    h: 480,
                    version: 1,
                    cmds: vec![crate::luna::canvas::GlCmd::Clear {
                        color: [0.2, 0.4, 0.8, 1.0],
                        fb: None,
                    }],
                    prior: Vec::new(),
                },
            ))),
        );
        let canvas = VNode {
            id: 951,
            tag: "canvas".into(),
            markup: Some(format!("canvas:{cid}")),
            style: Style {
                position: Some("absolute".into()),
                left: Some("0px".into()),
                top: Some("0px".into()),
                width: Some("100%".into()),
                height: Some("100%".into()),
                opacity: Some("0.75".into()),
                display: Some("block".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let container = VNode {
            id: 950,
            tag: "div".into(),
            style: Style {
                position: Some("absolute".into()),
                left: Some("0px".into()),
                top: Some("0px".into()),
                width: Some("100%".into()),
                height: Some("100%".into()),
                z_index: Some("0".into()),
                background_color: Some("#000".into()),
                overflow: Some("hidden".into()),
                ..Style::default()
            },
            children: vec![canvas],
            ..VNode::default()
        };
        let o = DomOverlay {
            version: 1,
            measure: vec![950, 951],
            injected: vec![Injected {
                anchor: crate::luna::dom_anchors::keys::NOW_PLAYING.into(),
                position: Position::Append,
                nodes: vec![container],
            }],
            ..DomOverlay::default()
        };
        plugin_dom::test_sent(crate::luna::dom::HostTree {
            nodes: vec![crate::luna::dom::HostNode {
                key: crate::luna::dom_anchors::keys::NOW_PLAYING.into(),
                parent: None,
                tag: "section".into(),
                attrs: Vec::new(),
                text: None,
                rect: Some([240.0, 40.0, 1040.0, 680.0]),
                scroll: None,
                value: None,
                stand_in: false,
            }],
            ..crate::luna::dom::HostTree::default()
        });
        plugin_dom::test_overlay(Some(o));
        plugin_dom::test_viewport([1280.0, 800.0]);
        let ctx = app_fonts_ctx();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let _ = plugin_dom::test_frame_reset(None);
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    at(
                        ui,
                        crate::luna::dom_anchors::keys::NOW_PLAYING,
                        Position::Append,
                        egui::pos2(400.0, 500.0),
                        egui::Align2::CENTER_TOP,
                    );
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let rects = plugin_dom::test_frame_reset(None).node_rects;
        let host_box = rects.iter().find(|(id, _)| *id == 950).map(|(_, r)| *r);
        let canvas_box = rects.iter().find(|(id, _)| *id == 951).map(|(_, r)| *r);
        plugin_dom::test_overlay(None);
        crate::luna::canvas::test_frame(cid, None);
        assert!(
            host_box.is_some_and(|b| b[2] > 900.0 && b[3] > 600.0),
            "absolute 100% container inside now-playing-container Append must measure full host size, got: {host_box:?}"
        );
        assert!(
            canvas_box.is_some_and(|b| b[2] > 900.0 && b[3] > 600.0),
            "child canvas 100% must measure full container size, got: {canvas_box:?}"
        );
        assert!(
            shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Callback(_))),
            "WebGL canvas callback must be emitted in shapes"
        );
    }

    #[test]
    fn m4_1_dom_js_readonly_property_reflects_to_readonly_attribute() {
        use crate::luna::dom::HostTree;
        use crate::luna::host::{HostCommand, LunaHost, PlaybackSnapshot};
        use crate::luna::{Luna, LunaConfig, PluginStatus};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        struct DummyHost;
        impl LunaHost for DummyHost {
            fn playback(&self) -> PlaybackSnapshot {
                PlaybackSnapshot::default()
            }
            fn command(&self, _command: HostCommand) {}
        }

        let dir = crate::paths::unique_test_dir("dom-readonly");
        let plugin_dir = dir.join("dev-plugin");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let mjs_path = plugin_dir.join("ReadOnlyTest.mjs");
        std::fs::write(
            plugin_dir.join("ReadOnlyTest.json"),
            r#"{"name":"ReadOnlyTest","version":"1.0.0"}"#,
        )
        .unwrap();
        std::fs::write(
            &mjs_path,
            r#"
export const unloads = new Set();
const input = document.createElement("input");
input.type = "text";
input.readOnly = true;
input.addEventListener("click", () => {
    input.readOnly = false;
});
document.body.appendChild(input);
unloads.add(() => input.remove());
"#,
        )
        .unwrap();

        let luna = Luna::start(LunaConfig::new(dir.join("data")), Arc::new(DummyHost)).unwrap();
        luna.install_dev(mjs_path.to_str().unwrap());
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if luna
                .snapshot()
                .plugins
                .iter()
                .any(|p| p.name == "ReadOnlyTest" && p.status == PluginStatus::Running)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        luna.sync_dom(HostTree::default());

        let find_input = |o: &DomOverlay| -> Option<VNode> {
            o.injected
                .iter()
                .flat_map(|g| g.nodes.iter())
                .find(|n| n.tag == "input")
                .cloned()
        };

        let mut ro_node = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            if let Some(node) = find_input(&o)
                && node.attrs.iter().any(|(k, _)| k == "readonly")
            {
                ro_node = Some(node);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let ro_node =
            ro_node.expect("input.readOnly = true must reflect to readonly attribute in overlay");

        luna.dom_event(crate::luna::dom::DomEvent {
            target: DomTarget::Node(ro_node.id),
            kind: "click".into(),
            data: json!({}),
        });

        let mut cleared = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            if let Some(node) = find_input(&o)
                && !node.attrs.iter().any(|(k, _)| k == "readonly")
            {
                cleared = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        luna.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            cleared,
            "input.readOnly = false must remove readonly attribute from overlay"
        );
    }

    #[test]
    fn m4_1_disabled_controls_and_readonly_text_input_ignore_mutations_and_events() {
        let disabled_btn = VNode {
            id: 101,
            tag: "button".into(),
            attrs: vec![("disabled".into(), String::new())],
            listens: vec!["click".into()],
            style: Style {
                width: Some("100px".into()),
                height: Some("28px".into()),
                ..Style::default()
            },
            children: vec![text(1010, "DisabledBtn")],
            ..VNode::default()
        };
        let disabled_cb = VNode {
            id: 102,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "checkbox".into()),
                ("disabled".into(), String::new()),
            ],
            value: Some("false".into()),
            listens: vec!["click".into(), "change".into()],
            ..VNode::default()
        };
        let disabled_range = VNode {
            id: 103,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "range".into()),
                ("min".into(), "0".into()),
                ("max".into(), "100".into()),
                ("disabled".into(), String::new()),
            ],
            value: Some("25".into()),
            listens: vec!["input".into(), "change".into()],
            style: Style {
                width: Some("120px".into()),
                height: Some("20px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let disabled_text = VNode {
            id: 104,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "text".into()),
                ("disabled".into(), String::new()),
            ],
            value: Some("locked".into()),
            listens: vec!["input".into()],
            style: Style {
                width: Some("120px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let readonly_text = VNode {
            id: 105,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "text".into()),
                ("readonly".into(), String::new()),
            ],
            value: Some("copyme".into()),
            listens: vec![
                "keydown".into(),
                "beforeinput".into(),
                "input".into(),
                "copy".into(),
            ],
            style: Style {
                width: Some("120px".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let disabled_select = VNode {
            id: 106,
            tag: "select".into(),
            attrs: vec![("disabled".into(), String::new())],
            value: Some("a".into()),
            listens: vec!["input".into(), "change".into()],
            children: vec![
                VNode {
                    id: 1061,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "a".into())],
                    text: Some("OptA".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 1062,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "b".into())],
                    text: Some("OptB".into()),
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let partial_select = VNode {
            id: 107,
            tag: "select".into(),
            value: Some("a".into()),
            listens: vec!["input".into(), "change".into()],
            children: vec![
                VNode {
                    id: 1071,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "a".into())],
                    text: Some("Opt1".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 1072,
                    tag: "option".into(),
                    attrs: vec![
                        ("value".into(), "b".into()),
                        ("disabled".into(), String::new()),
                    ],
                    text: Some("OptDisabled".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 1073,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "c".into())],
                    text: Some("Opt3".into()),
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };

        let container = VNode {
            id: 100,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("8px".into()),
                ..Style::default()
            },
            children: vec![
                disabled_btn,
                disabled_cb,
                disabled_range,
                disabled_text,
                readonly_text,
                disabled_select,
                partial_select,
            ],
            ..VNode::default()
        };

        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![container],
            }],
            ..DomOverlay::default()
        }));

        let ctx = app_fonts_ctx();
        let mut last_out = None;
        let run_frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
            out
        };

        for _ in 0..3 {
            last_out = Some(run_frame(Vec::new()));
        }
        let shapes = last_out.as_ref().unwrap().shapes.clone();

        let text_rect = |needle: &str, s_list: &[egui::epaint::ClippedShape]| -> Rect {
            s_list
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {needle}"))
        };

        let btn_center = text_rect("DisabledBtn", &shapes).center();
        let cb_rect = shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.width() < 24.0 && r.rect.height() < 24.0 => {
                    Some(r.rect)
                }
                _ => None,
            })
            .next()
            .expect("checkbox rect");
        let range_center = ctx
            .read_response(egui::Id::new(("luna-node", 103u64)))
            .map(|r| r.rect.center())
            .unwrap_or_else(|| egui::pos2(60.0, cb_rect.bottom() + 18.0));
        let disabled_text_pos = ctx
            .read_response(egui::Id::new(("luna-field", 104u64)))
            .expect("disabled text field")
            .rect
            .center();
        let readonly_text_pos = ctx
            .read_response(egui::Id::new(("luna-field", 105u64)))
            .expect("readonly text field")
            .rect
            .center();
        let disabled_select_pos = text_rect("OptA", &shapes).center();
        let partial_select_pos = text_rect("Opt1", &shapes).center();

        let click_at = |pos: Pos2| {
            let btn = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = run_frame(vec![egui::Event::PointerMoved(pos)]);
            let _ = run_frame(vec![btn(true)]);
            run_frame(vec![btn(false)])
        };

        plugin_dom::take_test_events();

        // 1. Disabled button: no PointingHand cursor and no "click" event.
        let hover_out = run_frame(vec![egui::Event::PointerMoved(btn_center)]);
        assert_ne!(
            hover_out.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand,
            "disabled button must not show PointingHand cursor"
        );
        click_at(btn_center);

        // 2. Disabled checkbox: no "click" event and no pending luna-check state.
        click_at(cb_rect.center());
        assert!(
            ctx.data(|d| d.get_temp::<(bool, f64)>(egui::Id::new(("luna-check", 102u64))))
                .is_none(),
            "disabled checkbox must not store optimistic luna-check toggle state"
        );

        // 3. Disabled range: no "input" or "change" event.
        click_at(range_center + vec2(20.0, 0.0));

        // 4. Disabled text input: does not gain focus or emit input.
        click_at(disabled_text_pos);
        assert!(
            !ctx.memory(|m| m.has_focus(egui::Id::new(("luna-field", 104u64)))),
            "disabled text input must not gain focus"
        );

        // 5. Readonly text input: focusable & selectable for Ctrl+C, blocks edits and beforeinput/input.
        click_at(readonly_text_pos);
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new(("luna-field", 105u64)))),
            "readonly text input must remain focusable"
        );
        let key = |k, pressed, modifiers| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let _ = run_frame(vec![
            key(egui::Key::A, true, egui::Modifiers::NONE),
            egui::Event::Text("x".into()),
        ]);
        let _ = run_frame(vec![key(egui::Key::Backspace, true, egui::Modifiers::NONE)]);
        // Select all & copy.
        let _ = run_frame(vec![key(
            egui::Key::A,
            true,
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        )]);
        let copy_out = run_frame(vec![egui::Event::Copy]);
        assert!(
            copy_out
                .platform_output
                .commands
                .contains(&egui::OutputCommand::CopyText("copyme".into())),
            "readonly text input must allow selecting and copying text, got: {:?}",
            copy_out.platform_output.commands
        );
        assert_eq!(
            typing::kept(&ctx, egui::Id::new(("luna-field", 105u64))).as_deref(),
            Some("copyme"),
            "readonly text input buffer must remain unchanged"
        );

        // 6. Disabled select: clicking must not open popup or show OptB.
        let _ = click_at(disabled_select_pos);
        let sel_out = run_frame(Vec::new());
        let opt_b_shown = sel_out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text().contains("OptB"),
            _ => false,
        });
        assert!(!opt_b_shown, "disabled select must not open its popup");

        // 7. Enabled select with disabled option: clicking OptDisabled emits no input/change.
        let click_out = click_at(partial_select_pos);
        let next_out = run_frame(Vec::new());
        let popup_shapes = if click_out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text().contains("OptDisabled"),
            _ => false,
        }) {
            &click_out.shapes
        } else {
            &next_out.shapes
        };
        let disabled_opt_pos = text_rect("OptDisabled", popup_shapes).center();
        let _ = click_at(disabled_opt_pos);

        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);

        let forbidden: Vec<_> = events
            .iter()
            .filter(|e| {
                matches!(e.target, DomTarget::Node(101 | 102 | 103 | 104 | 106 | 107))
                    && matches!(
                        e.kind.as_str(),
                        "click" | "input" | "change" | "beforeinput"
                    )
                    && !(e.target == DomTarget::Node(107) && e.kind == "click")
            })
            .collect();
        assert!(
            forbidden.is_empty(),
            "disabled controls / disabled option must not emit click/input/change: {forbidden:?}"
        );
        let ro_bad: Vec<_> = events
            .iter()
            .filter(|e| {
                e.target == DomTarget::Node(105)
                    && (matches!(e.kind.as_str(), "beforeinput" | "input" | "search")
                        || (e.kind == "keystroke" && e.data.get("inputType").is_some()))
            })
            .collect();
        assert!(
            ro_bad.is_empty(),
            "readonly input must not emit beforeinput/input/search or keystroke inputType: {ro_bad:?}"
        );
    }

    #[test]
    fn m4_2_checkbox_radio_select_dispatch_events_once_and_radio_distinct() {
        let cb_both = VNode {
            id: 201,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "checkbox".into()),
                ("aria-label".into(), "BothBox".into()),
            ],
            value: Some("false".into()),
            listens: vec![
                "click".into(),
                "change".into(),
                "contextmenu".into(),
                "mouseenter".into(),
            ],
            ..VNode::default()
        };
        let cb_change_only = VNode {
            id: 202,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "checkbox".into()),
                ("aria-label".into(), "ChangeBox".into()),
            ],
            value: Some("false".into()),
            listens: vec!["change".into()],
            ..VNode::default()
        };
        let select_node = VNode {
            id: 203,
            tag: "select".into(),
            value: Some("a".into()),
            listens: vec!["contextmenu".into(), "mouseenter".into()],
            children: vec![
                VNode {
                    id: 2031,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "a".into())],
                    text: Some("SelOptA".into()),
                    ..VNode::default()
                },
                VNode {
                    id: 2032,
                    tag: "option".into(),
                    attrs: vec![("value".into(), "b".into())],
                    text: Some("SelOptB".into()),
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let radio_node = VNode {
            id: 204,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "radio".into()),
                ("aria-label".into(), "RadioChoice".into()),
            ],
            value: Some("true".into()),
            listens: vec!["click".into(), "change".into()],
            ..VNode::default()
        };
        let container = VNode {
            id: 200,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                flex_direction: Some("column".into()),
                gap: Some("8px".into()),
                ..Style::default()
            },
            children: vec![cb_both, cb_change_only, select_node, radio_node],
            ..VNode::default()
        };

        plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "x".into(),
                position: Position::Append,
                nodes: vec![container],
            }],
            hover: true,
            ..DomOverlay::default()
        }));

        let ctx = app_fonts_ctx();
        let run_frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))),
                events,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                inline(ui, "x", Position::Append);
                plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
            out
        };

        let mut last_out = None;
        for _ in 0..3 {
            last_out = Some(run_frame(Vec::new()));
        }
        let shapes = last_out.unwrap().shapes;

        let text_rect = |needle: &str| -> Rect {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {needle}"))
        };
        let cb1_pos = text_rect("BothBox").center();
        let cb2_pos = text_rect("ChangeBox").center();
        let sel_pos = text_rect("SelOptA").center();
        let radio_rect = text_rect("RadioChoice");

        // Radio indicator must render circles (outer ring + inner dot) distinct from checkbox squares.
        let has_radio_circle = shapes.iter().any(|s| {
            let check = |sh: &egui::Shape| match sh {
                egui::Shape::Circle(c) => (c.center.y - radio_rect.center().y).abs() < 16.0,
                _ => false,
            };
            match &s.shape {
                egui::Shape::Vec(v) => v.iter().any(check),
                other => check(other),
            }
        });
        assert!(
            has_radio_circle,
            "radio input must render circular radio indicator"
        );

        let click_btn = |pos: Pos2, button: egui::PointerButton| {
            let ev = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = run_frame(vec![egui::Event::PointerMoved(pos)]);
            let _ = run_frame(vec![ev(true)]);
            let _ = run_frame(vec![ev(false)]);
        };

        plugin_dom::take_test_events();
        click_btn(cb1_pos, egui::PointerButton::Primary);
        click_btn(cb1_pos, egui::PointerButton::Secondary);
        click_btn(cb2_pos, egui::PointerButton::Primary);
        click_btn(sel_pos, egui::PointerButton::Secondary);

        let events = plugin_dom::take_test_events();
        plugin_dom::test_overlay(None);

        let cb1_clicks = events
            .iter()
            .filter(|e| e.target == DomTarget::Node(201) && e.kind == "click")
            .count();
        assert_eq!(
            cb1_clicks, 1,
            "checkbox with click+change listeners must emit click exactly once, got {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| e.target == DomTarget::Node(201) && e.kind == "hover"),
            "the pointer over the checkbox must be said: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| e.target == DomTarget::Node(201) && e.kind == "contextmenu"),
            "checkbox must emit contextmenu: {events:?}"
        );

        let cb2_clicks = events
            .iter()
            .filter(|e| e.target == DomTarget::Node(202) && e.kind == "click")
            .count();
        assert_eq!(
            cb2_clicks, 1,
            "change-only checkbox must emit one click event to drive dom.js clickWith: {events:?}"
        );

        assert!(
            events
                .iter()
                .any(|e| e.target == DomTarget::Node(203) && e.kind == "hover"),
            "the pointer over the select must be said: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| e.target == DomTarget::Node(203) && e.kind == "contextmenu"),
            "select must emit contextmenu: {events:?}"
        );
    }

    #[test]
    fn m4_3_injected_select_updates_value_and_selected_state_on_input_and_change() {
        use crate::luna::dom::HostTree;
        use crate::luna::host::{HostCommand, LunaHost, PlaybackSnapshot};
        use crate::luna::{Luna, LunaConfig, PluginStatus};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        struct DummyHost;
        impl LunaHost for DummyHost {
            fn playback(&self) -> PlaybackSnapshot {
                PlaybackSnapshot::default()
            }
            fn command(&self, _command: HostCommand) {}
        }

        let dir = crate::paths::unique_test_dir("dom-select-m4-3");
        let plugin_dir = dir.join("dev-plugin");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let mjs_path = plugin_dir.join("SelectTest.mjs");
        std::fs::write(
            plugin_dir.join("SelectTest.json"),
            r#"{"name":"SelectTest","version":"1.0.0"}"#,
        )
        .unwrap();
        std::fs::write(
            &mjs_path,
            r#"
export const unloads = new Set();
const sel = document.createElement("select");
const optA = document.createElement("option");
optA.value = "a";
optA.textContent = "A";
const optB = document.createElement("option");
optB.value = "b";
optB.textContent = "B";
sel.appendChild(optA);
sel.appendChild(optB);

const out = document.createElement("div");
out.id = "m4_3_out";
const log = [];
for (const kind of ["input", "change"]) {
    sel.addEventListener(kind, (e) => {
        log.push({
            kind,
            targetValue: e.target.value,
            value: sel.value,
            selectedIndex: sel.selectedIndex,
            selectedOptions: [...sel.selectedOptions].map((o) => o.value),
            opt1Selected: sel.options[1].selected,
        });
        out.textContent = JSON.stringify(log);
    });
}
document.body.appendChild(sel);
document.body.appendChild(out);
unloads.add(() => {
    sel.remove();
    out.remove();
});
"#,
        )
        .unwrap();

        let luna = Luna::start(LunaConfig::new(dir.join("data")), Arc::new(DummyHost)).unwrap();
        luna.install_dev(mjs_path.to_str().unwrap());
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if luna
                .snapshot()
                .plugins
                .iter()
                .any(|p| p.name == "SelectTest" && p.status == PluginStatus::Running)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        luna.sync_dom(HostTree::default());

        let find_select = |o: &DomOverlay| -> Option<VNode> {
            o.injected
                .iter()
                .flat_map(|g| g.nodes.iter())
                .find(|n| n.tag == "select")
                .cloned()
        };
        let find_out_text = |o: &DomOverlay| -> Option<String> {
            o.injected
                .iter()
                .flat_map(|g| g.nodes.iter())
                .find(|n| n.attrs.iter().any(|(k, v)| k == "id" && v == "m4_3_out"))
                .and_then(|n| {
                    n.text
                        .clone()
                        .or_else(|| n.children.iter().find_map(|c| c.text.clone()))
                })
        };

        let mut sel_node = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            if let Some(node) = find_select(&o) {
                sel_node = Some(node);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let sel_node = sel_node.expect("injected select must appear in overlay");
        assert_eq!(sel_node.value.as_deref(), Some("a"));

        // Send input and change events exactly as plugin_slots::select does.
        luna.dom_event(crate::luna::dom::DomEvent {
            target: DomTarget::Node(sel_node.id),
            kind: "input".into(),
            data: json!({ "value": "b" }),
        });
        luna.dom_event(crate::luna::dom::DomEvent {
            target: DomTarget::Node(sel_node.id),
            kind: "change".into(),
            data: json!({ "value": "b" }),
        });

        let mut records: Option<Vec<serde_json::Value>> = None;
        let mut updated_value: Option<String> = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            luna.sync(Duration::from_secs(5));
            let o = luna.dom_overlay();
            if let Some(node) = find_select(&o) {
                updated_value = node.value.clone();
            }
            if let Some(txt) = find_out_text(&o)
                && let Ok(parsed) = serde_json::from_str::<Vec<serde_json::Value>>(&txt)
                && parsed.len() == 2
            {
                records = Some(parsed);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        luna.shutdown();
        let _ = std::fs::remove_dir_all(&dir);

        let records = records.expect("both input and change listeners must fire");
        for rec in &records {
            assert_eq!(rec["targetValue"], json!("b"), "{records:?}");
            assert_eq!(rec["value"], json!("b"), "{records:?}");
            assert_eq!(rec["selectedIndex"], json!(1), "{records:?}");
            assert_eq!(rec["selectedOptions"], json!(["b"]), "{records:?}");
            assert_eq!(rec["opt1Selected"], json!(true), "{records:?}");
        }
        assert_eq!(
            updated_value.as_deref(),
            Some("b"),
            "overlay select node value must update to b"
        );
    }

    #[test]
    fn draw_box_paints_backdrop_filter_and_skips_transparent_page_root() {
        let _guard = crate::ui::backdrop::force(true);
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let glass_node = VNode {
            id: 7001,
            tag: "div".into(),
            style: Style {
                width: Some("120px".into()),
                height: Some("40px".into()),
                border_radius: Some("10px".into()),
                backdrop_filter: Some("blur(12px)".into()),
                background_color: Some("rgba(20, 20, 20, 0.5)".into()),
                ..Style::default()
            },
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &glass_node, Inherit::root(ui), &cx);
        });
        out.textures_delta.clear();
        let callbacks = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Callback(_)))
            .count();
        assert_eq!(
            callbacks, 1,
            "draw_box in normal slot must emit backdrop callback"
        );

        // Transparent BrowserWindow root with no painted canvas skips backdrop gracefully.
        let scope = plugin_dom::PageScope::default();
        let mut transparent_callbacks = 0;
        let ((), _) = plugin_dom::with_page(scope, || {
            let mut page_out = ctx.run_ui(Default::default(), |ui| {
                page(
                    ui,
                    &glass_node,
                    &Style::default(),
                    Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)),
                );
            });
            page_out.textures_delta.clear();
            transparent_callbacks = page_out
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Callback(_)))
                .count();
        });
        assert_eq!(
            transparent_callbacks, 0,
            "transparent page root with no scene behind it must skip backdrop callback"
        );

        // BrowserWindow with a CSS gradient canvas paints the gradient AND allows backdrop.
        let scope = plugin_dom::PageScope::default();
        let mut gradient_meshes = 0;
        let mut gradient_callbacks = 0;
        let ((), _) = plugin_dom::with_page(scope, || {
            let canvas = Style {
                background_image: Some("linear-gradient(135deg, #112233, #445566)".into()),
                ..Style::default()
            };
            let mut page_out = ctx.run_ui(Default::default(), |ui| {
                page(
                    ui,
                    &glass_node,
                    &canvas,
                    Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)),
                );
            });
            page_out.textures_delta.clear();
            gradient_meshes = page_out
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Mesh(_)))
                .count();
            gradient_callbacks = page_out
                .shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Callback(_)))
                .count();
        });
        assert!(
            gradient_meshes >= 1,
            "page() must paint stripped html/body CSS gradients"
        );
        assert_eq!(
            gradient_callbacks, 1,
            "child over painted gradient canvas must emit backdrop callback"
        );
    }

    #[test]
    fn scroll_container_clips_rounded_and_insets_horizontal_padding_inside_scrollport() {
        assert!(clips_overflow(&Style {
            overflow: Some("auto".into()),
            ..Style::default()
        }));
        assert!(clips_overflow(&Style {
            overflow_y: Some("scroll".into()),
            ..Style::default()
        }));

        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let scroller = VNode {
            id: 7002,
            tag: "div".into(),
            style: Style {
                width: Some("240px".into()),
                height: Some("120px".into()),
                padding: Some("12px 20px 12px 16px".into()),
                overflow_y: Some("auto".into()),
                background_color: Some("#18181b".into()),
                ..Style::default()
            },
            children: vec![VNode {
                id: 7003,
                tag: "div".into(),
                style: Style {
                    width: Some("80px".into()),
                    height: Some("24px".into()),
                    background_color: Some("#ff0000".into()),
                    ..Style::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &scroller, Inherit::root(ui), &cx);
        });
        out.textures_delta.clear();
        let mut bg_rect = None;
        let mut child_rect = None;
        fn walk(s: &egui::Shape, bg: &mut Option<Rect>, ch: &mut Option<Rect>) {
            match s {
                egui::Shape::Rect(r) if r.fill == Color32::from_rgb(0x18, 0x18, 0x1b) => {
                    *bg = Some(r.rect);
                }
                egui::Shape::Rect(r) if r.fill == Color32::from_rgb(0xff, 0x00, 0x00) => {
                    *ch = Some(r.rect);
                }
                egui::Shape::Vec(v) => v.iter().for_each(|x| walk(x, bg, ch)),
                _ => {}
            }
        }
        for s in &out.shapes {
            walk(&s.shape, &mut bg_rect, &mut child_rect);
        }
        let bg_r = bg_rect.expect("scroll container rect");
        let ch_r = child_rect.expect("child rect inside scroll container");
        assert!(
            (bg_r.width() - 240.0).abs() < 2.0,
            "border-box width should stay 240px, got {bg_r:?}"
        );
        assert!(
            (ch_r.min.x - (bg_r.min.x + 16.0)).abs() < 2.0,
            "left padding 16px must offset child inside scrollport: bg={bg_r:?} child={ch_r:?}"
        );
        assert!(
            (ch_r.min.y - (bg_r.min.y + 12.0)).abs() < 2.0,
            "top padding 12px must offset child inside scrollport: bg={bg_r:?} child={ch_r:?}"
        );
    }

    #[test]
    fn css_helpers_vars_repeating_gradients_currentcolor_parens_order_and_floating_z() {
        // Repeating and -webkit- gradients in colors_in / first_color_in / box_gradients.
        for g in [
            "repeating-linear-gradient(45deg, #ff0000 0px, #00ff00 10px)",
            "repeating-radial-gradient(circle, #ff0000, #0000ff)",
            "repeating-conic-gradient(#ff0000 0deg, #0000ff 90deg)",
            "-webkit-linear-gradient(left, #ff0000, #0000ff)",
        ] {
            assert_eq!(
                css::first_color_in(g),
                Some(Color32::from_rgb(255, 0, 0)),
                "{g}"
            );
            assert_eq!(css::colors_in(g).len(), 2, "{g}");
            assert!(box_gradients(g).is_some(), "box_gradients failed for {g}");
        }

        // Case-insensitive currentcolor SVG replacement.
        let Some(ImageSource::Bytes(_, bytes)) = source_of(
            r#"<svg><path fill="currentcolor" stroke="CURRENTCOLOR"/></svg>"#,
            Color32::from_rgb(0x12, 0x34, 0x56),
        ) else {
            panic!("expected SVG bytes");
        };
        let svg_txt = String::from_utf8(bytes).unwrap();
        assert!(
            svg_txt.contains(r##"fill="#123456""##) && svg_txt.contains(r##"stroke="#123456""##),
            "case-insensitive currentcolor must replace cleanly: {svg_txt}"
        );

        // Balanced matching_paren in Xf::parse, blur_radius, brightness, background_url.
        let xf = Xf::parse(
            "translateX(calc(-50% + 10px)) translateY(calc(4px + 6px))",
            14.0,
        );
        assert!(
            (xf.fx - (-0.5)).abs() < 1e-4 && (xf.tx - 10.0).abs() < 1e-3,
            "{xf:?}"
        );
        assert!((xf.ty - 10.0).abs() < 1e-3, "{xf:?}");
        assert_eq!(blur_radius("blur(calc(4px * 2))"), Some("calc(4px * 2)"));
        assert_eq!(
            background_url(r#"URL("https://example.com/a(1).png")"#),
            Some("https://example.com/a(1).png")
        );
        assert_eq!(parse_bg_repeat(Some("no-repeat")), (false, false));
        assert_eq!(parse_bg_repeat(Some("repeat-x")), (true, false));
        assert_eq!(parse_bg_repeat(Some("repeat-y")), (false, true));
        assert_eq!(parse_bg_repeat(Some("repeat no-repeat")), (true, false));

        // Stable floating overlay sorting by (z_index, original_index).
        let mk = |id, z: &str| VNode {
            id,
            tag: "div".into(),
            style: Style {
                position: Some("fixed".into()),
                z_index: Some(z.into()),
                ..Style::default()
            },
            ..Default::default()
        };
        let list = [mk(1, "10"), mk(2, "2"), mk(3, "10"), mk(4, "0")];
        let ordered: Vec<u64> = sorted_floating_nodes(list.iter())
            .into_iter()
            .map(|(_, n)| n.id)
            .collect();
        assert_eq!(ordered, vec![4, 2, 1, 3]);

        // Flex `order` controls painted child order in draw_box.
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let row = VNode {
            id: 7010,
            tag: "div".into(),
            style: Style {
                display: Some("flex".into()),
                ..Style::default()
            },
            children: vec![
                VNode {
                    id: 7011,
                    tag: "div".into(),
                    style: Style {
                        order: Some("2".into()),
                        width: Some("30px".into()),
                        height: Some("20px".into()),
                        background_color: Some("#ff0000".into()),
                        ..Style::default()
                    },
                    ..Default::default()
                },
                VNode {
                    id: 7012,
                    tag: "div".into(),
                    style: Style {
                        order: Some("-1".into()),
                        width: Some("30px".into()),
                        height: Some("20px".into()),
                        background_color: Some("#00ff00".into()),
                        ..Style::default()
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &row, Inherit::root(ui), &cx);
        });
        out.textures_delta.clear();
        let mut red_x = None;
        let mut green_x = None;
        fn find_rg(s: &egui::Shape, r: &mut Option<f32>, g: &mut Option<f32>) {
            match s {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(255, 0, 0) => {
                    *r = Some(rect.rect.min.x);
                }
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(0, 255, 0) => {
                    *g = Some(rect.rect.min.x);
                }
                egui::Shape::Vec(v) => v.iter().for_each(|x| find_rg(x, r, g)),
                _ => {}
            }
        }
        for s in &out.shapes {
            find_rg(&s.shape, &mut red_x, &mut green_x);
        }
        assert!(
            green_x.unwrap() < red_x.unwrap(),
            "order:-1 green must lay out left of order:2 red: green={green_x:?} red={red_x:?}"
        );

        // Content-sized box with `border-radius: 50%` resolves against laid-out rect on Frame 1.
        let mut vars_r = BTreeMap::new();
        vars_r.insert("--pill-r".into(), "50%".into());
        let cx_r = Cx {
            vars: &vars_r,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let pill = VNode {
            id: 7015,
            tag: "div".into(),
            style: Style {
                padding: Some("10px 20px".into()),
                border_radius: Some("var(--pill-r)".into()),
                background_color: Some("#3d6fd9".into()),
                ..Style::default()
            },
            text: Some("OK".into()),
            ..Default::default()
        };
        let mut out_pill = ctx.run_ui(Default::default(), |ui| {
            draw(ui, &pill, Inherit::root(ui), &cx_r);
        });
        out_pill.textures_delta.clear();
        fn has_rounded_blue(s: &egui::Shape) -> bool {
            match s {
                egui::Shape::Rect(r) if r.fill == Color32::from_rgb(0x3d, 0x6f, 0xd9) => {
                    r.corner_radius.nw > 0
                }
                egui::Shape::Circle(c) if c.fill == Color32::from_rgb(0x3d, 0x6f, 0xd9) => true,
                egui::Shape::Vec(v) => v.iter().any(has_rounded_blue),
                _ => false,
            }
        }
        assert!(
            out_pill.shapes.iter().any(|s| has_rounded_blue(&s.shape)),
            "content-sized element with border-radius: var(--pill-r) (50%) must round on Frame 1"
        );
    }

    #[test]
    fn light_background_form_controls_and_range_thumb_use_dark_contrast() {
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let range = VNode {
            id: 7020,
            tag: "input".into(),
            attrs: vec![
                ("type".into(), "range".into()),
                ("min".into(), "0".into()),
                ("max".into(), "100".into()),
                ("value".into(), "50".into()),
            ],
            track: Some(Box::new(Style {
                height: Some("4px".into()),
                background_color: Some("#cccccc".into()),
                ..Style::default()
            })),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut val = 50.0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            styled_range(
                ui,
                &range,
                vec2(120.0, 20.0),
                &cx,
                Color32::WHITE,
                [0.0, 100.0, 1.0],
                &mut val,
            );
        });
        out.textures_delta.clear();
        let thumb_fill = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Circle(c) => Some(c.fill),
            _ => None,
        });
        assert!(
            thumb_fill.is_some_and(|c| luminance(c) < 0.2),
            "fallback range thumb on white background must be dark, got {thumb_fill:?}"
        );
    }

    #[test]
    fn bounded_lru_evicts_blurred_and_dynamic_images_and_broken_url_does_not_spin() {
        let mut blur_lru: BoundedLru<u32, u32> = BoundedLru::new(2);
        assert_eq!(blur_lru.insert(1, 10), None);
        assert_eq!(blur_lru.insert(2, 20), None);
        // Touch key 1 so key 2 becomes LRU.
        assert_eq!(blur_lru.get(&1), Some(&10));
        assert_eq!(blur_lru.insert(3, 30), Some((2, 20)));
        assert_eq!(blur_lru.get(&2), None);
        assert_eq!(blur_lru.get(&1), Some(&10));

        let mut dyn_lru = DynamicImageLru::new(2);
        assert_eq!(dyn_lru.touch("bytes://luna-svg-0001.svg"), None);
        assert_eq!(dyn_lru.touch("bytes://luna-svg-0002.svg"), None);
        assert_eq!(dyn_lru.touch("bytes://luna-svg-0001.svg"), None);
        assert_eq!(
            dyn_lru.touch("bytes://luna-img-0003.png").as_deref(),
            Some("bytes://luna-svg-0002.svg")
        );

        // Broken image URL (Err) must NOT spin at 10Hz, and Pending repaints
        // must pause when `theme::unseen(ctx)` (Background power budget).
        struct StubTextureLoader;
        impl egui::load::TextureLoader for StubTextureLoader {
            fn id(&self) -> &str {
                "plugin_slots::tests::StubTextureLoader"
            }
            fn load(
                &self,
                _ctx: &egui::Context,
                uri: &str,
                _opts: egui::TextureOptions,
                _size_hint: egui::load::SizeHint,
            ) -> egui::load::TextureLoadResult {
                if uri.contains("broken.invalid") {
                    Err(egui::load::LoadError::Loading("broken".into()))
                } else if uri.contains("pending.invalid") {
                    Ok(egui::load::TexturePoll::Pending { size: None })
                } else {
                    Err(egui::load::LoadError::NotSupported)
                }
            }
            fn forget(&self, _uri: &str) {}
            fn forget_all(&self) {}
            fn byte_size(&self) -> usize {
                0
            }
        }
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [800.0, 600.0],
            keyframes: &keyframes,
        };
        let run_bg = |ctx: &egui::Context, style: &Style, frames: usize| {
            let mut delay = std::time::Duration::ZERO;
            for step in 0..frames {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        time: Some(step as f64 * 0.5),
                        ..Default::default()
                    },
                    |ui| {
                        let idx = ui.painter().add(egui::Shape::Noop);
                        paint_background(
                            ui,
                            idx,
                            Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0)),
                            style,
                            0.0,
                            CornerRadius::ZERO,
                            &cx,
                        );
                    },
                );
                out.textures_delta.clear();
                delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            }
            delay
        };

        let ctx = egui::Context::default();
        ctx.add_texture_loader(std::sync::Arc::new(StubTextureLoader));
        let broken = Style {
            background_image: Some("url(https://broken.invalid/a.png)".into()),
            ..Style::default()
        };
        let delay_broken = run_bg(&ctx, &broken, 4);
        assert!(
            delay_broken > std::time::Duration::from_secs(1),
            "broken background image must not spin at 10Hz: repaint_delay={delay_broken:?}"
        );

        let pending = Style {
            background_image: Some("url(https://pending.invalid/b.png)".into()),
            ..Style::default()
        };
        let delay_pending_visible = run_bg(&ctx, &pending, 4);
        assert!(
            delay_pending_visible <= std::time::Duration::from_millis(150),
            "visible pending background image should schedule 100ms repaint: {delay_pending_visible:?}"
        );

        crate::theme::set_budget(&ctx, crate::power::Budget::Background);
        let delay_pending_unseen = run_bg(&ctx, &pending, 4);
        assert!(
            delay_pending_unseen > std::time::Duration::from_secs(1),
            "unseen pending background image must not schedule repaints: {delay_pending_unseen:?}"
        );

        // Also verify real ImageCrateLoader with invalid data: PNG bytes settles to no repaint spin.
        let ctx_real = egui::Context::default();
        egui_extras::install_image_loaders(&ctx_real);
        let broken_data = Style {
            background_image: Some("url(data:image/png;base64,bm90LWEtcG5n)".into()),
            ..Style::default()
        };
        let _ = run_bg(&ctx_real, &broken_data, 1);
        for _ in 0..400 {
            if !ctx_real.has_pending_images() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !ctx_real.has_pending_images(),
            "invalid data: PNG should finish failing in ImageCrateLoader"
        );
        let delay_real = run_bg(&ctx_real, &broken_data, 4);
        assert!(
            delay_real > std::time::Duration::from_secs(1),
            "broken data: background image must not spin after decode error: repaint_delay={delay_real:?}"
        );
    }

    #[test]
    fn css_color_strictly_validates_css_number_tokens() {
        // Invalid trailing dot (`0.`), NaN, infinity, and trailing junk must return None.
        assert_eq!(css::color("rgba(255, 255, 255, 0.)"), None);
        assert_eq!(css::color("rgba(255., 255, 255, 0.5)"), None);
        assert_eq!(css::color("rgba(255, 255, 255, nan)"), None);
        assert_eq!(css::color("rgba(255, 255, 255, inf)"), None);
        assert_eq!(css::color("rgba(255, 255, 255, -inf)"), None);
        assert_eq!(css::color("rgba(255, 255, 255, 0.5px)"), None);
        assert_eq!(css::color("rgb(255, 0, 0, 0.5, 1)"), None);
        assert_eq!(css::color("rgb(10deg, 0, 0)"), None);

        // Valid CSS <number-token> forms still parse accurately.
        assert_eq!(
            css::color("rgba(255, 255, 255, .5)"),
            Some(Color32::from_rgba_unmultiplied(255, 255, 255, 128))
        );
        assert_eq!(
            css::color("rgb(1e2, 50, 0)"),
            Some(Color32::from_rgb(100, 50, 0))
        );
        assert_eq!(
            css::color("hsl(120deg, 100%, 50%)"),
            Some(Color32::from_rgb(0, 255, 0))
        );
    }

    #[test]
    fn resolve_bg_position_parses_1_2_3_4_values_important_and_calc() {
        let box_sz = vec2(200.0, 100.0);
        let img_sz = vec2(40.0, 20.0);
        let vp = [1000.0, 500.0];
        // free_x = 160, free_y = 80.
        assert_eq!(
            resolve_bg_position(Some("center !important"), box_sz, img_sz, 14.0, vp),
            vec2(80.0, 40.0)
        );
        assert_eq!(
            resolve_bg_position(Some("center left"), box_sz, img_sz, 14.0, vp),
            vec2(0.0, 40.0)
        );
        assert_eq!(
            resolve_bg_position(Some("center right"), box_sz, img_sz, 14.0, vp),
            vec2(160.0, 40.0)
        );
        assert_eq!(
            resolve_bg_position(
                Some("right 10px bottom 20px !important"),
                box_sz,
                img_sz,
                14.0,
                vp
            ),
            vec2(150.0, 60.0)
        );
        assert_eq!(
            resolve_bg_position(Some("right 10px center"), box_sz, img_sz, 14.0, vp),
            vec2(150.0, 40.0)
        );
        assert_eq!(
            resolve_bg_position(Some("center bottom 20px"), box_sz, img_sz, 14.0, vp),
            vec2(80.0, 60.0)
        );
        assert_eq!(
            resolve_bg_position(
                Some("left -5px top calc(50% - 10px)"),
                box_sz,
                img_sz,
                14.0,
                vp
            ),
            vec2(-5.0, 30.0)
        );
        assert_eq!(
            resolve_bg_position(Some("2em 10vh"), box_sz, img_sz, 14.0, vp),
            vec2(28.0, 50.0)
        );
        assert_eq!(
            parse_bg_repeat(Some("no-repeat !important")),
            (false, false)
        );
    }

    #[test]
    fn relative_colors_support_percentages_calc_and_all_color5_spaces() {
        // rgb(from ...) with percentage alpha and calc() channels.
        let c1 = css::color("rgb(from #336699 r g b / 50%)").expect("rgb pct alpha");
        assert_eq!(c1, Color32::from_rgba_unmultiplied(0x33, 0x66, 0x99, 128));

        let c2 = css::color(
            "rgb(from rgba(200, 100, 50, 0.8) calc(r * 0.5) 10% calc(b + 10) / calc(alpha * 0.5))",
        )
        .expect("rgb calc + pct");
        assert_eq!(c2, Color32::from_rgba_unmultiplied(100, 26, 60, 102));

        // hsl(from ...) hue shift by 120deg turns pure red into pure green.
        let c3 = css::color("hsl(from #ff0000 calc(h + 120deg) s l)").expect("hsl hue rotate");
        let [r, g, b, a] = c3.to_srgba_unmultiplied();
        assert!(r <= 2 && g >= 253 && b <= 2 && a == 255, "{c3:?}");

        // hwb(from ...) percentage whiteness/blackness.
        let c4 = css::color("hwb(from #ff0000 h 0% 50% / 50%)").expect("hwb pct");
        let [r, g, b, a] = c4.to_srgba_unmultiplied();
        assert!(
            (r as i32 - 128).abs() <= 2 && g <= 2 && b <= 2 && (a as i32 - 128).abs() <= 1,
            "{c4:?}"
        );

        // oklch(from ...) with calc() lightness/chroma/hue and percentage alpha.
        let base = css::color("#4488cc").unwrap();
        let lighter = css::color("oklch(from #4488cc calc(l + 0.15) c h / 80%)").expect("oklch");
        assert_eq!(lighter.a(), 204);
        assert!(
            lighter.r() > base.r() && lighter.g() > base.g(),
            "oklch +0.15 lightness must brighten color: base={base:?}, lighter={lighter:?}"
        );

        // oklab(from ...) with none channel and clamp().
        let lab = css::color("oklab(from #4488cc clamp(0.2, calc(l + 0.1), 0.9) none b / 50%)")
            .expect("oklab clamp + none");
        assert_eq!(lab.a(), 128);

        // Nested origin expression (color-mix inside relative rgb).
        let nested = css::color("rgb(from color-mix(in srgb, #ff0000, #0000ff) r g b / 25%)")
            .expect("nested color-mix origin");
        assert_eq!(nested, Color32::from_rgba_unmultiplied(128, 0, 128, 64));

        // `color(from ...)` across srgb, srgb-linear, display-p3, a98-rgb,
        // prophoto-rgb, rec2020, xyz-d65, and xyz-d50.
        let srgb_rel = css::color("color(from #336699 srgb r g b / 50%)").expect("color srgb");
        assert_eq!(
            srgb_rel,
            Color32::from_rgba_unmultiplied(0x33, 0x66, 0x99, 128)
        );

        let srgb_calc =
            css::color("color(from #ff8000 srgb calc(r * 0.5) g 0.25 / calc(alpha * 0.5))")
                .expect("color srgb calc");
        assert_eq!(
            srgb_calc,
            Color32::from_rgba_unmultiplied(128, 128, 64, 128)
        );

        let lin_rel = css::color("color(from #336699 srgb-linear r g b)").expect("srgb-linear");
        let [lr, lg, lb, la] = lin_rel.to_srgba_unmultiplied();
        assert!(
            (lr as i32 - 0x33).abs() <= 1
                && (lg as i32 - 0x66).abs() <= 1
                && (lb as i32 - 0x99).abs() <= 1
                && la == 255,
            "{lin_rel:?}"
        );

        for space in ["display-p3", "a98-rgb", "prophoto-rgb", "rec2020"] {
            let expr = format!("color(from #336699 {space} r g b / 75%)");
            let rt =
                css::color(&expr).unwrap_or_else(|| panic!("color(from ...) failed for {space}"));
            let [r, g, b, a] = rt.to_srgba_unmultiplied();
            assert!(
                (r as i32 - 0x33).abs() <= 2
                    && (g as i32 - 0x66).abs() <= 2
                    && (b as i32 - 0x99).abs() <= 2
                    && (a as i32 - 191).abs() <= 1,
                "round-trip mismatch for {space}: got {rt:?}"
            );
        }

        for space in ["xyz", "xyz-d65", "xyz-d50"] {
            let expr = format!("color(from #336699 {space} x y z)");
            let rt =
                css::color(&expr).unwrap_or_else(|| panic!("color(from ...) failed for {space}"));
            let [r, g, b, a] = rt.to_srgba_unmultiplied();
            assert!(
                (r as i32 - 0x33).abs() <= 2
                    && (g as i32 - 0x66).abs() <= 2
                    && (b as i32 - 0x99).abs() <= 2
                    && a == 255,
                "round-trip mismatch for {space}: got {rt:?}"
            );
        }

        // Unknown space in `color(from ...)` must fail cleanly.
        assert_eq!(css::color("color(from #ff0000 bogus-space r g b)"), None);
    }

    #[test]
    fn clip_path_inset_parses_1_to_4_sides_and_round_corners() {
        let host = Rect::from_min_size(egui::pos2(100.0, 200.0), egui::vec2(200.0, 100.0));
        let (r0, c0) =
            css::parse_clip_path_inset("inset(0)", host, 14.0, [1280.0, 800.0]).expect("inset(0)");
        assert_eq!(r0, host);
        assert_eq!(c0, None);

        let (r1, c1) = css::parse_clip_path_inset(
            "inset(10% 20px 15px 5% round 12px 6px)",
            host,
            14.0,
            [1280.0, 800.0],
        )
        .expect("4-side inset + round");
        assert_eq!(
            r1,
            Rect::from_min_max(egui::pos2(110.0, 210.0), egui::pos2(280.0, 285.0))
        );
        assert_eq!(
            c1,
            Some(CornerRadius {
                nw: 12,
                ne: 6,
                se: 12,
                sw: 6
            })
        );

        let (empty, _) = css::parse_clip_path_inset("inset(60%)", host, 14.0, [1280.0, 800.0])
            .expect("collapsing inset");
        assert_eq!(empty, Rect::NOTHING);
    }

    #[test]
    fn grid_auto_fill_minmax_and_placement() {
        let cols = grid_columns(
            "repeat(auto-fill, minmax(180px, 1fr))",
            600.0,
            10.0,
            16.0,
            [1280.0, 800.0],
            &[],
        )
        .expect("auto-fill grid");
        assert_eq!(cols.len(), 3);
        for w in cols {
            assert!((w - 580.0 / 3.0).abs() < 0.05, "unexpected width {w}");
        }

        let constrained = grid_columns(
            "minmax(200px, 1fr) minmax(50px, 1fr)",
            300.0,
            0.0,
            16.0,
            [1280.0, 800.0],
            &[],
        )
        .expect("minmax min preserved");
        assert_eq!(constrained, vec![200.0, 100.0]);

        assert_eq!(
            parse_grid_placement(Some("1 / -1"), 4),
            GridPlacement {
                start: Some(0),
                span: 4
            }
        );
        assert_eq!(
            parse_grid_placement(Some("span 2"), 4),
            GridPlacement {
                start: None,
                span: 2
            }
        );
        assert_eq!(
            parse_grid_placement(Some("2 / 4"), 4),
            GridPlacement {
                start: Some(1),
                span: 2
            }
        );
    }

    #[test]
    fn flex_longhands_and_margin_auto_helpers() {
        let vars = BTreeMap::new();
        let keyframes = BTreeMap::new();
        let cx = Cx {
            vars: &vars,
            viewport: [1280.0, 800.0],
            keyframes: &keyframes,
        };
        let s = Style {
            flex_grow: Some("2".into()),
            flex_shrink: Some("0".into()),
            flex_basis: Some("180px".into()),
            ..Style::default()
        };
        assert_eq!(flex_grow(&s), 2.0);
        assert_eq!(flex_shrink(&s), 0.0);
        assert_eq!(flex_basis(&s, 14.0, 600.0, &cx), Some(180.0));

        let shorthand = Style {
            flex: Some("0 0 120px".into()),
            ..Style::default()
        };
        assert_eq!(flex_grow(&shorthand), 0.0);
        assert_eq!(flex_shrink(&shorthand), 0.0);
        assert_eq!(flex_basis(&shorthand, 14.0, 600.0, &cx), Some(120.0));

        assert_eq!(
            margin_sides_auto(&Style {
                margin: Some("auto".into()),
                ..Style::default()
            }),
            [true, true, true, true]
        );
        assert_eq!(
            margin_sides_auto(&Style {
                margin: Some("0 auto".into()),
                margin_left: Some("12px".into()),
                ..Style::default()
            }),
            [false, true, false, false]
        );
    }

    #[test]
    fn css_color_strips_important_on_color_mix() {
        let base =
            css::color("color-mix(in srgb, #ffffff, transparent 70%)").expect("plain color-mix");
        assert_eq!(
            css::color("color-mix(in srgb, #ffffff, transparent 70%) !important"),
            Some(base)
        );
        assert_eq!(
            css::color("color-mix(in srgb, #ffffff, transparent 70%) ! IMPORTANT"),
            Some(base)
        );
    }

    #[test]
    fn object_fit_cover_uv_center_crops_wider_and_taller_images() {
        // 200x100 wide image inside 100x100 square -> crop 25% off left and right.
        let wide = object_fit_cover_uv(vec2(200.0, 100.0), vec2(100.0, 100.0));
        assert!((wide.min.x - 0.25).abs() < 1e-4, "{wide:?}");
        assert!((wide.max.x - 0.75).abs() < 1e-4, "{wide:?}");
        assert!((wide.min.y - 0.0).abs() < 1e-4, "{wide:?}");
        assert!((wide.max.y - 1.0).abs() < 1e-4, "{wide:?}");

        // 100x200 tall image inside 100x100 square -> crop 25% off top and bottom.
        let tall = object_fit_cover_uv(vec2(100.0, 200.0), vec2(100.0, 100.0));
        assert!((tall.min.x - 0.0).abs() < 1e-4, "{tall:?}");
        assert!((tall.max.x - 1.0).abs() < 1e-4, "{tall:?}");
        assert!((tall.min.y - 0.25).abs() < 1e-4, "{tall:?}");
        assert!((tall.max.y - 0.75).abs() < 1e-4, "{tall:?}");
    }

    #[test]
    fn xf_parse_preserves_negative_axis_flips() {
        let fx = Xf::parse("scaleX(-1)", 14.0);
        assert!(fx.flip_x && !fx.flip_y);
        let fy = Xf::parse("scaleY(-2)", 14.0);
        assert!(!fy.flip_x && fy.flip_y);
        let both = Xf::parse("scale(-1, -1.5)", 14.0);
        assert!(both.flip_x && both.flip_y);
        assert!((both.scale - 1.25).abs() < 1e-4);
    }

    #[test]
    fn details_collapsed_hides_body_and_shows_summary_chevron() {
        let make_details = |open: bool| VNode {
            id: 500,
            tag: "details".into(),
            attrs: if open {
                vec![("open".into(), String::new())]
            } else {
                Vec::new()
            },
            children: vec![
                VNode {
                    id: 501,
                    tag: "summary".into(),
                    children: vec![VNode {
                        id: 502,
                        tag: "#text".into(),
                        text: Some("More info".into()),
                        ..VNode::default()
                    }],
                    ..VNode::default()
                },
                VNode {
                    id: 503,
                    tag: "div".into(),
                    children: vec![VNode {
                        id: 504,
                        tag: "#text".into(),
                        text: Some("Hidden body".into()),
                        ..VNode::default()
                    }],
                    ..VNode::default()
                },
            ],
            ..VNode::default()
        };
        let collect_texts = |node: VNode| -> Vec<String> {
            fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            walk(s, out);
                        }
                    }
                    _ => {}
                }
            }
            let ctx = egui::Context::default();
            let o = DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "main".into(),
                    position: Position::Append,
                    nodes: vec![node],
                }],
                ..DomOverlay::default()
            };
            plugin_dom::test_overlay(Some(o));
            let mut texts = Vec::new();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                inline(ui, "main", Position::Append);
            });
            for clipped in &out.shapes {
                walk(&clipped.shape, &mut texts);
            }
            out.textures_delta.clear();
            plugin_dom::test_overlay(None);
            texts
        };

        let closed = collect_texts(make_details(false));
        assert!(
            closed.iter().any(|t| t.contains("▸")),
            "closed details must paint collapsed chevron: {closed:?}"
        );
        assert!(
            closed.iter().any(|t| t.contains("More info")),
            "closed details must paint summary text: {closed:?}"
        );
        assert!(
            !closed.iter().any(|t| t.contains("Hidden body")),
            "closed details must hide non-summary children: {closed:?}"
        );

        let opened = collect_texts(make_details(true));
        assert!(
            opened.iter().any(|t| t.contains("▾")),
            "open details must paint expanded chevron: {opened:?}"
        );
        assert!(
            opened.iter().any(|t| t.contains("Hidden body")),
            "open details must paint body children: {opened:?}"
        );
    }

    #[test]
    fn title_tooltip_shows_on_non_button_div_element() {
        fn has_text(shape: &egui::Shape, needle: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text().contains(needle),
                egui::Shape::Vec(v) => v.iter().any(|s| has_text(s, needle)),
                _ => false,
            }
        }
        let div = VNode {
            id: 600,
            tag: "div".into(),
            attrs: vec![("title".into(), "Total Play Time of Remaining Queue".into())],
            children: vec![VNode {
                id: 601,
                tag: "#text".into(),
                text: Some("00:42:10".into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
        let o = DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: "main".into(),
                position: Position::Append,
                nodes: vec![div],
            }],
            ..DomOverlay::default()
        };
        plugin_dom::test_overlay(Some(o));
        let mut rect = Rect::NOTHING;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let before = ui.cursor().min;
            inline(ui, "main", Position::Append);
            rect = Rect::from_min_max(before, ui.min_rect().max);
        });
        out.textures_delta.clear();

        let mut tooltip_shown = false;
        for step in 0..3 {
            let mut raw = egui::RawInput {
                time: Some(1.0 + f64::from(step)),
                ..egui::RawInput::default()
            };
            if step == 0 {
                raw.events.push(egui::Event::PointerMoved(rect.center()));
            }
            let mut out = ctx.run_ui(raw, |ui| {
                inline(ui, "main", Position::Append);
            });
            if out
                .shapes
                .iter()
                .any(|c| has_text(&c.shape, "Total Play Time of Remaining Queue"))
            {
                tooltip_shown = true;
            }
            out.textures_delta.clear();
        }
        plugin_dom::test_overlay(None);
        assert!(
            tooltip_shown,
            "non-button <div> with title attribute must show tooltip on hover"
        );
    }

    #[test]
    fn inline_svg_respects_viewbox_aspect_ratio_and_em_attrs() {
        let wide_svg = VNode {
            id: 700,
            tag: "svg".into(),
            attrs: vec![("height".into(), "20".into())],
            markup: Some(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 24"><rect width="120" height="24"/></svg>"#
                    .into(),
            ),
            ..VNode::default()
        };
        let size = layout(
            DomOverlay {
                version: 1,
                injected: vec![Injected {
                    anchor: "main".into(),
                    position: Position::Append,
                    nodes: vec![wide_svg],
                }],
                ..DomOverlay::default()
            },
            "main",
        );
        assert!(
            (size.x - 100.0).abs() < 2.0 && (size.y - 20.0).abs() < 2.0,
            "viewBox 120x24 at height=20 must size to ~100x20, got {size:?}"
        );
    }

    #[test]
    fn color_mix_separates_glued_percentages_after_closing_paren() {
        let a = css::color("color-mix(in srgb, rgb(255, 0, 128)60%, rgb(0, 128, 255)40%)")
            .expect("rgb()60% glued percent");
        let b = css::color("color-mix(in srgb, rgb(255, 0, 128) 60%, rgb(0, 128, 255) 40%)")
            .expect("spaced percent");
        assert_eq!(a, b);

        let nested = css::color(
            "color-mix(in srgb, color-mix(in srgb, rgb(255, 100, 200)60%, white)35%, rgb(19, 5, 65)95%)",
        )
        .expect("nested color-mix(...)35% glued percent");
        assert!(nested.a() > 0);
    }

    #[test]
    fn css_too_deep_skips_quoted_strings_and_escapes() {
        let quoted = format!("{}{}", r#":is([a=")"]"#.repeat(40), ")".repeat(40));
        assert!(
            css::too_deep(&quoted),
            "quoted closing parens must not cancel nesting depth"
        );
        let single_quoted = format!("{}{}", ":is([a=')']".repeat(40), ")".repeat(40));
        assert!(css::too_deep(&single_quoted));
        let escaped = format!("{}{}", r":is(.a\)".repeat(40), ")".repeat(40));
        assert!(
            css::too_deep(&escaped),
            "escaped closing parens must not cancel nesting depth"
        );
        let depth_32 = format!("{}{}", "(".repeat(32), ")".repeat(32));
        let depth_33 = format!("{}{}", "(".repeat(33), ")".repeat(33));
        assert!(!css::too_deep(&depth_32));
        assert!(css::too_deep(&depth_33));
    }

    #[test]
    fn resolve_vars_cow_aborts_cleanly_on_overflow_without_oversized_tail() {
        let mut vars = BTreeMap::new();
        vars.insert("--s".into(), "a".repeat(16_000));
        vars.insert("--m".into(), "var(--s)".repeat(300));
        let resolved = css::resolve_vars_cow("var(--m)", &vars);
        assert!(
            resolved.len() <= 4 << 20,
            "resolved length exceeded MAX_RESOLVED: {}",
            resolved.len()
        );
        assert!(
            !resolved.contains("var("),
            "overflow must abort cleanly without appending unexpanded var() tails"
        );

        let oversized_prefix = format!("{}var(--s)", "x".repeat((4 << 20) + 128));
        let aborted = css::resolve_vars_cow(&oversized_prefix, &vars);
        assert!(aborted.len() <= 4 << 20);
        assert!(!aborted.contains("var("));
    }

    #[test]
    fn css_color_rejects_trailing_garbage_and_unclosed_parens() {
        for bad in [
            "rgb(255, 0, 0) junk",
            "rgba(255, 0, 0, 0.5) extra",
            "rgb(255, 0, 0",
            "hsl(120, 100%, 50%) trailing",
            "hsl(120, 100%, 50%",
            "color-mix(in srgb, red, blue) junk",
            "color-mix(in srgb, red, blue",
            "oklch(0.7 0.2 120) trailing",
            "rgb(from red r g b) trailing",
        ] {
            assert_eq!(css::color(bad), None, "must reject {bad:?}");
        }
        assert_eq!(
            css::color("rgb(255, 0, 0)"),
            Some(Color32::from_rgb(255, 0, 0))
        );
        assert_eq!(
            css::color("rgb(255, 0, 0) !important"),
            Some(Color32::from_rgb(255, 0, 0))
        );
    }

    #[test]
    fn transformed_element_reports_transformed_hit_rect_node_drawn_and_app_region() {
        let line = |id: u64| {
            json!({
                "id": id, "tag": "div", "listens": ["click"],
                "style": { "width": "200px", "height": "30px", "app-region": "drag" },
            })
        };
        let view = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "100px", "top": "100px",
                "width": "200px", "height": "60px", "overflow": "hidden",
            },
            "children": [{
                "id": 2, "tag": "div",
                "style": { "transform": "translateY(-60px)" },
                "children": [line(3), line(4), line(5), line(6)],
            }],
        }]);
        let nodes: Vec<VNode> = serde_json::from_value(view).unwrap();
        let overlay = std::sync::Arc::new(DomOverlay {
            version: 1,
            hover: true,
            measure: vec![5],
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes,
            }],
            ..DomOverlay::default()
        });
        let ctx = app_fonts_ctx();
        let at = egui::pos2(150.0, 115.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: LEFT,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut last_scope = plugin_dom::PageScope::default();
        let mut clicks = Vec::new();
        for (i, events) in [
            vec![],
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![],
            vec![press(true)],
            vec![press(false)],
        ]
        .into_iter()
        .enumerate()
        {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                time: Some(i as f64 * 0.1),
                events,
                ..egui::RawInput::default()
            };
            let prev_under = last_scope.under_pointer.top().map(|h| h.id);
            let mut out = ctx.run_ui(input, |ui| {
                let scope = plugin_dom::PageScope {
                    overlay: overlay.clone(),
                    viewport: [1400.0, 900.0],
                    last_under_pointer: prev_under,
                    ..plugin_dom::PageScope::default()
                };
                let ((), finished) = plugin_dom::with_page(scope, || floating(ui));
                clicks.extend(
                    finished
                        .events
                        .iter()
                        .filter(|e| e.kind == "click")
                        .cloned(),
                );
                last_scope = finished;
            });
            out.textures_delta.clear();
        }

        let measured = last_scope
            .node_rects
            .iter()
            .find(|(id, _)| *id == 5)
            .map(|(_, r)| *r)
            .expect("node 5 measured");
        assert!(
            (measured[1] - 100.0).abs() < 1.5,
            "node_drawn must apply transform: {measured:?}"
        );
        assert!(
            last_scope
                .regions
                .iter()
                .any(|(r, drag)| *drag && (r.min.y - 100.0).abs() < 1.5 && r.contains(at)),
            "app_region drag rect must apply transform: {:?}",
            last_scope.regions
        );
        let hit = last_scope.under_pointer.top().expect("hit under pointer");
        assert_eq!(hit.id, 5);
        assert!(
            hit.rect.contains(at) && (hit.rect.min.y - 100.0).abs() < 1.5,
            "Hit.rect must be transformed: {:?}",
            hit.rect
        );
        let click = clicks.first().expect("click delivered");
        assert_eq!(click.target, DomTarget::Node(5));
        let rect_y = click.data["rect"][1].as_f64().unwrap();
        assert!(
            (rect_y - 100.0).abs() < 1.5,
            "click data[rect] must be transformed: {:?}",
            click.data["rect"]
        );
    }

    #[test]
    fn text_input_click_inside_clickable_panel_emits_no_spurious_blur_or_refocus() {
        let at = egui::pos2(150.0, 115.0);
        for touch in [false, true] {
            let field = json!({
                "id": 2, "tag": "input", "listens": ["click", "focus", "blur"],
                "style": { "width": "200px", "height": "30px" },
            });
            let mut frames = click_at(at, LEFT, touch);
            frames.extend(click_at(at, LEFT, touch));
            frames.push(vec![]);
            let done = played(panel(&["click"], field), frames);
            let focus_count = done
                .events
                .iter()
                .filter(|e| e.target == DomTarget::Node(2) && e.kind == "focus")
                .count();
            let blur_count = done
                .events
                .iter()
                .filter(|e| e.target == DomTarget::Node(2) && e.kind == "blur")
                .count();
            assert_eq!(focus_count, 1, "touch={touch}: {:?}", done.events);
            assert_eq!(blur_count, 0, "touch={touch}: {:?}", done.events);
        }
    }

    #[test]
    fn inert_wrapper_touch_tap_and_immediate_passthrough_have_no_lag() {
        let page = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "0px", "top": "0px", "right": "0px",
                "bottom": "0px", "pointer-events": "none", "z-index": "10",
            },
            "children": [{
                "id": 6, "tag": "div", "listens": ["click"],
                "style": {
                    "position": "absolute", "left": "0px", "top": "0px",
                    "width": "1400px", "height": "900px", "z-index": "-1",
                },
            }, {
                "id": 4, "tag": "div", "listens": ["click"],
                "style": {
                    "position": "absolute", "left": "0px", "top": "0px",
                    "width": "1400px", "height": "900px", "z-index": "1",
                },
            }, {
                "id": 5, "tag": "div", "listens": ["click"],
                "style": { "width": "100%", "height": "100%" },
                "children": [{
                    "id": 2, "tag": "div",
                    "style": {
                        "position": "absolute", "left": "500px", "top": "100px",
                        "width": "200px", "height": "50px", "pointer-events": "auto",
                    },
                    "children": [{
                        "id": 3, "tag": "button", "listens": ["click"],
                        "style": { "width": "80px", "height": "30px" },
                    }],
                }],
            }],
        }]);
        // Single-frame touch tap (PointerMoved + Press in the same frame) with
        // no prior hover frames on the button.
        let mut frames = click_at(egui::pos2(520.0, 115.0), LEFT, true);
        // Move off the button onto the inherited-inert canvas/wrapper with ZERO
        // settle frames and click there: must pass through to native background.
        let outside = egui::pos2(300.0, 300.0);
        frames.push(vec![
            egui::Event::PointerMoved(outside),
            egui::Event::PointerButton {
                pos: outside,
                button: LEFT,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        frames.push(vec![egui::Event::PointerButton {
            pos: outside,
            button: LEFT,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let mut done = played(page, frames);
        done.events.retain(|e| e.kind == "click");
        let clicked: Vec<_> = done.events.into_iter().map(|e| e.target).collect();
        assert_eq!(clicked, [DomTarget::Node(3)]);
        assert_eq!(
            done.over,
            Some(DomTarget::Host(String::new())),
            "children inheriting pointer-events: none must stay inert"
        );
        assert_eq!(
            done.ctx.layer_id_at(outside),
            Some(egui::LayerId::background()),
            "pointer outside interactive child must hit native background immediately"
        );
    }

    #[test]
    fn transform_scale_zero_skips_drawing_without_non_finite_rects() {
        let view = json!([{
            "id": 1, "tag": "div",
            "style": {
                "position": "fixed", "left": "100px", "top": "100px",
                "width": "200px", "height": "60px", "transform": "scale(0)",
            },
            "children": [{
                "id": 2, "tag": "button", "listens": ["click"],
                "style": { "width": "80px", "height": "30px", "background-color": "#ff0000" },
            }],
        }]);
        let done = played(view, vec![vec![], vec![]]);
        assert!(
            SHOWN_AT.get().is_none(),
            "SHOWN_AT must not retain a zero-scale transform"
        );
        for shape in &done.out.shapes {
            assert!(
                shape.clip_rect.min.is_finite() && shape.clip_rect.max.is_finite(),
                "clip rect must remain finite: {:?}",
                shape.clip_rect
            );
        }
    }
}
