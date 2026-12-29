//! Linear pure-Rust CSS parser for the Native Theme Importer (Stages 1 & 2).
//!
//! Strips comments, parses optional manifest headers, evaluates `@media`
//! queries against a desktop `1400x900` reference viewport + `prefers-color-scheme`,
//! captures `@property` initial values and `@keyframes` animated custom-property
//! ranges, and expands CSS nesting in O(n) time without regex backtracking.

use std::collections::{BTreeMap, HashSet};

use crate::ui::plugin_slots::css;

use super::targets::{
    ParsedPass, Pseudo, ScrollbarPart, Target, classify_scrollbar, classify_targets, media_holds,
    media_uses_color_scheme,
};

/// Reference desktop viewport used for `@media` length & aspect-ratio checks.
pub(super) const REF_VIEWPORT: [f32; 2] = [1400.0, 900.0];
const MAX_NESTING_DEPTH: usize = 8;
const MAX_EXPANDED_SELECTORS: usize = 64;

/// Structural CSS mutation counters collected for honest compatibility badges.
#[derive(Clone, Debug, Default)]
pub(super) struct Telemetry {
    pub non_empty_pseudo_content: u32,
    pub abs_fixed_count: u32,
    pub negative_offset_count: u32,
    pub display_none_count: u32,
    pub keyframes_count: u32,
    pub font_face_count: u32,
}

#[derive(Clone, Debug)]
pub(super) struct PropertyDef {
    pub initial_value: String,
}

/// Parses `css_text` for one color scheme (`light` = false for Dark, true for Light).
pub(super) fn parse_pass(css_text: &str, light: bool) -> ParsedPass {
    let stripped = strip_comments(css_text);
    let mut pass = ParsedPass {
        has_light_dark: stripped.to_ascii_lowercase().contains("light-dark("),
        ..ParsedPass::default()
    };
    let mut rules = Vec::new();
    let mut font_faces: Vec<String> = Vec::new();
    let mut keyframes: Vec<(Vec<String>, bool)> = Vec::new();
    walk_rules(
        &stripped,
        light,
        None,
        0,
        &mut pass,
        &mut rules,
        &mut font_faces,
        &mut keyframes,
    );
    pass.styled = !rules.is_empty();

    let mut seen_rules: HashSet<(String, String)> = HashSet::with_capacity(rules.len());
    let mut used_fonts: Vec<String> = Vec::new();
    let mut used_var_refs = String::new();

    for (selector, body) in &rules {
        let norm_key = (normalize_ws(selector), normalize_ws(body));
        if !seen_rules.insert(norm_key) {
            continue;
        }
        let decls = parse_declarations(body);
        record_telemetry(selector, &decls, &mut pass.telemetry);
        let sel_low = selector.to_ascii_lowercase();
        let is_lyrics_or_license = sel_low.contains("lyrics") || sel_low.contains("_license");
        for (k, v, _) in &decls {
            if v.contains("var(--") {
                used_var_refs.push_str(v);
                used_var_refs.push(' ');
            }
            if !is_lyrics_or_license && (k == "font-family" || k.starts_with("--font")) {
                used_fonts.push(v.to_ascii_lowercase());
            }
        }

        let mut target_hits: Vec<(Target, Pseudo)> = Vec::new();
        let mut sb_hits: Vec<ScrollbarPart> = Vec::new();
        for part in css::split_top_iter(selector, ',') {
            if let Some(sb) = classify_scrollbar(part) {
                if !sb_hits.contains(&sb) {
                    sb_hits.push(sb);
                }
                continue;
            }
            for hit in classify_targets(part) {
                if !target_hits.contains(&hit) {
                    target_hits.push(hit);
                }
            }
        }

        for sb in sb_hits {
            let slot = match sb {
                ScrollbarPart::Bar => &mut pass.scrollbar_bar,
                ScrollbarPart::Track => &mut pass.scrollbar_track,
                ScrollbarPart::Thumb => &mut pass.scrollbar_thumb,
                ScrollbarPart::ThumbHover => &mut pass.scrollbar_thumb_hover,
            };
            for (k, v, important) in &decls {
                slot.add(k, v, *important);
            }
        }

        for (target, pseudo) in target_hits {
            let slot = pass.targets.entry((target, pseudo)).or_default();
            for (k, v, important) in &decls {
                if pseudo == Pseudo::Base {
                    if target == Target::Main {
                        if k == "scrollbar-width" {
                            pass.main_scrollbar_width = Some(v.clone());
                        } else if k == "scrollbar-color" {
                            pass.main_scrollbar_color = Some(v.clone());
                        }
                    } else if target == Target::Root {
                        if k == "scrollbar-width" {
                            pass.scrollbar_width = Some(v.clone());
                        } else if k == "scrollbar-color" {
                            pass.scrollbar_color = Some(v.clone());
                        }
                    }
                }
                slot.add(k, v, *important);
            }
        }
    }

    // Count only `@font-face` families actually referenced by chrome rules.
    let mut counted_fonts: HashSet<String> = HashSet::new();
    for fam in font_faces {
        if !fam.is_empty()
            && counted_fonts.insert(fam.clone())
            && used_fonts.iter().any(|u| u.contains(&fam))
        {
            pass.telemetry.font_face_count += 1;
        }
    }

    // Count only `@keyframes` that affect real non-decorative chrome or
    // actively referenced animated custom properties (filtering gradient spin
    // / bounce / unused star animations).
    for (anim_vars, has_non_decorative) in keyframes {
        let anim_var_referenced = anim_vars.iter().any(|v| {
            used_var_refs.contains(&format!("var({v})"))
                || used_var_refs.contains(&format!("var({v},"))
        });
        if has_non_decorative || anim_var_referenced {
            pass.telemetry.keyframes_count += 1;
        }
    }
    pass
}

fn normalize_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Strips `/* ... */` comments while preserving string literals (`"..."`, `'...'`).
pub(super) fn strip_comments(css_text: &str) -> String {
    let bytes = css_text.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;
    let mut quote: u8 = 0;
    while i < len {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && i + 1 < len {
                out.push('\\');
                i += 1;
                let ch = css_text[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
            if b == quote {
                quote = 0;
            }
            let ch = css_text[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        let ch = css_text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn block_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 1usize;
    let mut i = from;
    let mut quote = 0u8;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    bytes.len()
}

#[allow(clippy::too_many_arguments)]
fn walk_rules(
    css_text: &str,
    light: bool,
    parent: Option<&str>,
    depth: usize,
    pass: &mut ParsedPass,
    out: &mut Vec<(String, String)>,
    font_faces: &mut Vec<String>,
    keyframes: &mut Vec<(Vec<String>, bool)>,
) {
    if depth > MAX_NESTING_DEPTH {
        return;
    }
    let bytes = css_text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(open) = find_next_delim(css_text, i) else {
            break;
        };
        if bytes[open] != b'{' {
            i = open + 1;
            continue;
        }
        let prelude = css_text[i..open].trim();
        let end = block_end(bytes, open + 1);
        let body = &css_text[open + 1..end.min(css_text.len())];
        i = (end + 1).min(css_text.len());

        if let Some(at) = prelude.strip_prefix('@') {
            let (name, cond) = at
                .split_once(|c: char| c.is_whitespace())
                .unwrap_or((at, ""));
            match name.to_ascii_lowercase().as_str() {
                "media" => {
                    if media_uses_color_scheme(cond) {
                        pass.has_color_scheme_media = true;
                    }
                    if media_holds(cond, light) {
                        walk_rules(
                            body,
                            light,
                            parent,
                            depth + 1,
                            pass,
                            out,
                            font_faces,
                            keyframes,
                        );
                    }
                }
                "supports" if !cond.trim_start().to_ascii_lowercase().starts_with("not") => {
                    walk_rules(
                        body,
                        light,
                        parent,
                        depth + 1,
                        pass,
                        out,
                        font_faces,
                        keyframes,
                    );
                }
                "layer" | "scope" | "document" | "-moz-document" | "container" => {
                    walk_rules(
                        body,
                        light,
                        parent,
                        depth + 1,
                        pass,
                        out,
                        font_faces,
                        keyframes,
                    );
                }
                "property" => parse_property_rule(cond.trim(), body, &mut pass.properties),
                "keyframes" | "-webkit-keyframes" => {
                    let info = scan_keyframe_vars(body, &mut pass.animated_vars);
                    keyframes.push(info);
                }
                "font-face" => {
                    if let Some(fam) = parse_font_face_family(body) {
                        font_faces.push(fam);
                    }
                }
                _ => {}
            }
            continue;
        }
        if prelude.is_empty() {
            continue;
        }
        let selector = combine_selector(parent, prelude);
        let mut own_decls = String::new();
        let bb = body.as_bytes();
        let (mut k, mut start, mut quote) = (0usize, 0usize, 0u8);
        while k < bb.len() {
            let b = bb[k];
            if quote != 0 {
                if b == b'\\' && k + 1 < bb.len() {
                    k += 2;
                    continue;
                }
                if b == quote {
                    quote = 0;
                }
                k += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => quote = b,
                b'{' => {
                    let pre_start = body[..k]
                        .rfind([';', '}'])
                        .map_or(start, |p| p + 1)
                        .max(start);
                    own_decls.push_str(&body[start..pre_start]);
                    let e = block_end(bb, k + 1);
                    let nested = &body[pre_start..(e + 1).min(body.len())];
                    walk_rules(
                        nested,
                        light,
                        Some(&selector),
                        depth + 1,
                        pass,
                        out,
                        font_faces,
                        keyframes,
                    );
                    k = (e + 1).min(body.len());
                    start = k;
                    continue;
                }
                _ => {}
            }
            k += 1;
        }
        own_decls.push_str(&body[start.min(body.len())..]);
        if !own_decls.trim().is_empty() {
            out.push((selector, own_decls));
        }
    }
}

fn parse_font_face_family(body: &str) -> Option<String> {
    for (k, v, _) in parse_declarations(body) {
        if k == "font-family" {
            let fam = v
                .trim()
                .trim_matches(|c| matches!(c, '"' | '\''))
                .trim()
                .to_ascii_lowercase();
            if !fam.is_empty() {
                return Some(fam);
            }
        }
    }
    None
}

fn find_next_delim(s: &str, from: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let (mut i, mut quote) = (from, 0u8);
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'{' | b';' | b'}' => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn combine_selector(parent: Option<&str>, prelude: &str) -> String {
    let Some(parent) = parent else {
        return prelude.to_string();
    };
    let mut out = Vec::new();
    for child in css::split_top_iter(prelude, ',') {
        let child = child.trim();
        if child.is_empty() {
            continue;
        }
        for p in css::split_top_iter(parent, ',') {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            if child.contains('&') {
                out.push(child.replace('&', p));
            } else {
                out.push(format!("{p} {child}"));
            }
            if out.len() >= MAX_EXPANDED_SELECTORS {
                return out.join(", ");
            }
        }
    }
    out.join(", ")
}

fn parse_property_rule(name: &str, body: &str, props: &mut BTreeMap<String, PropertyDef>) {
    if !name.starts_with("--") || name.contains(char::is_whitespace) {
        return;
    }
    for (k, v, _) in parse_declarations(body) {
        if k == "initial-value" && !v.trim().is_empty() {
            props.insert(
                name.to_string(),
                PropertyDef {
                    initial_value: v.trim().to_string(),
                },
            );
            break;
        }
    }
}

fn scan_keyframe_vars(
    body: &str,
    animated: &mut BTreeMap<String, (f32, f32, bool)>,
) -> (Vec<String>, bool) {
    let mut anim_vars: Vec<String> = Vec::new();
    let mut has_non_decorative = false;
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(open) = body[i..].find('{').map(|p| p + i) else {
            break;
        };
        let end = block_end(bytes, open + 1);
        let stop_body = &body[open + 1..end.min(body.len())];
        i = (end + 1).min(body.len());
        for (k, v, _) in parse_declarations(stop_body) {
            if !k.starts_with("--") {
                if !matches!(
                    k.as_str(),
                    "background-position"
                        | "background-position-x"
                        | "background-position-y"
                        | "background-size"
                        | "scale"
                        | "transform"
                        | "rotate"
                        | "filter"
                        | "backdrop-filter"
                        | "box-shadow"
                        | "text-shadow"
                        | "opacity"
                ) {
                    has_non_decorative = true;
                }
                continue;
            }
            let kl = k.to_ascii_lowercase();
            let is_angle_var = kl.contains("rotate")
                || kl.contains("angle")
                || kl.contains("deg")
                || kl.contains("spin")
                || v.trim().to_ascii_lowercase().ends_with("deg");
            if !is_angle_var && !anim_vars.contains(&k) {
                anim_vars.push(k.clone());
            }
            let vt = v.trim();
            let (num_str, is_pct) = match vt.strip_suffix('%') {
                Some(n) => (n.trim(), true),
                None => (vt, false),
            };
            if let Ok(n) = num_str.parse::<f32>()
                && n.is_finite()
            {
                animated
                    .entry(k)
                    .and_modify(|(lo, hi, pct)| {
                        *lo = lo.min(n);
                        *hi = hi.max(n);
                        *pct |= is_pct;
                    })
                    .or_insert((n, n, is_pct));
            }
        }
    }
    (anim_vars, has_non_decorative)
}

pub(super) fn parse_declarations(body: &str) -> Vec<(String, String, bool)> {
    css::split_top_iter(body, ';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let k = k.trim();
            if k.is_empty() || k.contains(['{', '}', ' ', '\n', '\r', '\t']) {
                return None;
            }
            let (val, important) = split_important(v.trim());
            if val.is_empty() {
                return None;
            }
            let key = if k.starts_with("--") {
                k.to_string()
            } else {
                k.to_ascii_lowercase()
            };
            Some((key, val.to_string(), important))
        })
        .collect()
}

pub(super) fn split_important(v: &str) -> (&str, bool) {
    let trimmed = v.trim();
    if let Some(bang) = trimmed.rfind('!')
        && trimmed[bang + 1..].trim().eq_ignore_ascii_case("important")
    {
        return (trimmed[..bang].trim(), true);
    }
    (trimmed, false)
}

fn is_web_clutter_selector(sel_lower: &str) -> bool {
    const CLUTTER: &[&str] = &[
        "scrollbar",
        "_divider_",
        "_bottomgradient_",
        "_imageborder",
        "_license",
        "_gloweffect_",
        "_backgroundblur_",
        "_veil_",
        "_smallheader_",
    ];
    CLUTTER.iter().any(|c| sel_lower.contains(c))
        || sel_lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .any(|tok| tok == "video")
}

fn is_pseudo_selector(sel_lower: &str) -> bool {
    sel_lower.contains("::before")
        || sel_lower.contains(":before")
        || sel_lower.contains("::after")
        || sel_lower.contains(":after")
}

fn is_meaningful_pseudo_content(val_trimmed: &str, sel_lower: &str) -> bool {
    if sel_lower.contains("_license") {
        return false;
    }
    let vl = val_trimmed.to_ascii_lowercase();
    if matches!(vl.as_str(), "" | "\"\"" | "''" | "none" | "normal") {
        return false;
    }
    let unquoted = val_trimmed.trim_matches(|c| matches!(c, '"' | '\'')).trim();
    // Ignore 1-2 char badge/icon glyphs (e.g. `content: "E"` explicit badge).
    unquoted.chars().count() > 2
}

fn record_telemetry(selector: &str, decls: &[(String, String, bool)], tel: &mut Telemetry) {
    let sel_lower = selector.to_ascii_lowercase();
    let web_clutter = is_web_clutter_selector(&sel_lower);
    let is_pseudo = is_pseudo_selector(&sel_lower);
    for (k, v, _) in decls {
        let vt = v.trim();
        let vl = vt.to_ascii_lowercase();
        match k.as_str() {
            "display" if vl == "none" && !web_clutter && !is_pseudo => {
                tel.display_none_count += 1;
            }
            "position" if matches!(vl.as_str(), "absolute" | "fixed") && !web_clutter => {
                tel.abs_fixed_count += 1;
            }
            "margin" | "margin-top" | "margin-bottom" | "margin-left" | "margin-right" | "top"
            | "left" | "right" | "bottom"
                if !web_clutter && has_negative_offset(&vl) =>
            {
                tel.negative_offset_count += 1;
            }
            "content" if is_meaningful_pseudo_content(vt, &sel_lower) => {
                tel.non_empty_pseudo_content += 1;
            }
            _ => {}
        }
    }
}

fn has_negative_offset(val: &str) -> bool {
    if val.contains("* -") || val.contains("*-") {
        return true;
    }
    css::words_iter(val).any(|tok| {
        let Some(rest) = tok.strip_prefix('-') else {
            return false;
        };
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        if end == 0 {
            return false;
        }
        let Ok(mag) = rest[..end].parse::<f32>() else {
            return false;
        };
        if !mag.is_finite() {
            return false;
        }
        let unit = rest[end..].trim();
        match unit {
            "" | "px" => mag > 12.0,
            "em" | "rem" => mag > 0.85,
            "%" | "vw" | "vh" => mag > 2.0,
            _ => mag > 12.0,
        }
    })
}

/// Expands CSS Color 5 `light-dark(<light>, <dark>)` expressions for `light`.
pub(super) fn expand_light_dark(value: &str, light: bool) -> String {
    if find_icase(value, "light-dark(").is_none() {
        return value.to_string();
    }
    let mut out = value.to_string();
    for _ in 0..8 {
        let Some(pos) = find_icase(&out, "light-dark(") else {
            break;
        };
        let open = pos + "light-dark".len();
        let Some(close) = css::matching_paren(&out, open) else {
            break;
        };
        let inner = &out[open + 1..close];
        let mut parts = css::split_top_iter(inner, ',');
        let (Some(l_branch), Some(d_branch)) = (parts.next(), parts.next()) else {
            break;
        };
        let chosen = if light { l_branch } else { d_branch }.trim().to_string();
        out.replace_range(pos..=close, &chosen);
    }
    out
}

fn find_icase(haystack: &str, needle: &str) -> Option<usize> {
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return Some(0);
    }
    haystack
        .as_bytes()
        .windows(nb.len())
        .position(|w| w.eq_ignore_ascii_case(nb))
}
