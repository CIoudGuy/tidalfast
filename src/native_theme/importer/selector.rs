//! Selector parsing and matching over the mirrored page, with the weight a
//! browser gives each selector.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::ui::plugin_slots::css;

/// One element of the reference page.
#[derive(Clone, Debug, Default)]
pub(super) struct Element {
    pub key: String,
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
    pub attrs: Vec<(String, String)>,
    pub parent: Option<usize>,
    /// All children of the parent in order, this element among them.
    pub siblings: Vec<usize>,
    pub children: Vec<usize>,
}

/// Which element, if any, the pointer is on while a selector is matched.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum State {
    Rest,
    Hover,
    Active,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum Part {
    Own,
    Before,
    After,
    /// Any other pseudo-element (`::placeholder`, `::-webkit-scrollbar`).
    Other,
}

/// Ids, then classes with attributes and pseudo-classes, then tags.
pub(super) type Specificity = [u16; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Comb {
    Descendant,
    Child,
    Next,
    Later,
}

#[derive(Clone, Debug)]
enum Simple {
    Tag(String),
    Id(String),
    Class(ClassTest),
    Attr {
        name: String,
        op: u8,
        value: String,
        fold: bool,
        /// The module name of a hashed class of an unknown TIDAL build.
        module: Option<String>,
    },
    Is(Vec<Complex>),
    Not(Vec<Complex>),
    Has(Vec<(Comb, Complex)>),
    Nth {
        a: i32,
        b: i32,
        last: bool,
        same_tag: bool,
    },
    Only,
    Empty,
    Root,
    Hover,
    Active,
    Never,
    Always,
}

#[derive(Clone, Debug)]
struct ClassTest {
    name: String,
    /// `_name_`: any build's class of the module will do.
    module: Option<String>,
    /// A class of TIDAL's own build also fits a stand-in of its module.
    stand_in: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Compound {
    simples: Vec<Simple>,
}

/// A selector without commas: the compounds from left to right, each with
/// how it hangs on the one before it.
#[derive(Clone, Debug)]
pub(super) struct Complex {
    parts: Vec<(Comb, Compound)>,
    pub part: Part,
    pub specificity: Specificity,
}

impl Complex {
    /// Whether this selector tests `:hover` or `:active` anywhere (including
    /// inside `:not()`, `:is()`, `:where()`, or `:has()`), regardless of case
    /// or CSS escapes.
    pub(super) fn uses_pointer_state(&self) -> bool {
        self.parts
            .iter()
            .any(|(_, c)| c.simples.iter().any(Simple::uses_pointer_state))
    }
}

impl Simple {
    fn uses_pointer_state(&self) -> bool {
        match self {
            Self::Hover | Self::Active => true,
            Self::Is(list) | Self::Not(list) => list.iter().any(Complex::uses_pointer_state),
            Self::Has(list) => list.iter().any(|(_, c)| c.uses_pointer_state()),
            _ => false,
        }
    }
}

/// TIDAL's hashed module classes of this build and of older ones.
struct Builds {
    now: HashSet<&'static str>,
    old: HashSet<&'static str>,
}

fn builds() -> &'static Builds {
    static BUILDS: OnceLock<Builds> = OnceLock::new();
    BUILDS.get_or_init(|| {
        let src = include_str!("../../luna/js/tidal_cascade.js");
        let table = src.find("tidalClasses = {").map_or("", |at| &src[at..]);
        let list = |name: &str| -> HashSet<&'static str> {
            let Some(at) = table.find(name) else {
                return HashSet::new();
            };
            let body = &table[at..];
            let end = body.find(']').unwrap_or(body.len());
            let mut out = HashSet::new();
            for item in body[..end].split('"').skip(1).step_by(2) {
                for module in item.split(';') {
                    let Some((_, hashes)) = module.split_once(':') else {
                        continue;
                    };
                    out.extend(hashes.split(','));
                }
            }
            out
        };
        Builds {
            now: list("now: ["),
            old: list("old: ["),
        }
    })
}

/// Module names too common to say which element a class of another TIDAL
/// build meant: they match by the exact class only.
const COMMON_MODULES: &[&str] = &[
    "card",
    "container",
    "wrapper",
    "header",
    "title",
    "button",
    "icon",
    "link",
    "item",
    "items",
    "text",
    "content",
    "inner",
    "root",
    "list",
    "row",
    "image",
    "label",
    "cell",
    "column",
    "section",
    "body",
    "footer",
    "grid",
    "info",
    "name",
    "subtitle",
    "description",
    "actions",
    "active",
    "selected",
    "visible",
    "hidden",
    "small",
    "large",
    "primary",
    "secondary",
    "default",
    "base",
    "outer",
    "main",
    "img",
    "overlay",
    "background",
    "gradient",
];

/// `(name, hash)` of a CSS-module class `_name_1a2b3c4`.
fn module_of(class: &str) -> Option<(&str, &str)> {
    let (name, hash) = class.strip_prefix('_')?.rsplit_once('_')?;
    (hash.len() == 7
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some((name, hash))
}

fn loose_module(class: &str) -> Option<String> {
    let (name, hash) = module_of(class)?;
    let b = builds();
    (!COMMON_MODULES.contains(&name) && !b.now.contains(hash) && !b.old.contains(hash))
        .then(|| format!("_{name}_"))
}

impl ClassTest {
    fn new(name: String) -> Self {
        let stand_in = module_of(&name)
            .filter(|(m, h)| !COMMON_MODULES.contains(m) && builds().now.contains(h))
            .map(|(m, _)| format!("_{m}_"));
        Self {
            module: loose_module(&name),
            stand_in,
            name,
        }
    }

    fn matches(&self, el: &Element) -> bool {
        el.classes.iter().any(|c| {
            *c == self.name
                || self.module.as_deref().is_some_and(|m| c.starts_with(m))
                || self.stand_in.as_deref().is_some_and(|m| {
                    c.starts_with(m) && module_of(c).is_some_and(|(_, h)| !builds().now.contains(h))
                })
        })
    }
}

struct Reader<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.i).copied()
    }

    fn ws(&mut self) -> bool {
        let from = self.i;
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.i > from
    }

    fn ident(&mut self) -> Option<String> {
        let mut out = String::new();
        while let Some(c) = self.s[self.i..].chars().next() {
            if c == '\\' {
                self.i += 1;
                let rest = &self.s[self.i..];
                let hex = rest
                    .bytes()
                    .take(6)
                    .take_while(u8::is_ascii_hexdigit)
                    .count();
                if hex > 0 {
                    let code = u32::from_str_radix(&rest[..hex], 16).ok()?;
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    self.i += hex;
                    if self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
                        self.i += 1;
                    }
                } else {
                    let c = rest.chars().next()?;
                    out.push(c);
                    self.i += c.len_utf8();
                }
            } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
                out.push(c);
                self.i += c.len_utf8();
            } else {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// The text inside the parentheses that open here.
    fn args(&mut self) -> Option<&'a str> {
        if self.peek() != Some(b'(') {
            return None;
        }
        let rest = &self.s[self.i..];
        let mut depth = 0;
        let (end, _) = bare_chars(rest).find(|(_, c)| {
            depth += i32::from(*c == '(') - i32::from(*c == ')');
            depth == 0
        })?;
        self.i += end + 1;
        Some(&rest[1..end])
    }
}

/// Maximum nesting depth of functional pseudo-classes (`:is()`, `:where()`,
/// `:not()`, `:has()`). Enforced explicitly alongside `css::too_deep` so
/// quoted strings and CSS escapes cannot bypass the stack limit.
const MAX_DEPTH: usize = 32;

/// Parses the list in `:is()` or `:where()`, which forgives: it leaves out
/// what no browser would accept.
fn parse_list(list: &str, depth: usize, in_has: bool) -> Vec<Complex> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    split_outside(list, ',')
        .into_iter()
        .filter_map(|s| parse_inner(s, depth, in_has))
        .collect()
}

/// The characters of `text` in no string, without the escaped ones.
fn bare_chars(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut chars = text.char_indices();
    let mut quote = None;
    std::iter::from_fn(move || {
        loop {
            let (i, c) = chars.next()?;
            match quote {
                _ if c == '\\' => {
                    chars.next();
                }
                // A string ends with its line at the latest.
                Some(q) if c == q || c == '\n' => quote = None,
                Some(_) => {}
                None if matches!(c, '"' | '\'') => quote = Some(c),
                None => return Some((i, c)),
            }
        }
    })
}

/// Splits `text` at `sep` outside brackets and strings.
pub(super) fn split_outside(text: &str, sep: char) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), 0, 0usize);
    for (i, c) in bare_chars(text) {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if c == sep && depth == 0 => {
                out.push(text[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(text[start..].trim());
    out
}

pub(super) fn parse(selector: &str) -> Option<Complex> {
    parse_inner(selector, 0, false)
}

fn parse_inner(selector: &str, depth: usize, in_has: bool) -> Option<Complex> {
    if depth > MAX_DEPTH || css::too_deep(selector) {
        return None;
    }
    let mut r = Reader {
        s: selector.trim(),
        i: 0,
    };
    let mut parts = Vec::new();
    let mut comb = Comb::Descendant;
    let mut part = Part::Own;
    let mut spec: Specificity = [0; 3];
    let count = |n: &mut u16| *n = n.saturating_add(1);
    loop {
        r.ws();
        let mut compound = Compound::default();
        let from = r.i;
        while let Some(b) = r.peek() {
            if part != Part::Own && b != b':' {
                break;
            }
            match b {
                b'*' => {
                    r.i += 1;
                    compound.simples.push(Simple::Always);
                }
                b'#' => {
                    r.i += 1;
                    compound.simples.push(Simple::Id(r.ident()?));
                    count(&mut spec[0]);
                }
                b'.' => {
                    r.i += 1;
                    let test = ClassTest::new(r.ident()?);
                    compound.simples.push(Simple::Class(test));
                    count(&mut spec[1]);
                }
                b'[' => {
                    compound.simples.push(attribute(&mut r)?);
                    count(&mut spec[1]);
                }
                b':' => {
                    r.i += 1;
                    let double = r.peek() == Some(b':');
                    if double {
                        r.i += 1;
                    }
                    let name = r.ident()?.to_ascii_lowercase();
                    match name.as_str() {
                        "before" => part = Part::Before,
                        "after" => part = Part::After,
                        _ if double || matches!(name.as_str(), "first-line" | "first-letter") => {
                            if !is_pseudo_element(&name) {
                                return None;
                            }
                            r.args();
                            part = Part::Other;
                        }
                        _ => {
                            let simple = pseudo_class(&name, r.args(), &mut spec, depth, in_has)?;
                            compound.simples.push(simple);
                            continue;
                        }
                    }
                    count(&mut spec[2]);
                }
                _ if b.is_ascii_alphabetic() || b == b'\\' || b == b'_' || b >= 0x80 => {
                    let tag = r.ident()?.to_ascii_lowercase();
                    compound.simples.push(Simple::Tag(tag));
                    count(&mut spec[2]);
                }
                _ => break,
            }
        }
        if r.i == from {
            return None;
        }
        parts.push((comb, compound));
        let spaced = r.ws();
        comb = match r.peek() {
            None => break,
            Some(b'>') => Comb::Child,
            Some(b'+') => Comb::Next,
            Some(b'~') => Comb::Later,
            Some(_) if spaced => Comb::Descendant,
            Some(_) => return None,
        };
        if part != Part::Own {
            return None;
        }
        if comb != Comb::Descendant {
            r.i += 1;
        }
    }
    Some(Complex {
        parts,
        part,
        specificity: spec,
    })
}

fn attribute(r: &mut Reader) -> Option<Simple> {
    r.i += 1;
    r.ws();
    let name = r.ident()?.to_ascii_lowercase();
    r.ws();
    let op = match r.peek()? {
        b']' => {
            r.i += 1;
            return Some(Simple::Attr {
                name,
                op: 0,
                value: String::new(),
                fold: false,
                module: None,
            });
        }
        b'=' => b'=',
        c @ (b'~' | b'|' | b'^' | b'$' | b'*') => {
            r.i += 1;
            if r.peek() != Some(b'=') {
                return None;
            }
            c
        }
        _ => return None,
    };
    r.i += 1;
    r.ws();
    let value = match r.peek()? {
        q @ (b'"' | b'\'') => {
            r.i += 1;
            let end = r.i + r.s[r.i..].find(q as char)?;
            let v = r.s[r.i..end].to_string();
            r.i = end + 1;
            v
        }
        _ => r.ident()?,
    };
    r.ws();
    let fold = matches!(r.peek(), Some(b'i' | b'I'));
    if matches!(r.peek(), Some(b'i' | b'I' | b's' | b'S')) {
        r.i += 1;
        r.ws();
    }
    if r.peek() != Some(b']') {
        return None;
    }
    r.i += 1;
    let module = (name == "class" && matches!(op, b'*' | b'^' | b'~'))
        .then(|| loose_module(value.trim()))
        .flatten();
    Some(Simple::Attr {
        name,
        op,
        value: if fold {
            value.to_ascii_lowercase()
        } else {
            value
        },
        fold,
        module,
    })
}

/// Chromium takes any `::-webkit-` name; another it does not know spoils the
/// whole rule.
fn is_pseudo_element(name: &str) -> bool {
    const KNOWN: &[&str] = &[
        "first-line",
        "first-letter",
        "selection",
        "placeholder",
        "backdrop",
        "marker",
        "cue",
        "part",
        "slotted",
        "highlight",
        "file-selector-button",
        "target-text",
        "spelling-error",
        "grammar-error",
        "details-content",
        "scroll-marker",
        "scroll-marker-group",
        "scroll-button",
        "column",
        "checkmark",
        "picker",
        "picker-icon",
    ];
    KNOWN.contains(&name) || name.starts_with("-webkit-") || name.starts_with("view-transition")
}

fn heaviest<'a>(list: impl Iterator<Item = &'a Complex>, spec: &mut Specificity) {
    let max = list.map(|c| c.specificity).max().unwrap_or([0; 3]);
    for (s, m) in spec.iter_mut().zip(max) {
        *s = s.saturating_add(m);
    }
}

fn pseudo_class(
    name: &str,
    args: Option<&str>,
    spec: &mut Specificity,
    depth: usize,
    in_has: bool,
) -> Option<Simple> {
    let nth = |last, same_tag| {
        let text = args?.trim().to_ascii_lowercase();
        let (a, b) = parse_nth(text.split(" of ").next()?.trim())?;
        Some(Simple::Nth {
            a,
            b,
            last,
            same_tag,
        })
    };
    let fixed = |b, last, same_tag| Simple::Nth {
        a: 0,
        b,
        last,
        same_tag,
    };
    let simple = match name {
        "is" | "matches" | "-webkit-any" | "where" | "not" => {
            if depth >= MAX_DEPTH {
                return None;
            }
            let list = match name {
                "not" => split_outside(args?, ',')
                    .into_iter()
                    .map(|s| parse_inner(s, depth + 1, in_has))
                    .collect::<Option<_>>()?,
                _ => parse_list(args?, depth + 1, in_has),
            };
            if name != "where" {
                heaviest(list.iter(), spec);
            }
            return Some(if name == "not" {
                Simple::Not(list)
            } else {
                Simple::Is(list)
            });
        }
        "has" => {
            // Not allowed in itself (even via CSS escapes), and the work would multiply.
            if in_has || depth >= MAX_DEPTH {
                return None;
            }
            let args = args?;
            let list: Vec<(Comb, Complex)> = split_outside(args, ',')
                .into_iter()
                .map(|s| {
                    let (comb, rest) = match s.as_bytes().first()? {
                        b'>' => (Comb::Child, &s[1..]),
                        b'+' => (Comb::Next, &s[1..]),
                        b'~' => (Comb::Later, &s[1..]),
                        _ => (Comb::Descendant, s),
                    };
                    Some((comb, parse_inner(rest, depth + 1, true)?))
                })
                .collect::<Option<_>>()?;
            heaviest(list.iter().map(|(_, c)| c), spec);
            return Some(Simple::Has(list));
        }
        "root" => Simple::Root,
        "hover" => Simple::Hover,
        "active" => Simple::Active,
        "first-child" => fixed(1, false, false),
        "last-child" => fixed(1, true, false),
        "first-of-type" => fixed(1, false, true),
        "last-of-type" => fixed(1, true, true),
        "only-child" => Simple::Only,
        "nth-child" => nth(false, false)?,
        "nth-last-child" => nth(true, false)?,
        "nth-of-type" => nth(false, true)?,
        "nth-last-of-type" => nth(true, true)?,
        "empty" => Simple::Empty,
        "enabled" | "link" | "any-link" | "defined" | "read-only" | "scope" => Simple::Always,
        "focus" | "focus-visible" | "focus-within" | "disabled" | "checked" | "visited"
        | "target" | "indeterminate" | "valid" | "invalid" | "user-valid" | "user-invalid"
        | "required" | "optional" | "in-range" | "out-of-range" | "placeholder-shown"
        | "fullscreen" | "picture-in-picture" | "popover-open" | "modal" | "open" | "autofill"
        | "read-write" | "playing" | "paused" | "muted" | "seeking" | "buffering" | "stalled"
        | "volume-locked" | "current" | "past" | "future" | "default" | "lang" | "dir" | "host"
        | "host-context" | "state" | "target-current" | "has-slotted"
        | "active-view-transition" | "active-view-transition-type"
        // The parts and states of a scrollbar.
        | "horizontal" | "vertical" | "increment" | "decrement" | "start" | "end"
        | "double-button" | "single-button" | "no-button" | "corner-present"
        | "window-inactive" => Simple::Never,
        _ if name.starts_with("-webkit-") => Simple::Never,
        _ => return None,
    };
    spec[1] = spec[1].saturating_add(1);
    Some(simple)
}

fn parse_nth(text: &str) -> Option<(i32, i32)> {
    match text {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let Some((a, b)) = t.split_once('n') else {
        return Some((0, t.parse().ok()?));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        n => n.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.parse().ok()? };
    Some((a, b))
}

/// One search for what a selector matches.
struct Search<'a> {
    state: State,
    /// The element the pointer is on, unless it rests.
    at: usize,
    /// How many more tests the stylesheet may ask for.
    left: &'a Cell<u32>,
}

impl<'a> Search<'a> {
    fn rest(at: usize, left: &'a Cell<u32>) -> Self {
        Self {
            state: State::Rest,
            at,
            left,
        }
    }
}

/// Whether a selector fits an element. A misfit says who else it rules out,
/// or a few descendant steps would try every way up the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    Yes,
    /// Another element may do.
    NotHere,
    /// Nor do the siblings before this one.
    NotBeside,
    /// Nor do its siblings, the elements it sits in and theirs.
    Nowhere,
}

/// The page a stylesheet is matched against.
#[derive(Clone, Debug, Default)]
pub(super) struct Page {
    pub elements: Vec<Element>,
    by_class: HashMap<String, Vec<usize>>,
    by_id: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
}

impl Page {
    pub(super) fn new(elements: Vec<Element>) -> Self {
        let mut page = Self::default();
        for (i, el) in elements.iter().enumerate() {
            for c in &el.classes {
                page.by_class.entry(c.clone()).or_default().push(i);
            }
            page.by_id.entry(el.id.clone()).or_default().push(i);
            page.by_tag.entry(el.tag.clone()).or_default().push(i);
        }
        page.elements = elements;
        page
    }

    /// The elements of `among` that `sel` matches while the pointer rests on
    /// nothing, or on the element itself. Nothing once `left` tests are used up.
    pub(super) fn select(
        &self,
        sel: &Complex,
        state: State,
        among: &[usize],
        left: &Cell<u32>,
    ) -> Vec<usize> {
        let Some((_, last)) = sel.parts.last() else {
            return Vec::new();
        };
        let mut few: Option<&Vec<usize>> = None;
        for s in &last.simples {
            let hits = match s {
                Simple::Id(id) => self.by_id.get(id),
                Simple::Class(c) if c.module.is_none() && c.stand_in.is_none() => {
                    self.by_class.get(&c.name)
                }
                Simple::Tag(t) => self.by_tag.get(t),
                _ => continue,
            };
            let Some(hits) = hits else {
                return Vec::new();
            };
            if few.is_none_or(|f| hits.len() < f.len()) {
                few = Some(hits);
            }
        }
        let test = |i: &usize| {
            self.matches(
                sel,
                *i,
                &Search {
                    state,
                    at: *i,
                    left,
                },
            )
        };
        let found: Vec<usize> = match few {
            Some(few) if few.len() < among.len() => few
                .iter()
                .copied()
                .filter(|i| among.contains(i) && test(i))
                .collect(),
            _ => among.iter().copied().filter(|i| test(i)).collect(),
        };
        if left.get() == 0 {
            return Vec::new();
        }
        found
    }

    /// Whether the page has the element `sel` is about: a name in its last
    /// compound fits one, whatever state or place the rest asks for.
    pub(super) fn knows(&self, sel: &Complex, left: &Cell<u32>) -> bool {
        const NAMES: [&str; 5] = ["class", "id", "role", "data-test", "data-wave-color"];
        let Some((_, last)) = sel.parts.last() else {
            return false;
        };
        let any = |s| (0..self.elements.len()).any(|i| self.simple(s, i, &Search::rest(i, left)));
        last.simples.iter().any(|s| match s {
            Simple::Id(id) => self.by_id.contains_key(id),
            Simple::Class(_) => any(s),
            Simple::Attr { name, op: 1.., .. } => NAMES.contains(&name.as_str()) && any(s),
            // `main` or `body`, of which there is one.
            Simple::Tag(t) => self.by_tag.get(t).is_some_and(|e| e.len() == 1),
            Simple::Root => true,
            Simple::Is(list) => list.iter().any(|c| self.knows(c, left)),
            _ => false,
        })
    }

    /// Whether something on the page could hold what `sel` is about.
    pub(super) fn has_place(&self, sel: &Complex, left: &Cell<u32>) -> bool {
        match sel.parts.split_last() {
            Some((_, up)) if !up.is_empty() => (0..self.elements.len())
                .any(|i| self.fit(up, i, &Search::rest(i, left)) == Fit::Yes),
            _ => true,
        }
    }

    fn matches(&self, sel: &Complex, el: usize, search: &Search) -> bool {
        self.fit(&sel.parts, el, search) == Fit::Yes
    }

    fn fit(&self, parts: &[(Comb, Compound)], el: usize, search: &Search) -> Fit {
        let Some(((comb, last), rest)) = parts.split_last() else {
            return Fit::Yes;
        };
        if !last.simples.iter().all(|s| self.simple(s, el, search)) {
            return Fit::NotHere;
        }
        if rest.is_empty() {
            return Fit::Yes;
        }
        let up = |i: usize| self.elements[i].parent;
        match comb {
            Comb::Child => up(el).map_or(Fit::Nowhere, |p| self.fit(rest, p, search)),
            Comb::Descendant => {
                let mut cur = up(el);
                while let Some(p) = cur {
                    match self.fit(rest, p, search) {
                        Fit::NotHere | Fit::NotBeside => cur = up(p),
                        end => return end,
                    }
                }
                Fit::Nowhere
            }
            Comb::Next => self
                .before(el)
                .last()
                .map_or(Fit::NotBeside, |&p| self.fit(rest, p, search)),
            Comb::Later => self
                .before(el)
                .iter()
                .rev()
                .map(|&p| self.fit(rest, p, search))
                .find(|f| *f != Fit::NotHere)
                .unwrap_or(Fit::NotBeside),
        }
    }

    fn before(&self, el: usize) -> &[usize] {
        let all = &self.elements[el].siblings;
        let n = all.iter().position(|&i| i == el).unwrap_or(0);
        &all[..n]
    }

    fn simple(&self, s: &Simple, i: usize, search: &Search) -> bool {
        let Some(left) = search.left.get().checked_sub(1) else {
            return false;
        };
        search.left.set(left);
        let state = search.state;
        let el = &self.elements[i];
        // The pointer on an element is on everything it sits in too.
        let under = || {
            let mut cur = Some(search.at);
            while let Some(c) = cur {
                if c == i {
                    return true;
                }
                cur = self.elements[c].parent;
            }
            false
        };
        match s {
            Simple::Tag(t) => el.tag == *t,
            Simple::Id(id) => el.id == *id,
            Simple::Class(c) => c.matches(el),
            Simple::Attr {
                name,
                op,
                value,
                fold,
                module,
            } => {
                let Some((_, v)) = el.attrs.iter().find(|(n, _)| n == name) else {
                    return false;
                };
                if module
                    .as_deref()
                    .is_some_and(|m| el.classes.iter().any(|c| c.starts_with(m)))
                {
                    return true;
                }
                if *fold {
                    attr_holds(*op, &v.to_ascii_lowercase(), value)
                } else {
                    attr_holds(*op, v, value)
                }
            }
            Simple::Is(list) => list
                .iter()
                .any(|c| c.part == Part::Own && self.matches(c, i, search)),
            Simple::Not(list) => !list
                .iter()
                .any(|c| c.part == Part::Own && self.matches(c, i, search)),
            Simple::Has(list) => list.iter().any(|(comb, c)| self.has(i, *comb, c, search)),
            Simple::Nth {
                a,
                b,
                last,
                same_tag,
            } => {
                let mut n = 0;
                let count = |n: &mut i64, j: usize| {
                    if !same_tag || self.elements[j].tag == el.tag {
                        *n += 1;
                    }
                    j == i
                };
                if *last {
                    el.siblings.iter().rev().any(|&j| count(&mut n, j));
                } else {
                    el.siblings.iter().any(|&j| count(&mut n, j));
                }
                let (a, d) = (i64::from(*a), n - i64::from(*b));
                if a == 0 {
                    d == 0
                } else {
                    d % a == 0 && d / a >= 0
                }
            }
            Simple::Only => el.siblings.len() <= 1,
            Simple::Empty => el.children.is_empty(),
            Simple::Root => el.parent.is_none(),
            Simple::Hover => state != State::Rest && under(),
            Simple::Active => state == State::Active && under(),
            Simple::Never => false,
            Simple::Always => true,
        }
    }

    fn has(&self, i: usize, comb: Comb, sel: &Complex, search: &Search) -> bool {
        let el = &self.elements[i];
        match comb {
            Comb::Child => el.children.iter().any(|&c| self.matches(sel, c, search)),
            Comb::Descendant => el.children.iter().any(|&c| {
                self.matches(sel, c, search) || self.has(c, Comb::Descendant, sel, search)
            }),
            Comb::Next | Comb::Later => {
                let n = self.before(i).len();
                let after = el.siblings.get(n + 1..).unwrap_or_default();
                let take = if comb == Comb::Next { 1 } else { after.len() };
                after
                    .iter()
                    .take(take)
                    .any(|&c| self.matches(sel, c, search))
            }
        }
    }
}

fn attr_holds(op: u8, v: &str, want: &str) -> bool {
    match op {
        0 => true,
        b'=' => v == want,
        b'~' => !want.is_empty() && v.split_ascii_whitespace().any(|w| w == want),
        b'|' => v == want || v.strip_prefix(want).is_some_and(|r| r.starts_with('-')),
        b'^' => !want.is_empty() && v.starts_with(want),
        b'$' => !want.is_empty() && v.ends_with(want),
        _ => !want.is_empty() && v.contains(want),
    }
}
