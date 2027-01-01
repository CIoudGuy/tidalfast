//! What a stylesheet makes of each part of TIDAL's page: the cascade by
//! importance, layer, specificity and order over TIDAL's own rules, with
//! custom properties inherited down the page as in a browser.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use egui::Color32;

use crate::css_filter::ColorFilter;
use crate::ui::plugin_slots::css;

use super::background::{gradient_tint, images};
use super::page::{RefPage, StockRule, View, reference, stock_token};
use super::parse::{PropertyDef, REF_VIEWPORT, expand_light_dark, words};
use super::selector::{self, Complex, Part, Specificity, State};
use super::targets::{Cascade, Pseudo, Target, classify_targets};

type Decl = (String, String, bool);
pub(super) type Decls = Arc<Vec<Decl>>;

/// The layer number of rules outside every `@layer`.
pub(super) const NO_LAYER: i32 = i32::MAX;

// A stylesheet comes from a stranger and may be written to hang the app or eat
// its memory, so what it can ask for ends somewhere. Each limit is about a
// hundred times what the largest real theme needs.

/// How many times an element is held against a piece of a selector.
const MAX_TESTS: u32 = 20_000_000;
/// How many declarations are noted on elements, each element for itself.
const MAX_NOTED: usize = 200_000;
/// How long a value may get; an embedded picture may take 2 MB.
const MAX_VALUE: usize = 4 << 20;
/// How much text the values that are read may add up to.
const MAX_TEXT: usize = 128 << 20;
/// What looking up a variable costs besides its text. Plain values that are
/// shorter are always read.
const LOOK_UP: usize = 128;
/// How many variables and fallbacks may hang on each other. Each takes a piece
/// of the stack.
const MAX_CHAIN: usize = 64;

#[derive(Clone, Debug)]
struct Hit {
    layer: i32,
    specificity: Specificity,
    order: u32,
    decls: Decls,
}

/// Which pointer states a matched rule applies to. Plain rules (no `:hover`
/// or `:active`) apply in every state (`Any`), while `:hover`/`:active`-
/// dependent rules (including `:not(:hover)` / `:not(:active)`) apply only in
/// the exact states where their selector actually matched.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) enum RuleState {
    Any,
    Rest,
    Hover,
    Active,
}

/// One box of the page: an element's own or that of a pseudo-element.
type BoxOf = (View, usize, Part, RuleState);

/// The rules that reach the read elements.
#[derive(Debug, Default)]
pub(super) struct Matched {
    hits: HashMap<BoxOf, Vec<Hit>>,
    noted: usize,
    /// Whether some rule is for one of the two modes only.
    pub by_mode: bool,
}

/// Where a selector leads that finds none of the read elements.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Stray {
    /// To another element of TIDAL's page.
    Elsewhere,
    /// To an element the page has, in a state, a place or a mode it is not
    /// in: the rule is not for the page as it is.
    Unmet,
    /// Nowhere: the page has nothing by that name.
    Unknown,
}

/// The states a selector can match in.
fn pointer_states(sel: &Complex) -> &'static [(State, RuleState)] {
    if sel.uses_pointer_state() {
        &[
            (State::Rest, RuleState::Rest),
            (State::Hover, RuleState::Hover),
            (State::Active, RuleState::Active),
        ]
    } else {
        &[(State::Rest, RuleState::Any)]
    }
}

impl Matched {
    /// Notes a rule on every element `found` has.
    pub(super) fn add(&mut self, found: &Found, layer: i32, order: u32, decls: &Decls) {
        let Some(sel) = found.sel.as_ref().filter(|s| s.part != Part::Other) else {
            return;
        };
        for at in &found.hits {
            self.noted += decls.len();
            if self.noted > MAX_NOTED {
                return;
            }
            self.hits.entry(*at).or_default().push(Hit {
                layer,
                specificity: sel.specificity,
                order,
                decls: Arc::clone(decls),
            });
        }
    }
}

/// A parsed selector and the read elements it matches.
pub(super) struct Found {
    sel: Option<Complex>,
    pub hits: Vec<BoxOf>,
    /// It may match something else on the page of the other mode.
    by_mode: bool,
    stray: OnceCell<Stray>,
    guesses: OnceCell<Vec<(Target, Pseudo)>>,
}

impl Found {
    /// Whether a browser can read the selector.
    pub(super) fn reads(&self) -> bool {
        self.sel.is_some()
    }
}

/// Looks up what one stylesheet's selectors match. It repeats them, and the
/// dark and the light pass read the same ones, so the last few are remembered.
pub(super) struct Finder {
    /// By mode: dark, light.
    seen: [HashMap<String, Rc<Found>>; 2],
    /// How many more tests the stylesheet may ask for.
    left: Cell<u32>,
    /// How much text its `:is()` lists came to while guessing.
    spelled_out: usize,
}

impl Default for Finder {
    fn default() -> Self {
        Self {
            seen: Default::default(),
            left: Cell::new(MAX_TESTS),
            spelled_out: 0,
        }
    }
}

/// Whether `selector` can tell the two modes' pages apart. Only the root's
/// classes and the attributes named for the theme or the mode differ. An
/// attribute's value may be a piece of such a class, and an escape can hide
/// any of them.
fn asks_for_mode(selector: &str) -> bool {
    let low = selector.to_ascii_lowercase();
    ["light", "dark", "theme", "mode", "\\"]
        .iter()
        .any(|w| low.contains(w))
        || low
            .split(['"', '\'', '=', ']'])
            .any(|v| !v.is_empty() && "light light-mode dark dark-mode".contains(v))
}

impl Finder {
    pub(super) fn find(&mut self, text: &str, light: bool) -> Rc<Found> {
        const KEPT: usize = 4096;
        let mode = usize::from(light);
        let other = self.seen[1 - mode].get(text).filter(|f| !f.by_mode);
        if let Some(f) = self.seen[mode].get(text).or(other) {
            return Rc::clone(f);
        }
        let sel = selector::parse(text);
        let mut hits = Vec::new();
        if let Some(sel) = &sel {
            let states = pointer_states(sel);
            for view in [View::Browse, View::NowPlaying] {
                let r = reference(view, light);
                for &(state, rule_state) in states {
                    for el in r.page.select(sel, state, &r.read, &self.left) {
                        hits.push((view, el, sel.part, rule_state));
                    }
                }
            }
        }
        let f = Rc::new(Found {
            sel,
            hits,
            by_mode: asks_for_mode(text),
            stray: OnceCell::new(),
            guesses: OnceCell::new(),
        });
        let seen = &mut self.seen[mode];
        if seen.len() >= KEPT {
            seen.clear();
        }
        seen.insert(text.to_string(), Rc::clone(&f));
        f
    }

    /// What `text` is for by its name.
    pub(super) fn guesses<'f>(&mut self, found: &'f Found, text: &str) -> &'f [(Target, Pseudo)] {
        let guess = || classify_targets(text, &mut self.spelled_out);
        found.guesses.get_or_init(guess)
    }

    /// Whether `text` finds other elements in the other mode.
    pub(super) fn differs(&mut self, found: &Found, text: &str, light: bool) -> bool {
        found.by_mode && self.find(text, !light).hits != found.hits
    }

    /// Where the selector `text` leads, which finds none of the read elements.
    pub(super) fn stray(&mut self, text: &str, light: bool) -> Stray {
        let found = self.find(text, light);
        let Some(sel) = &found.sel else {
            return Stray::Unknown;
        };
        let left = &self.left;
        let on = |light: bool, test: &dyn Fn(&RefPage) -> bool| {
            [View::Browse, View::NowPlaying]
                .into_iter()
                .any(|view| test(reference(view, light)))
        };
        *found.stray.get_or_init(|| {
            let states = pointer_states(sel);
            let elsewhere = |r: &RefPage| {
                states
                    .iter()
                    .any(|&(s, _)| !r.page.select(sel, s, &r.unread, left).is_empty())
            };
            let place = |r: &RefPage| r.page.has_place(sel, left);
            if on(light, &elsewhere) {
                Stray::Elsewhere
            } else if on(light, &|r| r.page.knows(sel, left))
                || (found.by_mode && !on(light, &place) && on(!light, &place))
            {
                Stray::Unmet
            } else {
                Stray::Unknown
            }
        })
    }
}

/// Importance, layer, specificity, the rule's place in the sheet and the
/// declaration's in the rule.
type Weight = (bool, i32, Specificity, u32, usize);

impl Hit {
    fn weighed(&self) -> impl Iterator<Item = (Weight, &Decl)> {
        self.decls.iter().enumerate().map(|(i, d)| {
            let layer = if d.2 { -self.layer } else { self.layer };
            ((d.2, layer, self.specificity, self.order + 1, i), d)
        })
    }
}

/// What wins on one box under each name a declaration can have.
type Winners<'a> = HashMap<&'a str, (Weight, &'a str)>;

/// A value and whether the theme had a hand in it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Value {
    pub text: String,
    pub themed: bool,
}

/// A straight-alpha colour while boxes are stacked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Ink {
    rgb: [f32; 3],
    a: f32,
}

impl Ink {
    pub(super) fn new(c: Color32) -> Self {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        Self {
            rgb: [r, g, b].map(f32::from),
            a: f32::from(a) / 255.0,
        }
    }

    pub(super) fn over(self, under: Self) -> Self {
        let a = self.a + under.a * (1.0 - self.a);
        if a <= 0.0 {
            return Self::default();
        }
        let k = under.a * (1.0 - self.a);
        Self {
            rgb: std::array::from_fn(|i| (self.rgb[i] * self.a + under.rgb[i] * k) / a),
            a,
        }
    }

    pub(super) fn fade(mut self, k: f32) -> Self {
        self.a *= k;
        self
    }

    /// As it looks through a filter.
    fn filtered(self, f: &ColorFilter) -> Self {
        let rgb = self.rgb.map(|v| v.round().clamp(0.0, 255.0) as u8);
        Self {
            rgb: f.apply_color(rgb).map(f32::from),
            ..self
        }
    }

    pub(super) fn color(self) -> Color32 {
        let [r, g, b] = self.rgb.map(|v| v.round().clamp(0.0, 255.0) as u8);
        Color32::from_rgba_unmultiplied(r, g, b, (self.a * 255.0).round() as u8)
    }
}

/// The surface a region shows: its boxes laid over each other.
#[derive(Clone, Debug, Default)]
pub(super) struct Surface {
    pub fill: Color32,
    pub say: Say,
    /// The `backdrop-filter` the page behind is seen through.
    pub glass: Option<String>,
}

/// What a theme says of the colour of a part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Say {
    #[default]
    Nothing,
    /// It takes TIDAL's away.
    Clear,
    Color,
}

/// What a custom property comes to on each element that was asked.
type ByElement = HashMap<(View, usize), Option<Rc<Value>>>;

pub(super) struct Looks<'a> {
    matched: &'a Matched,
    tokens: &'a BTreeMap<String, String>,
    /// Custom properties the stylesheet registers.
    registered: &'a BTreeMap<String, PropertyDef>,
    light: bool,
    won: RefCell<HashMap<BoxOf, Rc<Winners<'a>>>>,
    /// The custom properties worked out so far, by name.
    vars: RefCell<HashMap<String, ByElement>>,
    /// Those being worked out, each asked for by the one before it.
    open: RefCell<Vec<Open>>,
    /// How many values are being filled in, each for the one before it.
    depth: Cell<usize>,
    text_left: Cell<usize>,
}

/// A custom property being worked out on the element that declares it.
struct Open {
    at: (View, usize),
    name: String,
    /// It asks for itself, by way of others or not.
    ring: bool,
}

pub(super) const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const CURRENT: &str = "currentcolor";

impl<'a> Looks<'a> {
    pub(super) fn new(
        matched: &'a Matched,
        tokens: &'a BTreeMap<String, String>,
        registered: &'a BTreeMap<String, PropertyDef>,
        light: bool,
    ) -> Self {
        Self {
            matched,
            tokens,
            registered,
            light,
            won: RefCell::default(),
            vars: RefCell::default(),
            open: RefCell::default(),
            depth: Cell::new(0),
            text_left: Cell::new(MAX_TEXT),
        }
    }

    fn page(&self, view: View) -> &'static RefPage {
        reference(view, self.light)
    }

    pub(super) fn element(&self, view: View, key: &str) -> Option<usize> {
        self.page(view).kept.get(key).copied()
    }

    fn parent(&self, view: View, el: usize) -> Option<usize> {
        self.page(view).page.elements[el].parent
    }

    /// The elements from the document's root down to `key`.
    pub(super) fn chain(&self, view: View, key: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut cur = self.element(view, key);
        while let Some(el) = cur {
            out.push(el);
            cur = self.parent(view, el);
        }
        out.reverse();
        out
    }

    pub(super) fn key(&self, view: View, el: usize) -> &'static str {
        &self.page(view).page.elements[el].key
    }

    /// What the theme's rules come to on one box; `None` when there are none.
    fn won(&self, at: BoxOf) -> Option<Rc<Winners<'a>>> {
        let hits = self.matched.hits.get(&at)?;
        if let Some(w) = self.won.borrow().get(&at) {
            return Some(Rc::clone(w));
        }
        let mut out = Winners::new();
        for (w, (name, value, _)) in hits.iter().flat_map(Hit::weighed) {
            let best = out.entry(name).or_insert((w, value));
            if w > best.0 {
                *best = (w, value);
            }
        }
        let out = Rc::new(out);
        self.won.borrow_mut().insert(at, Rc::clone(&out));
        Some(out)
    }

    /// The declaration that wins for `prop` (a longhand): the property it is
    /// written as, its value, and whether it is the theme's.
    fn winner(
        &self,
        (view, el): (View, usize),
        part: Part,
        state: State,
        prop: &str,
    ) -> Option<(&'a str, &'a str, bool)> {
        let mut best: Option<(Weight, &str, &str, bool)> = None;
        let mut offer = |w: Weight, name: &'a str, value: &'a str, theme: bool| {
            if best.as_ref().is_none_or(|(b, ..)| w >= *b) {
                best = Some((w, name, value, theme));
            }
        };
        let custom = prop.starts_with("--");
        let stock_states: &[State] = match state {
            State::Rest => &[State::Rest],
            State::Hover => &[State::Rest, State::Hover],
            State::Active => &[State::Rest, State::Hover, State::Active],
        };
        if !custom && let Some(rules) = self.page(view).stock.get(&el) {
            let here = |r: &&StockRule| r.part == part && stock_states.contains(&r.state);
            for r in rules.iter().filter(here) {
                if covers(r.prop, prop) {
                    let weight = (false, NO_LAYER, r.specificity, 0, 0);
                    offer(weight, r.prop, r.value, false);
                }
            }
        }
        let rule_states = [
            RuleState::Any,
            match state {
                State::Rest => RuleState::Rest,
                State::Hover => RuleState::Hover,
                State::Active => RuleState::Active,
            },
        ];
        let others: &[&str] = if custom { &[] } else { &SHORTHANDS };
        for s in rule_states {
            let Some(won) = self.won((view, el, part, s)) else {
                continue;
            };
            let others = others.iter().copied().filter(|name| covers(name, prop));
            for name in others.chain([prop]) {
                if let Some((&name, &(weight, value))) = won.get_key_value(name) {
                    offer(weight, name, value, true);
                }
            }
        }
        best.map(|(_, name, value, theme)| (name, value, theme))
    }

    /// A custom property as `el` sees it.
    fn var(&self, view: View, el: usize, name: &str) -> Option<Rc<Value>> {
        let known = |vars: &HashMap<_, ByElement>| vars.get(name)?.get(&(view, el)).cloned();
        if let Some(v) = known(&self.vars.borrow()) {
            return v;
        }
        let v = self.var_uncached(view, el, name);
        let mut vars = self.vars.borrow_mut();
        let by_element = vars.entry(name.to_string()).or_default();
        by_element.insert((view, el), v.clone());
        v
    }

    fn var_uncached(&self, view: View, el: usize, name: &str) -> Option<Rc<Value>> {
        if let Some((_, raw, _)) = self.winner((view, el), Part::Own, State::Rest, name) {
            match raw.trim().to_ascii_lowercase().as_str() {
                "inherit" | "unset" | "revert" | "revert-layer" => {}
                "initial" => return None,
                _ => return self.declared(view, el, name, raw).map(Rc::new),
            }
        }
        // TIDAL declares its market tokens on its theme box, so a theme's on
        // the root never get past it.
        let shadowed = name.starts_with("--market-") && self.key(view, el) == "market-theme";
        let registered = self.registered.get(name);
        if !shadowed
            && registered.is_none_or(|d| d.inherits)
            && let Some(p) = self.parent(view, el)
        {
            return self.var(view, p, name);
        }
        let at = if name.starts_with("--market-") { el } else { 0 };
        let link = stock_token(name).and_then(|raw| self.fill_vars(view, at, raw));
        let own = self.tokens.get(name);
        match own {
            _ if link.as_ref().is_some_and(|v| v.themed) => link,
            Some(raw) if raw.contains("var(") => self.fill_vars(view, at, raw),
            Some(raw) => Some(Value {
                text: raw.clone(),
                themed: registered.is_some(),
            }),
            None => link,
        }
        .map(Rc::new)
    }

    /// What `raw` gives the custom property `name` on `el`. Properties that ask
    /// for each other in a ring have no value, as in a browser.
    fn declared(&self, view: View, el: usize, name: &str, raw: &str) -> Option<Value> {
        let mut open = self.open.borrow_mut();
        let same = |o: &Open| o.at == (view, el) && o.name == name;
        if let Some(from) = open.iter().position(same) {
            open[from..].iter_mut().for_each(|o| o.ring = true);
            return None;
        }
        open.push(Open {
            at: (view, el),
            name: name.to_string(),
            ring: false,
        });
        drop(open);
        let v = self.fill_vars(view, el, raw);
        let ring = self.open.borrow_mut().pop().is_some_and(|o| o.ring);
        v.filter(|_| !ring).map(|v| Value { themed: true, ..v })
    }

    /// Whether `n` more bytes of text may be read.
    fn afford(&self, n: usize) -> bool {
        let left = self.text_left.get().checked_sub(n);
        self.text_left.set(left.unwrap_or(self.text_left.get()));
        left.is_some()
    }

    /// `raw` with every `var()` replaced, or `None` when one of them has
    /// neither a value nor a fallback, which makes the declaration void.
    fn fill_vars(&self, view: View, el: usize, raw: &str) -> Option<Value> {
        if !raw.contains("var(") && (raw.len() <= LOOK_UP || self.afford(raw.len())) {
            return Some(Value {
                text: raw.to_string(),
                themed: false,
            });
        }
        if css::too_deep(raw) || self.depth.get() >= MAX_CHAIN || !self.afford(raw.len()) {
            return None;
        }
        self.depth.set(self.depth.get() + 1);
        let v = self.fill_each(view, el, raw);
        self.depth.set(self.depth.get() - 1);
        v
    }

    fn fill_each(&self, view: View, el: usize, raw: &str) -> Option<Value> {
        let mut out = String::with_capacity(raw.len());
        let mut themed = false;
        let mut rest = raw;
        while let Some(at) = rest.find("var(") {
            let end = css::matching_paren(rest, at + 3)?;
            let inner = &rest[at + 4..end];
            let (name, fallback) = match inner.find(',') {
                Some(c) => (inner[..c].trim(), Some(inner[c + 1..].trim())),
                None => (inner.trim(), None),
            };
            out.push_str(&rest[..at]);
            let v = match self.var(view, el, name) {
                Some(v) => v,
                None => Rc::new(self.fill_vars(view, el, fallback?)?),
            };
            themed |= v.themed;
            if out.len() + v.text.len() > MAX_VALUE || !self.afford(LOOK_UP + v.text.len()) {
                return None;
            }
            out.push_str(&v.text);
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        Some(Value { text: out, themed })
    }

    /// The computed text of a longhand, before inheritance.
    pub(super) fn get(
        &self,
        at: (View, usize),
        part: Part,
        state: State,
        prop: &str,
    ) -> Option<Value> {
        let (name, raw, theme) = self.winner(at, part, state, prop)?;
        let Some(v) = self.fill_vars(at.0, at.1, raw) else {
            return theme.then(|| Value {
                text: "unset".into(),
                themed: true,
            });
        };
        let mut themed = v.themed || theme;
        let mut text = expand_light_dark(&v.text, self.light).trim().to_string();
        // The words' colour inside a mix or a gradient; alone, `color` reads it.
        if text.len() > CURRENT.len() && text.to_ascii_lowercase().contains(CURRENT) {
            let ink = match prop {
                "color" => self.ink(at.0, self.parent(at.0, at.1)?, Part::Own, state),
                _ => self.ink(at.0, at.1, part, state),
            }?;
            themed |= ink.themed;
            text = with_ink(&text, css::color(&ink.text)?);
        }
        let text = longhand(name, prop, &text)?;
        if text == "inherit" && prop != "color" {
            let around = match part {
                Part::Own => self.parent(at.0, at.1),
                _ => Some(at.1),
            };
            let v = around.and_then(|el| self.get((at.0, el), Part::Own, state, prop));
            return Some(Value {
                text: v.map_or("unset".into(), |v| v.text),
                themed,
            });
        }
        Some(Value { text, themed })
    }

    pub(super) fn own(&self, at: (View, usize), part: Part, prop: &str) -> Option<Value> {
        self.get(at, part, State::Rest, prop)
    }

    /// The colour of an element's words in `state`.
    pub(super) fn ink(&self, view: View, el: usize, part: Part, state: State) -> Option<Value> {
        if let Some(v) = self.get((view, el), part, state, "color") {
            match v.text.to_ascii_lowercase().as_str() {
                "inherit" | "unset" | "currentcolor" => {}
                "initial" => {
                    return Some(Value {
                        text: "#000".into(),
                        ..v
                    });
                }
                _ if css::color(&v.text).is_some() => return Some(v),
                _ => {}
            }
        }
        if part != Part::Own {
            return self.ink(view, el, Part::Own, state);
        }
        self.ink(view, self.parent(view, el)?, Part::Own, state)
    }

    /// The `font-family` list an element's words are written in.
    pub(super) fn family(&self, view: View, el: usize) -> Option<Value> {
        let mut cur = Some(el);
        while let Some(el) = cur {
            if let Some(v) = self.get((view, el), Part::Own, State::Rest, "font-family")
                && !matches!(
                    v.text.to_ascii_lowercase().as_str(),
                    "inherit" | "unset" | "revert" | "revert-layer"
                )
            {
                return Some(v);
            }
            cur = self.parent(view, el);
        }
        None
    }

    pub(super) fn color(
        &self,
        at: (View, usize),
        part: Part,
        state: State,
        prop: &str,
    ) -> Option<(Color32, bool)> {
        let v = self.get(at, part, state, prop)?;
        if v.text.eq_ignore_ascii_case("currentcolor") {
            let ink = self.ink(at.0, at.1, part, state)?;
            return Some((css::color(&ink.text)?, v.themed || ink.themed));
        }
        let c = css::color(&v.text).unwrap_or(Color32::TRANSPARENT);
        Some((c, v.themed))
    }

    fn number(&self, at: (View, usize), part: Part, prop: &str) -> Option<(f32, bool)> {
        let v = self.own(at, part, prop)?;
        let t = v.text.trim();
        let n = match t.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
            None => css::length(t, 14.0, 1.0, REF_VIEWPORT)?,
        };
        n.is_finite().then_some((n, v.themed))
    }

    /// Whether this box is drawn at all; a pseudo-element needs `content`.
    pub(super) fn drawn(&self, at: (View, usize), part: Part) -> bool {
        let word = |p: &str| self.own(at, part, p).map(|v| v.text.to_ascii_lowercase());
        if word("display").as_deref() == Some("none")
            || word("visibility").as_deref() == Some("hidden")
        {
            return false;
        }
        part == Part::Own
            || !matches!(
                word("content").as_deref(),
                None | Some("none" | "normal" | "unset" | "initial")
            )
    }

    pub(super) fn opacity(&self, at: (View, usize), part: Part) -> (f32, bool) {
        self.number(at, part, "opacity")
            .map_or((1.0, false), |(n, t)| (n.clamp(0.0, 1.0), t))
    }

    /// Whether a pseudo-element lies over (about) the whole of its element.
    pub(super) fn covers_box(&self, at: (View, usize), part: Part) -> bool {
        if part == Part::Own {
            return true;
        }
        let raw = |p: &str| self.own(at, part, p).map(|v| v.text);
        if !matches!(raw("position").as_deref(), Some("absolute" | "fixed")) {
            return false;
        }
        let spans = |size: &str, a: &str, b: &str| {
            if let Some(s) = raw(size).filter(|s| s != "auto") {
                return css::length(&s, 14.0, 100.0, [100.0, 100.0]).is_some_and(|n| {
                    let relative = s.contains('%') || s.contains("vw") || s.contains("vh");
                    if relative { n >= 90.0 } else { n >= 600.0 }
                });
            }
            [a, b].iter().all(|side| {
                raw(side)
                    .and_then(|s| css::length(&s, 14.0, 100.0, REF_VIEWPORT))
                    .is_some_and(|n| n <= 8.0)
            })
        };
        spans("width", "left", "right") && spans("height", "top", "bottom")
    }

    /// One box's own paint, its gradients averaged. Without `stock`, only what
    /// the theme lays there.
    fn paint(&self, at: (View, usize), part: Part, state: State, stock: bool) -> (Ink, Say) {
        let (mut ink, mut say) = (Ink::default(), Say::Nothing);
        let mut lay = |c: Color32, themed: bool| {
            if themed {
                say = say.max(if c.a() > 0 { Say::Color } else { Say::Clear });
            }
            if themed || stock {
                ink = Ink::new(c).over(ink);
            }
        };
        if let Some((c, t)) = self.color(at, part, state, "background-color") {
            lay(c, t);
        }
        if let Some(v) = self.get(at, part, state, "background-image") {
            lay(Color32::TRANSPARENT, v.themed);
            for item in images(&v.text).into_iter().rev() {
                if let Some(c) = gradient_tint(item) {
                    lay(c, v.themed);
                }
            }
        }
        (ink, say)
    }

    /// The boxes of `keys` (outermost first) laid over each other. `None`
    /// when the theme changes none of them.
    pub(super) fn surface(&self, view: View, keys: &[&str], state: State) -> Option<Surface> {
        let (surface, themed) = self.stacked(view, keys, state, true);
        themed.then_some(surface)
    }

    /// Like [`Self::surface`], with whether the theme had a hand in it. Without
    /// `stock`, TIDAL's own paint is left out.
    pub(super) fn stacked(
        &self,
        view: View,
        keys: &[&str],
        state: State,
        stock: bool,
    ) -> (Surface, bool) {
        let (mut say, mut themed_glass) = (Say::Nothing, false);
        // What lies behind the outermost box with glass, and what is in it.
        let (mut behind, mut ink) = (Ink::default(), Ink::default());
        let mut glass = None;
        let (mut no_glass, mut closed) = (false, false);
        for key in keys {
            let Some(el) = self.element(view, key) else {
                continue;
            };
            let at = (view, el);
            for part in [Part::Own, Part::Before, Part::After] {
                if !self.drawn(at, part) {
                    let hidden = |p| self.own(at, part, p).is_some_and(|v| v.themed);
                    if part != Part::Own && (hidden("display") || hidden("content")) {
                        say = say.max(Say::Clear);
                    }
                    continue;
                }
                if !self.covers_box(at, part) {
                    continue;
                }
                let (paint, said) = self.paint(at, part, state, stock);
                let (mut opacity, faded) = self.opacity(at, part);
                // TIDAL fades some glass in once the page scrolls; what a
                // theme makes of it is meant for then.
                if (opacity, faded) == (0.0, false) {
                    if said == Say::Nothing {
                        continue;
                    }
                    opacity = 1.0;
                }
                say = say.max(said);
                if faded {
                    say = say.max(Say::Clear);
                }
                if let Some(v) = self.own(at, part, "backdrop-filter") {
                    themed_glass |= v.themed;
                    if matches!(v.text.as_str(), "none" | "unset" | "initial" | "") {
                        no_glass |= v.themed;
                    } else if v.themed || !no_glass {
                        // (A theme that takes the glass off a part does not
                        // want TIDAL's own back.)
                        let seen = ColorFilter::parse(&v.text)
                            .filter(|_| v.themed || stock)
                            .map_or(ink, |f| ink.filtered(&f));
                        if closed {
                            // Glass in a box with glass sees no further than
                            // that box, and lays what it sees over it again.
                            ink = seen.over(ink);
                        } else if part == Part::Own {
                            (behind, ink, closed) = (seen, Ink::default(), true);
                            glass = Some(v.text);
                        } else {
                            ink = seen;
                            glass = Some(v.text);
                        }
                    }
                }
                ink = paint.fade(opacity).over(ink);
            }
        }
        let fill = ink.over(behind).color();
        let themed = themed_glass || say > Say::Nothing;
        (Surface { fill, say, glass }, themed)
    }

    /// The largest corner radius of a box, and whether the theme set it.
    /// A percentage is taken of `size`, the box's shorter side.
    pub(super) fn radius(
        &self,
        view: View,
        key: &str,
        size: f32,
        state: State,
    ) -> Option<(f32, bool)> {
        let at = (view, self.element(view, key)?);
        let mut out: Option<(f32, bool)> = None;
        for corner in ["top-left", "top-right", "bottom-right", "bottom-left"] {
            let corner = format!("border-{corner}-radius");
            let Some(v) = self.get(at, Part::Own, state, &corner) else {
                continue;
            };
            let first = css::words_iter(&v.text).next().unwrap_or("0");
            let n = css::length(first, 14.0, size, REF_VIEWPORT)
                .filter(|n| n.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, size * 0.5);
            out = Some(match out {
                Some((m, t)) => (m.max(n), t || v.themed),
                None => (n, v.themed),
            });
        }
        out
    }

    /// The strongest visible edge of a box as `(width, colour, sides)`, the
    /// sides as bits from the top clockwise; `Some(None)` when the theme
    /// leaves it without one.
    pub(super) fn border(&self, view: View, key: &str) -> Option<Option<(f32, Color32, u8)>> {
        let el = self.element(view, key)?;
        let at = (view, el);
        let mut themed = false;
        let mut best: Option<(f32, Color32, u8)> = None;
        let offer = |best: &mut Option<(f32, Color32, u8)>, w: f32, c: Color32, sides: u8| {
            let strength = |w: f32, c: Color32| w.min(3.0) * f32::from(c.a());
            if w <= 0.0 || c.a() <= 4 {
                return;
            }
            match best {
                Some((bw, bc, bs)) if *bc == c && *bw == w => *bs |= sides,
                Some((bw, bc, _)) if strength(w, c) <= strength(*bw, *bc) => {}
                _ => *best = Some((w, c, sides)),
            }
        };
        let edges = SIDES
            .iter()
            .map(|s| format!("border-{s}"))
            .chain(["outline".to_string()]);
        for (i, edge) in edges.enumerate() {
            // An outline lies around the border, which is what shows.
            if i == 4 && best.is_some() {
                break;
            }
            let bits = if i < 4 { 1 << i } else { 15 };
            let style = self.own(at, Part::Own, &format!("{edge}-style"));
            themed |= style.as_ref().is_some_and(|v| v.themed);
            if style.is_none_or(|v| {
                matches!(
                    v.text.as_str(),
                    "none" | "hidden" | "unset" | "initial" | "auto"
                )
            }) {
                continue;
            }
            let width = self.own(at, Part::Own, &format!("{edge}-width"));
            let w = width.as_ref().map_or(3.0, |v| match v.text.as_str() {
                "thin" => 1.0,
                "medium" => 3.0,
                "thick" => 5.0,
                t => css::length(t, 14.0, 0.0, REF_VIEWPORT).unwrap_or(0.0),
            });
            themed |= width.is_some_and(|v| v.themed);
            let color = self
                .color(at, Part::Own, State::Rest, &format!("{edge}-color"))
                .or_else(|| {
                    let ink = self.ink(view, el, Part::Own, State::Rest)?;
                    Some((css::color(&ink.text)?, false))
                });
            if let Some((c, t)) = color {
                themed |= t;
                offer(&mut best, w, c, bits);
            }
        }
        themed.then_some(best)
    }

    /// The theme's declarations on `keys` as one cascade with every `var()`
    /// filled in, later elements over earlier ones.
    pub(super) fn cascade(&self, view: View, keys: &[&str], part: Part) -> Cascade {
        let mut out = Cascade::default();
        for key in keys {
            let Some(el) = self.element(view, key) else {
                continue;
            };
            let any = self.matched.hits.get(&(view, el, part, RuleState::Any));
            let rest = self.matched.hits.get(&(view, el, part, RuleState::Rest));
            if any.is_none() && rest.is_none() {
                continue;
            }
            let mut sorted: Vec<(Weight, &Decl)> = any
                .into_iter()
                .chain(rest)
                .flatten()
                .flat_map(Hit::weighed)
                .collect();
            sorted.sort_by_key(|(w, _)| *w);
            for (_, (name, raw, important)) in sorted {
                if name.starts_with("--") {
                    if self.afford(raw.len()) {
                        out.add(name, raw, *important);
                    }
                } else if let Some(v) = self.fill_vars(view, el, raw) {
                    out.add(name, &expand_light_dark(&v.text, self.light), *important);
                }
            }
        }
        out
    }
}

/// What a longhand can be set by besides a declaration of its own name.
const SHORTHANDS: [&str; 16] = [
    "all",
    "background",
    "font",
    "inset",
    "margin",
    "padding",
    "outline",
    "border",
    "border-radius",
    "border-color",
    "border-width",
    "border-style",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
];

/// Whether a declaration of `name` sets the longhand `prop`.
pub(super) fn covers(name: &str, prop: &str) -> bool {
    if name == prop {
        return true;
    }
    if prop.starts_with("--") {
        return false;
    }
    match name {
        "all" => true,
        "background" => prop.starts_with("background-") && prop != "background-blend-mode",
        "inset" => SIDES.contains(&prop),
        "font" => prop == "font-family",
        "margin" | "padding" | "outline" => {
            prop.strip_prefix(name).is_some_and(|r| r.starts_with('-')) && prop != "outline-offset"
        }
        "border" => prop.starts_with("border-") && !prop.ends_with("-radius"),
        "border-radius" => prop.starts_with("border-") && prop.ends_with("-radius"),
        "border-color" | "border-width" | "border-style" => {
            prop.starts_with("border-") && prop.ends_with(&name[6..]) && prop.len() > name.len()
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            prop.strip_prefix(name).is_some_and(|r| r.starts_with('-'))
                && !prop.ends_with("-radius")
        }
        _ => false,
    }
}

/// Whether a browser can read a colour, a background or a border; one it
/// cannot is dropped as if it were not written.
pub(super) fn accepts(name: &str, value: &str) -> bool {
    const PLACES: &[&str] = &[
        "",
        "none",
        "auto",
        "cover",
        "contain",
        "left",
        "right",
        "top",
        "bottom",
        "center",
        "repeat",
        "repeat-x",
        "repeat-y",
        "no-repeat",
        "space",
        "round",
        "scroll",
        "fixed",
        "local",
        "border-box",
        "padding-box",
        "content-box",
        "text",
    ];
    let border = name.starts_with("border") || name.starts_with("outline");
    if !border && !matches!(name, "color" | "background" | "background-color") {
        return true;
    }
    let low = value.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    if low.contains("var(") || low.contains("env(") || is_wide(&low) {
        return true;
    }
    let is_length = |w: &str| css::length(w, 14.0, 1.0, REF_VIEWPORT).is_some();
    let is_color = |w: &str| is_valid_color(w, 0);
    match name {
        "border-color" => css::words_iter(&low).all(is_color),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" => {
            css::words_iter(&low)
                .all(|w| EDGE_STYLES.contains(&w) || is_edge_width(w) || is_color(w))
        }
        "background" => {
            let mut layers = css::split_top_iter(&low, ',').peekable();
            while let Some(layer) = layers.next() {
                let mut colors = usize::from(layers.peek().is_some());
                let readable = css::words_iter(layer).all(|w| {
                    if is_image(w)
                        || is_length(w)
                        || w.split('/').all(|p| PLACES.contains(&p) || is_length(p))
                    {
                        return true;
                    }
                    // One colour, in the last layer.
                    colors += 1;
                    colors == 1 && is_color(w)
                });
                if !readable {
                    return false;
                }
            }
            true
        }
        "color" | "background-color" | "outline-color" => is_color(&low),
        _ if name.starts_with("border-") && name.ends_with("-color") => is_color(&low),
        _ => true,
    }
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

/// Checks that a single CSS function token has a matching `)` and nothing after it.
fn has_strict_parens(v: &str) -> bool {
    let Some(open) = v.find('(') else {
        return !v.contains(')');
    };
    let Some(close) = css::matching_paren(v, open) else {
        return false;
    };
    v[close + 1..].trim().is_empty()
}

fn is_valid_color(w: &str, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let w = w.trim();
    if w.is_empty() {
        return false;
    }
    if let Some(args) = whole_func_ci(w, "light-dark") {
        let parts: Vec<&str> = css::split_top_iter(args, ',').collect();
        return parts.len() == 2
            && is_valid_color(parts[0], depth + 1)
            && is_valid_color(parts[1], depth + 1);
    }
    if !has_strict_parens(w) {
        return false;
    }
    css::color(&w.replace(CURRENT, "#000")).is_some()
}

/// The keywords any property takes.
fn is_wide(lower: &str) -> bool {
    matches!(
        lower,
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

const EDGE_STYLES: [&str; 11] = [
    "none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
    "auto",
];

fn is_edge_width(word: &str) -> bool {
    matches!(word, "thin" | "medium" | "thick")
        || (css::length(word, 14.0, 0.0, REF_VIEWPORT).is_some() && css::color(word).is_none())
}

/// `text` with the words' colour written out. Never longer than before, so
/// mixes in mixes do not grow on their way down the page.
fn with_ink(text: &str, ink: Color32) -> String {
    let [r, g, b, a] = ink.to_srgba_unmultiplied();
    let ink = format!("#{r:02x}{g:02x}{b:02x}{a:02x}");
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in text.to_ascii_lowercase().match_indices(CURRENT) {
        out.push_str(&text[from..at]);
        out.push_str(&ink);
        from = at + CURRENT.len();
    }
    out.push_str(&text[from..]);
    out
}

/// The part of a declaration `name: text` that sets the longhand `prop`.
fn longhand(name: &str, prop: &str, text: &str) -> Option<String> {
    if name == prop {
        return Some(text.to_string());
    }
    let lower = text.to_ascii_lowercase();
    if is_wide(&lower) {
        return Some(lower);
    }
    let side = |sides: &[&str]| {
        let words: Vec<&str> = words(text).collect();
        let i = sides.iter().position(|s| prop.contains(s))?;
        let pick = match (words.len(), i) {
            (0, _) => return None,
            (1, _) => 0,
            (2, _) => i % 2,
            (3, 3) => 1,
            _ => i,
        };
        words.get(pick).map(|w| w.to_string())
    };
    match name {
        "background" => Some(background_part(prop, text)),
        "font" => font_family_part(text),
        "inset" | "margin" | "padding" | "border-color" | "border-width" | "border-style" => {
            side(&SIDES)
        }
        "border-radius" => {
            let words: Vec<&str> = words(text.split('/').next()?).collect();
            let i = ["top-left", "top-right", "bottom-right", "bottom-left"]
                .iter()
                .position(|c| prop.contains(c))?;
            let pick = match (words.len(), i) {
                (0, _) => return None,
                (1, _) => 0,
                (2, _) => i % 2,
                (3, 3) => 1,
                _ => i,
            };
            words.get(pick).map(|w| w.to_string())
        }
        "all" => Some("unset".into()),
        _ => {
            let words = || words(text);
            let is_style = |w: &str| EDGE_STYLES.contains(&w.to_ascii_lowercase().as_str());
            if prop.ends_with("-style") {
                Some(words().find(|w| is_style(w)).unwrap_or("none").into())
            } else if prop.ends_with("-width") {
                Some(
                    words()
                        .find(|w| is_edge_width(w))
                        .unwrap_or("medium")
                        .into(),
                )
            } else {
                Some(
                    words()
                        .find(|w| !is_style(w) && !is_edge_width(w))
                        .unwrap_or("currentcolor")
                        .into(),
                )
            }
        }
    }
}

/// The families of a `font` shorthand: what follows its size.
fn font_family_part(text: &str) -> Option<String> {
    let is_size = |word: &str| {
        let size = word.split('/').next().unwrap_or(word);
        let measured = !size.ends_with(|c: char| c.is_ascii_digit())
            && css::length(size, 14.0, 14.0, REF_VIEWPORT).is_some();
        measured
            || matches!(size, "small" | "medium" | "large" | "smaller" | "larger")
            || size.starts_with("x-")
            || size.starts_with("xx-")
    };
    let size = css::words_iter(text).find(|w| is_size(&w.to_ascii_lowercase()))?;
    let (_, rest) = text.split_once(size)?;
    let rest = match rest.trim_start().strip_prefix('/') {
        Some(height) => height.trim_start().split_once(char::is_whitespace)?.1,
        None => rest,
    };
    let list = rest.trim();
    (!list.is_empty()).then(|| list.to_string())
}

fn is_image(word: &str) -> bool {
    let w = word.trim().to_ascii_lowercase();
    (w.contains("gradient(") || w.starts_with("url(") || w.starts_with("image-set("))
        && has_strict_parens(&w)
}

fn background_part(prop: &str, text: &str) -> String {
    let layers = images(text);
    match prop {
        "background-color" => css::split_top_iter(text, ',')
            .last()
            .and_then(|l| {
                words(l).find(|w| {
                    !is_image(w)
                        && (css::color(w).is_some() || w.eq_ignore_ascii_case("currentcolor"))
                })
            })
            .unwrap_or("transparent")
            .to_string(),
        "background-image" => layers
            .iter()
            .map(|l| words(l).find(|w| is_image(w)).unwrap_or("none"))
            .collect::<Vec<_>>()
            .join(", "),
        "background-size" | "background-position" => layers
            .iter()
            .map(|l| {
                let words: Vec<&str> = words(l)
                    .filter(|w| !is_image(w) && css::color(w).is_none())
                    .collect();
                let flat = words.join(" ");
                let (pos, size) = flat.split_once('/').unwrap_or((flat.as_str(), "auto"));
                let place = |s: &str| {
                    let kept: Vec<&str> = s
                        .split_whitespace()
                        .filter(|w| {
                            matches!(
                                *w,
                                "auto"
                                    | "cover"
                                    | "contain"
                                    | "left"
                                    | "right"
                                    | "top"
                                    | "bottom"
                                    | "center"
                            ) || css::length(w, 14.0, 1.0, REF_VIEWPORT).is_some()
                        })
                        .take(2)
                        .collect();
                    kept.join(" ")
                };
                let found = place(if prop == "background-size" { size } else { pos });
                match (found.is_empty(), prop) {
                    (false, _) => found,
                    (_, "background-size") => "auto".into(),
                    _ => "0% 0%".into(),
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => "initial".into(),
    }
}
