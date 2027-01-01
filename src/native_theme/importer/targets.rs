//! Selector classification and cascade containers for the Native Theme Importer.

use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::luna::dom::{HostOverride, ScrollbarOverlay, Style};
use crate::ui::plugin_slots::css;

use super::looks::Matched;
use super::parse::{MAX_SPELLED_OUT, PropertyDef, Telemetry, words};
use super::typeface::FontFace;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Target {
    Root,
    Container,
    Sidebar,
    SidebarInner,
    Main,
    Footer,
    Topbar,
    TopbarFallback,
    Titlebar,
    Queue,
    Cards,
    CardImage,
    Menu,
    Text,
    Secondary,
    Tertiary,
    ProgressFill,
    PrimaryButton,
    NowPlayingBg,
    NowPlaying,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Pseudo {
    Base,
    Before,
    After,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ScrollbarPart {
    Bar,
    Track,
    Thumb,
    ThumbHover,
}

/// One element's declarations in source order, with `!important` over normal.
#[derive(Clone, Debug, Default)]
pub(super) struct Cascade {
    normal: Map<String, Value>,
    important: Map<String, Value>,
}

impl Cascade {
    pub(super) fn add(&mut self, k: &str, v: &str, important: bool) {
        if k == "background" {
            self.add_background_shorthand(v, important);
            return;
        }
        if k == "background-image" {
            self.insert("background-shorthand", "none", important);
        }
        self.insert(k, v, important);
    }

    fn add_background_shorthand(&mut self, v: &str, important: bool) {
        let trimmed = v.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower == "none" || lower == "transparent" {
            self.insert("background-color", "transparent", important);
            self.insert("background-image", "none", important);
            self.insert("background-shorthand", "none", important);
            return;
        }
        if lower.contains("gradient(") || lower.contains("url(") {
            self.insert("background-image", trimmed, important);
            self.insert("background-shorthand", "none", important);
            for tok in words(trimmed) {
                let tl = tok.to_ascii_lowercase();
                if tl.contains("gradient(") || tl.contains("url(") {
                    continue;
                }
                if css::color(tok).is_some() || tl.starts_with("var(") {
                    self.insert("background-color", tok, important);
                    break;
                }
            }
        } else if lower.contains("var(") {
            // Preserve the raw shorthand so a subsequent `background-color`
            // declaration cannot clobber a `var(--gradient)` image layer.
            self.insert("background-shorthand", trimmed, important);
            self.insert("background-color", trimmed, important);
        } else {
            self.insert("background-color", trimmed, important);
            self.insert("background-image", "none", important);
            self.insert("background-shorthand", "none", important);
        }
    }

    fn insert(&mut self, k: &str, v: &str, important: bool) {
        let map = if important {
            &mut self.important
        } else {
            &mut self.normal
        };
        map.insert(k.to_string(), json!(v));
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.important
            .get(key)
            .or_else(|| self.normal.get(key))
            .and_then(Value::as_str)
    }

    pub(super) fn get_important(&self, key: &str) -> Option<&str> {
        self.important.get(key).and_then(Value::as_str)
    }

    pub(super) fn vars(&self) -> impl Iterator<Item = (&String, &str)> {
        self.normal
            .iter()
            .chain(self.important.iter())
            .filter_map(|(k, v)| {
                if k.starts_with("--") {
                    Some((k, v.as_str()?))
                } else {
                    None
                }
            })
    }

    pub(super) fn style(&self) -> Style {
        let mut merged = self.normal.clone();
        merged.extend(self.important.clone());
        merged.retain(|k, _| !k.starts_with("--") && k != "background-shorthand");
        serde_json::from_value(Value::Object(merged)).unwrap_or_default()
    }

    /// Takes what `low` declares and this one does not.
    pub(super) fn fill_from(&mut self, low: &Self) {
        let own = |k: &str| self.normal.contains_key(k) || self.important.contains_key(k);
        let missing: Vec<(String, Value)> = low
            .normal
            .iter()
            .chain(low.important.iter())
            .filter(|(k, _)| !own(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.normal.extend(missing);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.normal.is_empty() && self.important.is_empty()
    }
}

/// Resolved stylesheet parse result for one color scheme (`light` = false or true).
#[derive(Clone, Debug, Default)]
pub(super) struct ParsedPass {
    pub font_faces: Vec<FontFace>,
    /// The `font-family` values of the page's own parts, in lower case.
    pub used_fonts: Vec<String>,
    pub styled: bool,
    pub has_color_scheme_media: bool,
    pub has_light_dark: bool,
    pub telemetry: Telemetry,
    pub properties: BTreeMap<String, PropertyDef>,
    /// Animated custom properties observed inside `@keyframes`: `(min, max, is_pct)`.
    pub animated_vars: BTreeMap<String, (f32, f32, bool)>,
    pub targets: BTreeMap<(Target, Pseudo), Cascade>,
    pub scrollbar_bar: Cascade,
    pub scrollbar_track: Cascade,
    pub scrollbar_thumb: Cascade,
    pub scrollbar_thumb_hover: Cascade,
    pub scrollbar_width: Option<String>,
    pub scrollbar_color: Option<String>,
    pub main_scrollbar_width: Option<String>,
    pub main_scrollbar_color: Option<String>,
    /// The rules that reach the parts of TIDAL's page a look is read from.
    pub matched: Rc<Matched>,
    /// The surfaces of the regions the theme's rules reach.
    pub surfaces: super::parts::Surfaces,
}

impl ParsedPass {
    pub(super) fn get(&self, target: Target, pseudo: Pseudo) -> Option<&Cascade> {
        self.targets.get(&(target, pseudo))
    }

    pub(super) fn host_override(&self, target: Target) -> Option<HostOverride> {
        let base = self.get(target, Pseudo::Base);
        let before = self.get(target, Pseudo::Before);
        let after = self.get(target, Pseudo::After);
        if base.is_none() && before.is_none() && after.is_none() {
            return None;
        }
        Some(HostOverride {
            style: base.map(Cascade::style).unwrap_or_default(),
            before: before.map(Cascade::style),
            after: after.map(Cascade::style),
            ..HostOverride::default()
        })
    }

    pub(super) fn scrollbar_overlay(&self) -> Option<ScrollbarOverlay> {
        let width = self
            .main_scrollbar_width
            .clone()
            .or_else(|| self.scrollbar_width.clone());
        let color = self
            .main_scrollbar_color
            .clone()
            .or_else(|| self.scrollbar_color.clone());
        let has_any = width.is_some()
            || color.is_some()
            || !self.scrollbar_bar.is_empty()
            || !self.scrollbar_track.is_empty()
            || !self.scrollbar_thumb.is_empty()
            || !self.scrollbar_thumb_hover.is_empty();
        if !has_any {
            return None;
        }
        Some(ScrollbarOverlay {
            width,
            color,
            bar: (!self.scrollbar_bar.is_empty()).then(|| self.scrollbar_bar.style()),
            track: (!self.scrollbar_track.is_empty()).then(|| self.scrollbar_track.style()),
            thumb: (!self.scrollbar_thumb.is_empty()).then(|| self.scrollbar_thumb.style()),
            thumb_hover: (!self.scrollbar_thumb_hover.is_empty())
                .then(|| self.scrollbar_thumb_hover.style()),
        })
    }
}

pub(super) fn classify_scrollbar(selector: &str) -> Option<ScrollbarPart> {
    let s = selector.trim().to_ascii_lowercase();
    if s.contains("webkit-scrollbar-thumb") {
        return Some(if s.contains(":hover") {
            ScrollbarPart::ThumbHover
        } else {
            ScrollbarPart::Thumb
        });
    }
    if s.contains("webkit-scrollbar-track") {
        return Some(ScrollbarPart::Track);
    }
    if s.contains("webkit-scrollbar") && !s.contains("webkit-scrollbar-") {
        return Some(ScrollbarPart::Bar);
    }
    None
}

/// What a selector's name says it is for. `spelled_out` counts the text its
/// `:is()` lists come to.
pub(super) fn classify_targets(selector: &str, spelled_out: &mut usize) -> Vec<(Target, Pseudo)> {
    const MAX_UNWRAP_STEPS: usize = 512;
    let mut out = Vec::new();
    let mut stack = Vec::new();
    classify_one(
        selector.trim().to_ascii_lowercase().as_str(),
        spelled_out,
        &mut stack,
        &mut out,
    );
    let mut steps = 0usize;
    while let Some(next) = stack.pop() {
        steps += 1;
        if steps > MAX_UNWRAP_STEPS {
            break;
        }
        classify_one(&next, spelled_out, &mut stack, &mut out);
    }
    out
}

fn classify_one(
    selector: &str,
    spelled_out: &mut usize,
    stack: &mut Vec<String>,
    out: &mut Vec<(Target, Pseudo)>,
) {
    let s = selector.trim();
    if s.is_empty()
        || css::too_deep(s)
        || s.contains(":hover")
        || s.contains(":active")
        || s.contains(":focus")
        || s.contains(":disabled")
    {
        return;
    }
    let last_raw = last_compound(s);
    let (last, pseudo) = strip_pseudo(last_raw);
    if last.contains("::") || is_transient_state_selector(s) {
        return;
    }
    // Unwrap functional `:is(...)` / `:where(...)` at the tail compound so
    // descendant selectors inside (e.g. `:is(._player_8c80ae6 button)`) resolve
    // to their real rightmost element instead of matching the container.
    if unwrap_functional_tail(last, pseudo, spelled_out, stack) {
        return;
    }
    let has_id = |id: &str| {
        last.match_indices(id).any(|(i, _)| {
            !last[i + id.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    };

    let mut push = |target: Target, p: Pseudo| {
        let hit = (target, p);
        if !out.contains(&hit) {
            out.push(hit);
        }
    };
    let bare_universal = last == "*" && !s.contains([' ', '>', '+', '~']);
    if matches!(last, ":root" | "html" | "body" | "#wimp" | ":root:root")
        || bare_universal
        || last.starts_with(":root")
        || has_id("#wimp")
    {
        push(Target::Root, pseudo);
    }
    if last.contains("_maincontainer") || last.contains("maincontainer") {
        push(Target::Container, pseudo);
    }
    if has_id("#sidebar")
        || last.contains("[id=\"sidebar\"]")
        || last.contains("[id=sidebar]")
        || last.contains("_sidebarwrapper")
        || last.contains("main-layout-sidebar-wrapper")
        || last.contains("_newsidebar")
        || last == ".sidebar"
        || last.contains("data-test=\"sidebar\"")
        || last.contains("data-test=\"left-sidebar\"")
    {
        push(Target::Sidebar, pseudo);
    } else if last.contains("_sidebar_") || last.contains("navigation sidebar") {
        push(Target::SidebarInner, pseudo);
    }
    if !last.contains("maincontainer")
        && (has_id("#main")
            || last.contains("[id^=\"main\"]")
            || last.contains("[id^=main]")
            || last.contains("._main_")
            || last.contains("[class^=\"_main")
            || last.contains("[class*=\"_main_")
            || last.contains("data-test=\"main\"]")
            || last == "main")
    {
        push(Target::Main, pseudo);
    }
    if !last.contains("button")
        && (has_id("#footerplayer")
            || last.contains("footer-player")
            || last.contains("bottom-player")
            || last.contains("_player_")
            || last.contains(".player--"))
    {
        push(Target::Footer, pseudo);
    }
    if (last.contains("_bar_5b9ac59")
        || last.contains("[class^=\"_bar_\"]")
        || last.contains("[class*=\"_bar_\"]")
        || last.contains("[class^=\"_bar\"]"))
        && !last.contains("progressbar")
        && !last.contains("smallheader")
        && !last.contains("scrollbar")
    {
        push(Target::Titlebar, pseudo);
    }
    let content_header = s.contains("_contentarea_")
        && (last.contains("[class^=\"_header_\"]")
            || last.contains("[class*=\"_header_\"]")
            || last.contains("._header_"));
    if has_id("#mainheader")
        || last.contains("main-layout-header")
        || last.contains("_header_3fe665f")
        || last.contains("data-test=\"top-bar\"")
        || content_header
    {
        push(Target::Topbar, pseudo);
    } else if last.contains("smallheader") && !last.contains("button") {
        push(Target::TopbarFallback, pseudo);
    }
    if !last.contains("button")
        && (has_id("#playqueuesidebar")
            || last.contains("playqueuesidebar")
            || last.contains("playqueuewrapper")
            || last.contains("_container_b3e8f28")
            || has_id("#feedsidebar")
            || last.contains("feed-sidebar")
            || last.contains("play-queue"))
    {
        push(Target::Queue, pseudo);
    }
    let card_excluded = s.contains("#nowplaying")
        || s.contains("nowplaying")
        || last.contains("_card_81a423e")
        || last.contains("_card_2b91b88")
        || last.contains("footcard")
        || last.contains("cardcontainer");
    if !card_excluded
        && (last.contains("_card_")
            || last.contains("_mediacard_")
            || last.contains("_playlistcard_")
            || last.contains("_shortcutitem_")
            || last.contains("data-test=\"card\"")
            || last.contains("data-test=\"grid-item\"")
            || last.contains("[class*=\"card\"")
            || last.contains(".neptune-card"))
    {
        push(Target::Cards, pseudo);
    } else if pseudo == Pseudo::Base
        && !card_excluded
        && (last == "img" || last.contains("image-container") || last.contains("_imagecontainer_"))
    {
        push(Target::CardImage, Pseudo::Base);
    }
    let menu_excluded = last.contains("contextmenubutton")
        || last.contains("button")
        || last.contains("item")
        || last.contains("icon")
        || last.contains("bar")
        || last.contains("overlay")
        || last.contains("backdrop")
        || last.contains("scrim");
    if !menu_excluded
        && (last.contains("_contextmenu")
            || last.contains("contextmenu")
            || last.contains("_submenu")
            || last.contains("_dialog_")
            || last.contains("dropdown")
            || last.contains("modal")
            || last.contains("[class*=\"menu\"]")
            || last.contains("[role=\"menu\"]")
            || last.contains("query-suggestions")
            || last.contains("recent-searches-container")
            || matches!(last, ".modal" | ".dialog" | ".popover"))
    {
        push(Target::Menu, pseudo);
    }
    if last.contains("_background_42cea4e")
        || last.contains("now-playing-background-container")
        || last.contains("now-playing-background-image")
        || (s.contains("#nowplaying") && last.contains("_background"))
    {
        push(Target::NowPlayingBg, pseudo);
    } else if has_id("#nowplaying") || last.contains("now-playing-black-bg") {
        push(Target::NowPlaying, pseudo);
    }
    if pseudo == Pseudo::Base {
        let is_sec = last.contains("textsecondary")
            || last.contains("secondarytext")
            || last.contains("subtitle");
        let is_ter = last.contains("texttertiary");
        if last.contains("textdefault")
            || (last.contains("wave-text-body-medium") && !is_sec && !is_ter)
        {
            push(Target::Text, Pseudo::Base);
        }
        if is_sec {
            push(Target::Secondary, Pseudo::Base);
        }
        if is_ter {
            push(Target::Tertiary, Pseudo::Base);
        }
        if last.contains("_indicator_")
            || last.contains("_nativerangecontainer")
            || last.contains("progressfill")
            || last.contains("progressbarwrapper")
            || last.contains("progress-indicator")
            || (last.contains("[class*=\"indicator\"") && !last.contains("loading"))
        {
            push(Target::ProgressFill, Pseudo::Base);
        } else if (last.contains("_marketbutton_") && last.contains("_primary_"))
            || (last.contains("_button_") && last.contains("_primary_"))
        {
            push(Target::PrimaryButton, Pseudo::Base);
        }
    }
}

fn unwrap_functional_tail(
    last: &str,
    outer_pseudo: Pseudo,
    spelled_out: &mut usize,
    stack: &mut Vec<String>,
) -> bool {
    let Some(idx) = last.find(":is(").or_else(|| last.find(":where(")) else {
        return false;
    };
    let Some(open) = last[idx..].find('(').map(|o| o + idx) else {
        return false;
    };
    let Some(close) = css::matching_paren(last, open) else {
        return false;
    };
    let inner = &last[open + 1..close];
    let prefix = last[..idx].trim();
    let suffix = last[close + 1..].trim();
    let mut branches = Vec::new();
    for branch in css::split_top_iter(inner, ',') {
        let b = branch.trim();
        if b.is_empty() {
            continue;
        }
        let mut combined = String::with_capacity(prefix.len() + b.len() + suffix.len() + 8);
        if !prefix.is_empty() {
            combined.push_str(prefix);
        }
        combined.push_str(b);
        if !suffix.is_empty() {
            combined.push_str(suffix);
        }
        match outer_pseudo {
            Pseudo::Before if !combined.ends_with(":before") => combined.push_str("::before"),
            Pseudo::After if !combined.ends_with(":after") => combined.push_str("::after"),
            _ => {}
        }
        *spelled_out += combined.len();
        if *spelled_out > MAX_SPELLED_OUT {
            break;
        }
        branches.push(combined);
    }
    stack.extend(branches.into_iter().rev());
    true
}

fn last_compound(selector: &str) -> &str {
    let mut depth = 0usize;
    let mut cut = 0usize;
    for (i, c) in selector.char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ' ' | '>' | '+' | '~' if depth == 0 => cut = i + 1,
            _ => {}
        }
    }
    selector[cut..].trim()
}

fn strip_pseudo(compound: &str) -> (&str, Pseudo) {
    for (suffix, kind) in [
        ("::before", Pseudo::Before),
        (":before", Pseudo::Before),
        ("::after", Pseudo::After),
        (":after", Pseudo::After),
    ] {
        if let Some(base) = compound.strip_suffix(suffix) {
            return (base.trim(), kind);
        }
    }
    (compound, Pseudo::Base)
}

fn is_transient_state_selector(selector: &str) -> bool {
    const STATE_MARKERS: &[&str] = &[
        "nowplayingvisible",
        "_selected_",
        "_hover_",
        "_active_",
        "tablerowselected",
        "selectgroup",
        "aria-selected",
        "aria-checked=\"true\"",
        "_showheader_",
        "_scrolled_",
        "_isplaying_",
        "data-test-is-playing",
        "_isdragging_",
        "_dragging_",
        "buttonactive",
        "panelwrapperactive",
    ];
    STATE_MARKERS.iter().any(|m| selector.contains(m))
}
