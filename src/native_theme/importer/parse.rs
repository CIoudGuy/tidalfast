//! Linear pure-Rust CSS parser for the Native Theme Importer (Stages 1 & 2).
//!
//! Strips comments, parses optional manifest headers, evaluates `@media`
//! queries against a desktop `1400x900` reference viewport + `prefers-color-scheme`,
//! captures `@property` initial values and `@keyframes` animated custom-property
//! ranges, and expands CSS nesting in O(n) time without regex backtracking.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::ui::plugin_slots::css;

use super::conditions::{container_holds, media_holds, media_uses_color_scheme, supports_holds};
use super::looks::{Finder, Matched, NO_LAYER, Stray, accepts};
use super::selector;
use super::targets::{ParsedPass, Pseudo, ScrollbarPart, Target, classify_scrollbar};
use super::typeface::FontFace;

/// Reference desktop viewport used for `@media` length & aspect-ratio checks.
pub(super) const REF_VIEWPORT: [f32; 2] = [1400.0, 900.0];
const MAX_NESTING_DEPTH: usize = 8;
const MAX_EXPANDED_SELECTORS: usize = 64;
/// How much selector text nested rules and `:is()` may be spelled out to, for
/// a few bytes of either can stand for gigabytes.
pub(super) const MAX_SPELLED_OUT: usize = 8 << 20;

/// Structural CSS mutation counters collected for honest compatibility badges.
#[derive(Clone, Debug, Default)]
pub(super) struct Telemetry {
    pub non_empty_pseudo_content: u32,
    pub abs_fixed_count: u32,
    pub negative_offset_count: u32,
    pub display_none_count: u32,
    pub keyframes_count: u32,
}

#[derive(Clone, Debug)]
pub(super) struct PropertyDef {
    pub initial_value: String,
    pub inherits: bool,
}

/// One style rule with the conditions it hangs on that need the whole sheet.
#[derive(Clone, Debug)]
struct Rule {
    selector: Rc<str>,
    body: String,
    /// The number of its layer.
    layer: Option<usize>,
    /// The numbers of its `@container` conditions.
    containers: Vec<usize>,
}

/// What a walk through the sheet carries into nested blocks.
#[derive(Clone, Debug, Default)]
struct Scope {
    parent: Option<Rc<str>>,
    /// Whether `parent` is the root of an `@scope`.
    scoped: bool,
    layer: Option<usize>,
    containers: Vec<usize>,
    depth: usize,
}

/// Everything a walk through the sheet gathers.
#[derive(Debug, Default)]
struct Sheet {
    rules: Vec<Rule>,
    font_faces: Vec<FontFace>,
    keyframes: Vec<(HashSet<String>, bool)>,
    layers: Layers,
    containers: Vec<String>,
    /// How much selector text nested rules have been spelled out to.
    spelled_out: usize,
}

impl Sheet {
    /// Whether there is room for `text` more bytes of a nested rule's selector.
    fn afford(&mut self, text: usize) -> bool {
        let sum = self.spelled_out + text;
        let fits = sum <= MAX_SPELLED_OUT;
        if fits {
            self.spelled_out = sum;
        }
        fits
    }
}

/// The `@layer`s in the order the sheet first names them, each with the one it
/// sits in.
#[derive(Debug, Default)]
struct Layers {
    within: Vec<Option<usize>>,
    by_name: HashMap<(Option<usize>, String), usize>,
}

impl Layers {
    /// The number of the layer `name` inside `within`. `a.b` is `b` in `a`, and
    /// one without a name is new each time.
    fn enter(&mut self, within: Option<usize>, name: &str) -> Option<usize> {
        let mut at = within;
        for part in name.split('.').map(str::trim) {
            let new = self.within.len();
            let id = if part.is_empty() {
                new
            } else {
                *self.by_name.entry((at, part.to_string())).or_insert(new)
            };
            if id == new {
                self.within.push(at);
            }
            at = Some(id);
        }
        at
    }

    /// The strength of each layer: later ones win, and the rules of a layer win
    /// over those of the layers inside it.
    fn ranks(&self) -> Vec<i32> {
        // A layer's number is above that of the one it sits in, so what each
        // holds is counted from the back and its place dealt out from the front.
        let mut size = vec![1; self.within.len()];
        for (i, within) in self.within.iter().enumerate().rev() {
            if let Some(w) = within {
                size[*w] += size[i];
            }
        }
        let mut free = vec![0; self.within.len()];
        let mut free_outside = 0;
        let mut ranks = Vec::with_capacity(self.within.len());
        for (i, within) in self.within.iter().enumerate() {
            let next = within.map_or(&mut free_outside, |w| &mut free[w]);
            let from = *next;
            *next += size[i];
            free[i] = from;
            ranks.push(from + size[i] - 1);
        }
        ranks
    }
}

/// Parses `css_text` for one color scheme (`light` = false for Dark, true for Light).
pub(super) fn parse_pass(css_text: &str, light: bool, finder: &mut Finder) -> ParsedPass {
    let stripped = strip_comments(css_text);
    let mut pass = ParsedPass {
        has_light_dark: stripped.to_ascii_lowercase().contains("light-dark("),
        ..ParsedPass::default()
    };
    let mut sheet = Sheet::default();
    walk_rules(&stripped, light, &Scope::default(), &mut pass, &mut sheet);
    pass.styled = !sheet.rules.is_empty();
    let ranks = sheet.layers.ranks();
    let root_vars = if sheet.containers.is_empty() {
        HashMap::new()
    } else {
        root_vars(&sheet.rules)
    };
    let holds: Vec<bool> = sheet
        .containers
        .iter()
        .map(|c| container_holds(c, &|name| root_vars.get(name).cloned()))
        .collect();
    let Sheet {
        rules,
        font_faces,
        keyframes,
        ..
    } = sheet;

    let mut seen_rules: HashSet<(String, String)> = HashSet::with_capacity(rules.len());
    let mut used_fonts: Vec<String> = Vec::new();
    let mut used_vars: HashSet<String> = HashSet::new();
    let mut matched = Matched::default();

    for (order, rule) in rules.iter().enumerate() {
        if !rule.containers.iter().all(|c| holds[*c]) {
            continue;
        }
        let layer = rule.layer.map_or(NO_LAYER, |l| ranks[l]);
        let (selector, body) = (&*rule.selector, &rule.body);
        let parts = selector::split_outside(selector, ',');
        // One selector no browser can read spoils the whole rule.
        if !parts.iter().all(|p| finder.find(p, light).reads()) {
            continue;
        }
        let mut decls = parse_declarations(body);
        decls.retain(|(k, v, _)| accepts(k, v));
        // A rule written twice counts once for the badge, but its second copy
        // still wins over what stands between the two.
        if seen_rules.insert((normalize_ws(selector), normalize_ws(body))) {
            record_telemetry(selector, &decls, &mut pass.telemetry);
        }
        let sel_low = selector.to_ascii_lowercase();
        let is_lyrics_or_license = sel_low.contains("lyrics") || sel_low.contains("_license");
        for (k, v, _) in &decls {
            if !keyframes.is_empty() {
                for rest in v.split("var(").skip(1) {
                    let name = rest.find([')', ',']).map_or("", |end| &rest[..end]);
                    if !used_vars.contains(name) {
                        used_vars.insert(name.to_string());
                    }
                }
            }
            if !is_lyrics_or_license && (k == "font-family" || k.starts_with("--font")) {
                used_fonts.push(v.to_ascii_lowercase());
            }
        }

        let mut target_hits: Vec<(Target, Pseudo)> = Vec::new();
        let mut sb_hits: Vec<ScrollbarPart> = Vec::new();
        let decls = Arc::new(decls);
        for part in parts {
            if let Some(sb) = classify_scrollbar(part) {
                if !sb_hits.contains(&sb) {
                    sb_hits.push(sb);
                }
                continue;
            }
            // What a selector is called decides only when it finds nothing on
            // TIDAL's page: a class of a build the page does not know.
            let found = finder.find(part, light);
            matched.by_mode |= finder.differs(&found, part, light);
            if !found.hits.is_empty() {
                matched.add(&found, layer, order as u32, &decls);
                continue;
            }
            let guesses = finder.guesses(&found, part);
            if guesses.is_empty() {
                continue;
            }
            let strays = [light, !light].map(|l| finder.stray(part, l));
            for &hit in guesses {
                let [fits, in_other_mode] = strays.map(|stray| match stray {
                    Stray::Unknown => true,
                    Stray::Unmet => false,
                    Stray::Elsewhere => matches!(
                        hit.0,
                        Target::Menu | Target::TopbarFallback | Target::NowPlayingBg
                    ),
                });
                matched.by_mode |= fits != in_other_mode;
                if !fits {
                    continue;
                }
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
            for (k, v, important) in decls.iter() {
                slot.add(k, v, *important);
            }
        }

        for (target, pseudo) in target_hits {
            let slot = pass.targets.entry((target, pseudo)).or_default();
            for (k, v, important) in decls.iter() {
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

    pass.matched = Rc::new(matched);
    pass.font_faces = font_faces;
    pass.used_fonts = used_fonts;

    // Count only `@keyframes` that affect real non-decorative chrome or
    // actively referenced animated custom properties (filtering gradient spin
    // / bounce / unused star animations).
    for (anim_vars, has_non_decorative) in keyframes {
        if has_non_decorative || !anim_vars.is_disjoint(&used_vars) {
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
        // The mark some editors put before a file is no part of its text.
        if ch != '\u{feff}' {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out
}

/// Where the block that opens before `from` closes, or the end of the text.
/// Brackets in quotes are text.
pub(super) fn block_end(bytes: &[u8], from: usize, [open, close]: &[u8; 2]) -> usize {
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
                _ if b == *open => depth += 1,
                _ if b == *close => {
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

/// The custom properties the sheet gives the page's root, as written.
fn root_vars(rules: &[Rule]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for r in rules.iter().filter(|r| r.containers.is_empty()) {
        let root = selector::split_outside(&r.selector, ',')
            .iter()
            .any(|s| matches!(*s, ":root" | "html" | "body" | "*" | ":host"));
        if root && r.body.contains("--") {
            for (k, v, _) in parse_declarations(&r.body) {
                if k.starts_with("--") {
                    out.insert(k, v);
                }
            }
        }
    }
    out
}

fn walk_rules(
    css_text: &str,
    light: bool,
    scope: &Scope,
    pass: &mut ParsedPass,
    sheet: &mut Sheet,
) {
    if scope.depth > MAX_NESTING_DEPTH {
        return;
    }
    let inner = Scope {
        depth: scope.depth + 1,
        ..scope.clone()
    };
    let bytes = css_text.as_bytes();
    let (mut i, mut from) = (0usize, 0usize);
    while let Some(open) = find_next_delim(css_text, from) {
        if i == from {
            i = open - css_text[i..open].trim_start().len();
        }
        let prelude = css_text[i..open].trim_end();
        if bytes[open] != b'{' {
            from = open + 1;
            // Only a statement ends here. A stray `}` or `;` is read as part
            // of the next rule's selector, which spoils that rule.
            if bytes[open] == b';' && prelude.starts_with('@') {
                i = from;
                // `@layer base, theme;` only sets the order.
                if let Some(rest) = css::strip_prefix_ignore_ascii_case(prelude, "@layer")
                    && rest.starts_with(char::is_whitespace)
                {
                    for name in rest.split(',') {
                        sheet.layers.enter(scope.layer, name);
                    }
                }
            }
            continue;
        }
        let end = block_end(bytes, open + 1, b"{}");
        let body = &css_text[open + 1..end.min(css_text.len())];
        i = (end + 1).min(css_text.len());
        from = i;

        if let Some(at) = prelude.strip_prefix('@') {
            let split = at
                .find(|c: char| c.is_whitespace() || c == '(')
                .unwrap_or(at.len());
            let (name, cond) = (&at[..split], at[split..].trim());
            // Conditions may sit inside a rule and hold bare declarations.
            let walk = |scope: &Scope, pass: &mut ParsedPass, sheet: &mut Sheet| match &scope.parent
            {
                Some(parent) if sheet.afford(parent.len()) => {
                    walk_body(body, light, scope, parent, pass, sheet);
                }
                Some(_) => {}
                None => walk_rules(body, light, scope, pass, sheet),
            };
            match name.to_ascii_lowercase().as_str() {
                "media" => {
                    if media_uses_color_scheme(cond) {
                        pass.has_color_scheme_media = true;
                    }
                    if media_holds(cond, light) {
                        walk(&inner, pass, sheet);
                    }
                }
                "supports" => {
                    if supports_holds(cond) {
                        walk(&inner, pass, sheet);
                    }
                }
                "container" => {
                    let mut inner = inner.clone();
                    inner.containers.push(sheet.containers.len());
                    sheet.containers.push(cond.to_string());
                    walk(&inner, pass, sheet);
                }
                "layer" => {
                    let inner = Scope {
                        layer: sheet.layers.enter(scope.layer, cond),
                        ..inner.clone()
                    };
                    walk(&inner, pass, sheet);
                }
                "document" | "-moz-document" => walk(&inner, pass, sheet),
                "scope" => {
                    let root = cond.strip_prefix('(').and_then(|_| {
                        let end = css::matching_paren(cond, 0)?;
                        Some(Rc::from(format!(":where({})", &cond[1..end])))
                    });
                    match root {
                        Some(root) => {
                            let inner = Scope {
                                parent: Some(Rc::clone(&root)),
                                scoped: true,
                                ..inner.clone()
                            };
                            walk_body(body, light, &inner, &root, pass, sheet);
                        }
                        None => walk(&inner, pass, sheet),
                    }
                }
                "property" => parse_property_rule(cond, body, &mut pass.properties),
                "keyframes" | "-webkit-keyframes" => {
                    let info = scan_keyframe_vars(body, &mut pass.animated_vars);
                    sheet.keyframes.push(info);
                }
                "font-face" => {
                    sheet.font_faces.extend(FontFace::parse(body));
                }
                _ => {}
            }
            continue;
        }
        if prelude.is_empty() {
            continue;
        }
        // The parser takes `:scope` for any element and gives it its weight.
        let root = if scope.scoped { "&:scope" } else { ":root" };
        let prelude = prelude.replace(":scope", root);
        let selector: Rc<str> = combine_selector(scope.parent.as_deref(), &prelude, sheet).into();
        if selector.is_empty() {
            continue;
        }
        let inner = Scope {
            parent: Some(Rc::clone(&selector)),
            scoped: false,
            ..inner.clone()
        };
        walk_body(body, light, &inner, &selector, pass, sheet);
    }
}

/// The inside of a style rule: its own declarations and the rules nested in
/// it.
fn walk_body(
    body: &str,
    light: bool,
    scope: &Scope,
    selector: &Rc<str>,
    pass: &mut ParsedPass,
    sheet: &mut Sheet,
) {
    let mut own_decls = String::new();
    let mut nested = Vec::new();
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
                let e = block_end(bb, k + 1, b"{}");
                nested.push(&body[pre_start..(e + 1).min(body.len())]);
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
        sheet.rules.push(Rule {
            selector: Rc::clone(selector),
            body: own_decls,
            layer: scope.layer,
            containers: scope.containers.clone(),
        });
    }
    // Nested rules come after the declarations they are written among.
    for rule in nested {
        walk_rules(rule, light, scope, pass, sheet);
    }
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

fn combine_selector(parent: Option<&str>, prelude: &str, sheet: &mut Sheet) -> String {
    let Some(parent) = parent else {
        return prelude.to_string();
    };
    let mut out = Vec::new();
    // Splitting the parent for each rule in it counts too.
    if !sheet.afford(parent.len()) {
        return String::new();
    }
    for child in selector::split_outside(prelude, ',') {
        if child.is_empty() {
            // Kept, for it spoils the rule.
            out.push(String::new());
            continue;
        }
        for p in selector::split_outside(parent, ',') {
            if p.is_empty() {
                out.push(String::new());
                continue;
            }
            let copies = child.matches('&').count().max(1);
            if !sheet.afford(child.len() + copies * p.len()) {
                return out.join(", ");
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
    let decls = parse_declarations(body);
    let get = |name: &str| {
        let (_, v, _) = decls.iter().rfind(|(k, ..)| k == name)?;
        Some(v.trim())
    };
    if let Some(initial) = get("initial-value") {
        props.insert(
            name.to_string(),
            PropertyDef {
                initial_value: initial.to_string(),
                inherits: get("inherits") != Some("false"),
            },
        );
    }
}

fn scan_keyframe_vars(
    body: &str,
    animated: &mut BTreeMap<String, (f32, f32, bool)>,
) -> (HashSet<String>, bool) {
    let mut anim_vars: HashSet<String> = HashSet::new();
    let mut has_non_decorative = false;
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(open) = body[i..].find('{').map(|p| p + i) else {
            break;
        };
        let end = block_end(bytes, open + 1, b"{}");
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
            if !is_angle_var {
                anim_vars.insert(k.clone());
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
    let mut out = Vec::new();
    for decl in selector::split_outside(body, ';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() || k.contains(['{', '}', ' ', '\n', '\r', '\t']) {
            continue;
        }
        let (val, important) = split_important(v.trim());
        if k.starts_with("--") {
            out.push((k.to_string(), val.to_string(), important));
        } else if !val.is_empty() {
            let key = k.to_ascii_lowercase();
            match physical(&key, val) {
                Some(sides) => out.extend(sides.into_iter().map(|(k, v)| (k, v, important))),
                None => out.push((key, val.to_string(), important)),
            }
        }
    }
    out
}

/// What a logical property (`margin-inline`, `border-block-start`) is on a
/// page written from left to right.
fn physical(key: &str, val: &str) -> Option<Vec<(String, String)>> {
    const EDGES: [(&str, &str); 4] = [
        ("block-start", "top"),
        ("block-end", "bottom"),
        ("inline-start", "left"),
        ("inline-end", "right"),
    ];
    const CORNERS: [(&str, &str); 4] = [
        ("start-start", "top-left"),
        ("start-end", "top-right"),
        ("end-start", "bottom-left"),
        ("end-end", "bottom-right"),
    ];
    let one = |k: String| Some(vec![(k, val.to_string())]);
    match key {
        "inline-size" => return one("width".into()),
        "block-size" => return one("height".into()),
        _ => {}
    }
    let head = ["margin-", "padding-", "inset-", "border-"]
        .into_iter()
        .find(|h| key.starts_with(h))?;
    let rest = &key[head.len()..];
    // `inset-block-start` is `top`.
    let head = head.trim_start_matches("inset-");
    for (logical, side) in EDGES.into_iter().chain(CORNERS) {
        if let Some(tail) = rest.strip_prefix(logical) {
            return one(format!("{head}{side}{tail}"));
        }
    }
    let (tail, sides) = match (rest.strip_prefix("inline"), rest.strip_prefix("block")) {
        (Some(tail), _) => (tail, ["left", "right"]),
        (_, Some(tail)) => (tail, ["top", "bottom"]),
        _ => return None,
    };
    // Two values are the two sides'; a whole border is one.
    let whole = head == "border-" && tail.is_empty();
    let words: Vec<&str> = css::words_iter(val).collect();
    let of = |i: usize| match words.as_slice() {
        [a, b] if !whole => [a, b][i].to_string(),
        _ => val.to_string(),
    };
    Some(
        (0..2)
            .map(|i| (format!("{head}{}{tail}", sides[i]), of(i)))
            .collect(),
    )
}

/// The words of a value, as many as any property takes.
pub(super) fn words(value: &str) -> impl Iterator<Item = &str> {
    css::words_iter(value).take(32)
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
