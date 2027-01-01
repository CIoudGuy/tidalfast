//! Unified top navigation bar, redesigned `Store` tab (`All`, `New`,
//! `Stores (N)`), redesigned `Themes` tab (`Built-in`,
//! `My Themes`, `Community (N)` with cross-group search and floating hover
//! actions), and standalone Native Themes view. Child module of `plugins.rs`.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui,
    UiBuilder, pos2, vec2,
};

use super::*;
use crate::luna::author::{self, AuthorId};
use crate::luna::themes;
use crate::native_theme::{
    CompatBadge, NativeTheme, NativeThemeStore, PlayerBarStyle, SidebarStyle, presets,
};
use crate::plugins::store_index::{self, CatalogTheme, Dated, Index, PluginDates};

/// How a list is ordered ("popular" only where a signal exists).
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub(super) enum Sort {
    #[default]
    Popular,
    Updated,
    Name,
}

/// Active sub-view on the Store tab.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub(super) enum StoreSubTab {
    #[default]
    All,
    New,
    Stores,
}

/// Active sub-view on the Themes tab.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub(super) enum ThemesSubTab {
    #[default]
    BuiltIn,
    MyThemes,
    Community,
}

/// Style vibe filter pills on the Themes tab.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub(super) enum ThemeStyleFilter {
    #[default]
    All,
    Dark,
    Light,
    Glass,
    Floating,
}

/// Visual tone for Store / Creator action buttons (calm tonal Install,
/// muted Installed pill with settings gear, or subtle accent Update).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ActionTone {
    Install,
    Installed,
    Accent,
}

/// Precomputed per-card metadata for the Plugin Store so visible cards do zero
/// HTML stripping, URL parsing, or compatibility lookups per frame.
pub(super) struct StoreCardMeta {
    name: String,
    display_name: String,
    desc: String,
    author_ref: AuthorRef,
    repo_link: Option<String>,
    compat: Option<crate::luna::CompatNote>,
}

/// Which plugins the store tab shows, as `(store, plugin)` positions into
/// the snapshot; worked out again only when its inputs change.
#[derive(Default)]
pub(super) struct StoreView {
    pub(super) key: u64,
    pub(super) new: Vec<(usize, usize)>,
    pub(super) all: Vec<(usize, usize)>,
    cards: HashMap<(usize, usize), StoreCardMeta>,
    installed_by_url: HashMap<String, usize>,
    installed_by_name: HashMap<String, usize>,
}

/// Precomputed per-row metadata for an installed TidaLuna theme.
pub(super) struct InstalledRowCache {
    snapshot_idx: Option<usize>,
    url: String,
    id: String,
    name: String,
    author: Option<String>,
    author_ref: AuthorRef,
    repo_link: Option<String>,
    catalog_idx: Option<usize>,
}

/// Precomputed per-card metadata for a catalogue TidaLuna theme.
pub(super) struct CatalogCardCache {
    id: String,
    author_ref: AuthorRef,
    repo_link: Option<String>,
    stars_short: Option<String>,
}

/// Cached Themes tab indices & metadata; rebuilt only when inputs change.
#[derive(Default)]
pub(super) struct ThemesView {
    key: u64,
    installed_by_id: HashMap<String, usize>,
    installed_rows: Vec<InstalledRowCache>,
    sorted_catalog: Vec<usize>,
    catalog_meta: Vec<CatalogCardCache>,
    popular: bool,
}

const PLUGIN_CARD_H: f32 = 152.0;
const PLUGIN_CARD_MIN_W: f32 = 430.0;
const STORE_CARD_H: f32 = 100.0;
const STORE_CARD_MIN_W: f32 = 420.0;
const THEME_CARD_H: f32 = 220.0;
const THEME_CARD_MIN_W: f32 = 285.0;
const THEME_THUMB_H: f32 = 144.0;
const GRID_GAP: f32 = 14.0;

struct Entry<'a> {
    at: (usize, usize),
    plugin: &'a StorePlugin,
    dates: PluginDates,
}

impl Dated for Entry<'_> {
    fn added(&self) -> Option<i64> {
        self.dates.added
    }
    fn updated(&self) -> Option<i64> {
        self.dates.updated
    }
    fn key(&self) -> &str {
        &self.plugin.url
    }
}

impl Dated for CatalogTheme {
    fn added(&self) -> Option<i64> {
        self.added
    }
    fn updated(&self) -> Option<i64> {
        self.updated
    }
    fn key(&self) -> &str {
        &self.url
    }
}

fn store_at(snapshot: &LunaSnapshot, i: usize) -> Option<&StoreInfo> {
    snapshot
        .stores
        .get(i)
        .or_else(|| (i == snapshot.stores.len()).then_some(snapshot.dev_store.as_ref())?)
}

/// The GitHub account a store lives under (lower case).
fn owner_of(store_url: &str) -> Option<String> {
    let rest = store_url.to_ascii_lowercase();
    let rest = rest.split("github.com/").nth(1)?;
    rest.split('/').next().map(str::to_string)
}

/// One entry per plugin across all configured stores.
fn dedupe_entries<'a>(snapshot: &LunaSnapshot, entries: Vec<Entry<'a>>) -> Vec<Entry<'a>> {
    let rank = |e: &Entry<'_>| {
        let installed = snapshot.plugins.iter().any(|i| i.url == e.plugin.url);
        let original = store_at(snapshot, e.at.0)
            .and_then(|s| owner_of(&s.url))
            .zip(e.plugin.author.as_deref())
            .is_some_and(|(owner, author)| author.to_ascii_lowercase().contains(&owner));
        (installed, original, usize::MAX - e.at.0)
    };
    let mut out: Vec<Entry<'a>> = Vec::new();
    let mut by_name: HashMap<String, usize> = Default::default();
    let mut by_url: HashMap<String, usize> = Default::default();
    for e in entries {
        let name = e.plugin.name.as_ref().map(|n| n.to_lowercase());
        let url = crate::luna::plugin_identity(&e.plugin.url);
        let hit = name
            .as_ref()
            .and_then(|n| by_name.get(n))
            .or_else(|| by_url.get(&url))
            .copied();
        let at = match hit {
            Some(at) => {
                if rank(&e) > rank(&out[at]) {
                    out[at] = e;
                }
                at
            }
            None => {
                out.push(e);
                out.len() - 1
            }
        };
        if let Some(n) = name {
            by_name.insert(n, at);
        }
        by_url.insert(url, at);
    }
    out
}

fn plugin_text_matches(p: &StorePlugin, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let display = p.name.as_deref().map(author::format_plugin_display_name);
    [
        Some(p.file.as_str()),
        p.name.as_deref(),
        display.as_deref(),
        p.author.as_deref(),
        p.description.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|s| s.to_lowercase().contains(query))
        || p.tags.iter().any(|t| t.to_lowercase().contains(query))
}

fn name_of(p: &StorePlugin) -> String {
    p.name.clone().unwrap_or_else(|| p.file.clone())
}

type Row<'a> = ((usize, usize), String, PluginDates, &'a str);

fn sort_rows(rows: &mut [Row<'_>], sort: Sort) {
    rows.sort_by(|a, b| {
        let by_name = || a.1.to_lowercase().cmp(&b.1.to_lowercase());
        match sort {
            Sort::Name => by_name(),
            Sort::Updated => b.2.updated.cmp(&a.2.updated).then_with(by_name),
            Sort::Popular => store_index::popularity_order((&a.2, &a.1, a.3), (&b.2, &b.1, b.3)),
        }
    });
}

fn build_store_card_meta(p: &StorePlugin) -> StoreCardMeta {
    let raw_name = name_of(p);
    StoreCardMeta {
        display_name: author::format_plugin_display_name(&raw_name),
        name: raw_name,
        desc: p.description.as_deref().map(strip_html).unwrap_or_default(),
        author_ref: super::author_ref(
            p.author.as_deref(),
            p.author_url.as_deref(),
            p.author_avatar.as_deref(),
            &p.url,
        ),
        repo_link: super::repo_link(&p.url),
        compat: crate::luna::compat_note(&p.url, p.name.as_deref()),
    }
}

fn build_view(
    snapshot: &LunaSnapshot,
    index: &Index,
    query: &str,
    sort: Sort,
    now: i64,
    key: u64,
) -> StoreView {
    let count = snapshot.stores.len() + usize::from(snapshot.dev_store.is_some());
    let mut entries = Vec::new();
    for s in 0..count {
        let Some(store) = store_at(snapshot, s) else {
            continue;
        };
        for (i, p) in store.plugins.iter().enumerate() {
            if plugin_text_matches(p, query) {
                entries.push(Entry {
                    at: (s, i),
                    plugin: p,
                    dates: index.dates(&p.url),
                });
            }
        }
    }
    let entries = dedupe_entries(snapshot, entries);
    let mut cards = HashMap::with_capacity(entries.len());
    for e in &entries {
        cards.insert(e.at, build_store_card_meta(e.plugin));
    }
    let mut installed_by_url = HashMap::with_capacity(snapshot.plugins.len());
    let mut installed_by_name = HashMap::with_capacity(snapshot.plugins.len());
    for (idx, p) in snapshot.plugins.iter().enumerate() {
        installed_by_url.entry(p.url.clone()).or_insert(idx);
        installed_by_name.entry(p.name.clone()).or_insert(idx);
    }
    let mut rows: Vec<_> = entries
        .iter()
        .map(|e| (e.at, name_of(e.plugin), e.dates, e.plugin.url.as_str()))
        .collect();
    sort_rows(&mut rows, sort);
    let new = if query.is_empty() {
        store_index::new_shelf(&entries, now)
            .into_iter()
            .map(|e| e.at)
            .collect()
    } else {
        Vec::new()
    };
    let all: Vec<(usize, usize)> = rows.into_iter().map(|r| r.0).collect();
    StoreView {
        key,
        new,
        all,
        cards,
        installed_by_url,
        installed_by_name,
    }
}

fn themes_view_key(
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    query: &str,
    sort: Sort,
    locale: Locale,
    now: i64,
    added_id: Option<&str>,
) -> u64 {
    let mut h = DefaultHasher::new();
    snapshot.version.hash(&mut h);
    snapshot.themes.len().hash(&mut h);
    Arc::as_ptr(index).hash(&mut h);
    index.fetched_at.hash(&mut h);
    index.loading.hash(&mut h);
    index.themes.len().hash(&mut h);
    index.plugins.len().hash(&mut h);
    query.hash(&mut h);
    sort.hash(&mut h);
    std::mem::discriminant(&locale).hash(&mut h);
    (now / 3600).hash(&mut h);
    added_id.hash(&mut h);
    h.finish()
}

#[allow(clippy::too_many_arguments)]
fn build_themes_view(
    snapshot: &LunaSnapshot,
    index: &Index,
    query: &str,
    sort: Sort,
    locale: Locale,
    added: Option<(&str, &str)>,
    key: u64,
) -> ThemesView {
    let mut catalog_by_id = HashMap::with_capacity(index.themes.len());
    let mut catalog_meta = Vec::with_capacity(index.themes.len());
    let mut popular = false;
    for (i, c) in index.themes.iter().enumerate() {
        let id = themes::identity(&c.url);
        catalog_by_id.entry(id.clone()).or_insert(i);
        if c.stars > 0 {
            popular = true;
        }
        let stars_short = (c.stars > 0).then(|| count_text(locale, u64::from(c.stars)));
        catalog_meta.push(CatalogCardCache {
            id,
            author_ref: super::author_ref(
                Some(c.author.as_str()).filter(|a| !a.is_empty()),
                c.author_url.as_deref(),
                c.author_avatar.as_deref(),
                &c.url,
            ),
            repo_link: super::repo_link(&c.url),
            stars_short,
        });
    }

    let mut installed_by_id = HashMap::with_capacity(snapshot.themes.len() + 1);
    let mut installed_rows = Vec::with_capacity(snapshot.themes.len() + 1);
    for (idx, th) in snapshot.themes.iter().enumerate() {
        let id = themes::identity(&th.url);
        if installed_by_id.contains_key(&id) {
            continue;
        }
        installed_by_id.insert(id.clone(), idx);
        let catalog_idx = catalog_by_id.get(&id).copied();
        let listed = catalog_idx.and_then(|i| index.themes.get(i));
        let (from_url, owner) = themes::name_from_url(&th.url);
        let name = th
            .name
            .clone()
            .or_else(|| listed.map(|c| c.name.clone()))
            .unwrap_or(from_url);
        let author = th
            .author
            .clone()
            .or_else(|| listed.map(|c| c.author.clone()))
            .or(owner);
        let (a_url, a_avatar) = match (&th.author, listed) {
            (None, Some(c)) => (c.author_url.as_deref(), c.author_avatar.as_deref()),
            _ => (th.author_url.as_deref(), th.author_avatar.as_deref()),
        };
        let author_ref = super::author_ref(author.as_deref(), a_url, a_avatar, &th.url);
        installed_rows.push(InstalledRowCache {
            snapshot_idx: Some(idx),
            url: th.url.clone(),
            id,
            name,
            author,
            author_ref,
            repo_link: super::repo_link(&th.url),
            catalog_idx,
        });
    }
    if let Some((added_id, added_url)) = added
        && !installed_by_id.contains_key(added_id)
    {
        let catalog_idx = catalog_by_id.get(added_id).copied();
        let listed = catalog_idx.and_then(|i| index.themes.get(i));
        let (from_url, owner) = themes::name_from_url(added_url);
        let name = listed.map(|c| c.name.clone()).unwrap_or(from_url);
        let author = listed.map(|c| c.author.clone()).or(owner);
        let author_ref = super::author_ref(
            author.as_deref(),
            listed.and_then(|c| c.author_url.as_deref()),
            listed.and_then(|c| c.author_avatar.as_deref()),
            added_url,
        );
        installed_rows.push(InstalledRowCache {
            snapshot_idx: None,
            url: added_url.to_string(),
            id: added_id.to_string(),
            name,
            author,
            author_ref,
            repo_link: super::repo_link(added_url),
            catalog_idx,
        });
    }
    installed_rows.sort_by(|a, b| a.url.cmp(&b.url));

    let mut sorted_catalog: Vec<usize> = index
        .themes
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            query.is_empty()
                || [&c.name, &c.author, &c.description]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query))
        })
        .map(|(i, _)| i)
        .collect();
    sorted_catalog.sort_by(|&ai, &bi| {
        let (a, b) = (&index.themes[ai], &index.themes[bi]);
        let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        match sort {
            Sort::Name => by_name(),
            Sort::Updated => b.updated.cmp(&a.updated).then_with(by_name),
            Sort::Popular => b
                .stars
                .cmp(&a.stars)
                .then(b.updated.cmp(&a.updated))
                .then_with(by_name),
        }
    });

    ThemesView {
        key,
        installed_by_id,
        installed_rows,
        sorted_catalog,
        catalog_meta,
        popular,
    }
}

#[cfg(test)]
pub(super) fn view_for_tests(
    snapshot: &LunaSnapshot,
    index: &Index,
    query: &str,
    sort: Sort,
    now: i64,
) -> StoreView {
    build_view(snapshot, index, query, sort, now, 0)
}

fn view_key(snapshot: &LunaSnapshot, index: &Arc<Index>, query: &str, sort: Sort, now: i64) -> u64 {
    let mut h = DefaultHasher::new();
    snapshot.version.hash(&mut h);
    Arc::as_ptr(index).hash(&mut h);
    index.fetched_at.hash(&mut h);
    index.loading.hash(&mut h);
    index.themes.len().hash(&mut h);
    index.plugins.len().hash(&mut h);
    query.hash(&mut h);
    sort.hash(&mut h);
    (now / 3600).hash(&mut h);
    h.finish()
}

// ------------------------------------------------------------ small pieces

/// Compact relative age (`just now`, `5m ago`, `4h ago`, `3d ago`, `2w ago`,
/// `4mo ago`, `1y ago`). Returns `None` for missing or far-future timestamps.
pub(super) fn compact_age(now: i64, then: i64) -> Option<String> {
    if then <= 0 || then > now + 86_400 {
        return None;
    }
    let secs = (now - then).max(0);
    if secs < 60 {
        Some("just now".into())
    } else if secs < 3_600 {
        Some(format!("{}m ago", secs / 60))
    } else if secs < 86_400 {
        Some(format!("{}h ago", secs / 3_600))
    } else {
        let days = secs / 86_400;
        match days {
            1..=13 => Some(format!("{days}d ago")),
            14..=59 => Some(format!("{}w ago", days / 7)),
            60..=364 => Some(format!("{}mo ago", days / 30)),
            _ => Some(format!("{}y ago", days / 365)),
        }
    }
}

/// Howard Hinnant's civil-from-days algorithm converting Unix days since
/// 1970-01-01 into `(year, month 1..=12, day 1..=31)`.
pub(super) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Exact calendar date tooltip for an update timestamp (`Updated Dec 25, 2026 (2d ago)`).
pub(super) fn exact_date_tooltip(now: i64, then: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d) = civil_from_days(then.div_euclid(86_400));
    let mon = MONTHS
        .get(m.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Jan");
    match compact_age(now, then) {
        Some(age) => format!("Updated {mon} {d}, {y} ({age})"),
        None => format!("Updated {mon} {d}, {y}"),
    }
}

/// App appearance polarity for theme previews: uses the user's app appearance
/// (`ctx.theme()`) whenever a custom/native theme is active so activating a
/// Light theme never flips Dark/Adaptive/Built-in thumbnails to Light.
pub(super) fn preview_dark_ctx(ctx: &egui::Context, palette: &Palette) -> bool {
    if palette.themed || crate::native_theme::is_active() {
        ctx.theme() == egui::Theme::Dark
    } else {
        palette.dark
    }
}

pub(super) fn preview_dark(ui: &Ui, palette: &Palette) -> bool {
    preview_dark_ctx(ui.ctx(), palette)
}

/// "Updated 3 days ago".
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn age_label(locale: Locale, now: i64, then: i64) -> String {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let days = ((now - then) / 86400).max(0);
    match days {
        0 => t("Updated today"),
        1 => t("Updated yesterday"),
        2..=13 => t("Updated {n} days ago").replace("{n}", &days.to_string()),
        14..=59 => t("Updated {n} weeks ago").replace("{n}", &(days / 7).to_string()),
        60..=729 => t("Updated {n} months ago").replace("{n}", &(days / 30).to_string()),
        _ => t("Updated {n} years ago").replace("{n}", &(days / 365).to_string()),
    }
}

/// `12.4K`, with the decimal mark the language uses.
pub(super) fn count_text(locale: Locale, n: u64) -> String {
    let text = crate::util::format_compact_count(n);
    if matches!(
        locale,
        Locale::English | Locale::Japanese | Locale::ChineseSimplified | Locale::ChineseTraditional
    ) {
        text
    } else {
        text.replace('.', ",")
    }
}

/// "1.2K stars"; nothing when there are none.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn stars_label(locale: Locale, n: u64) -> Option<String> {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    (n > 0).then(|| {
        if n == 1 {
            t("{count} star")
        } else {
            t("{count} stars")
        }
        .replace("{count}", &count_text(locale, n))
    })
}

/// Compact host/path label for a store URL (`github.com/owner/repo`), stripping
/// scheme and `/store.json` clutter while keeping the full URL on hover.
pub(super) fn short_url_label(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix("https://")
        .or_else(|| raw.trim().strip_prefix("http://"))
        .unwrap_or(raw.trim());
    let clean = trimmed
        .strip_suffix("/store.json")
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    clean.to_string()
}

fn section_head(ui: &mut Ui, palette: &Palette, title: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        theme::text(ui, title, theme::semibold(15.0), palette.text);
        if let Some(n) = count {
            theme::text(ui, n.to_string(), theme::medium(12.5), palette.dim);
        }
    });
    ui.add_space(10.0);
}

/// Helper: returns whether a `NativeTheme` matches the active style filter.
pub(super) fn matches_native_style(theme: &NativeTheme, filter: ThemeStyleFilter) -> bool {
    if filter == ThemeStyleFilter::All {
        return true;
    }
    let has_glass_v = |v: &crate::native_theme::ThemeVariant| {
        let r = &v.regions;
        [
            r.sidebar,
            r.player_bar,
            r.topbar,
            r.queue,
            r.cards,
            r.titlebar,
            r.menu,
        ]
        .iter()
        .any(|g| g.blur_px > 0.25 || (g.fill.is_some() && g.opacity < 0.96))
    };
    let has_float_v = |v: &crate::native_theme::ThemeVariant| {
        matches!(v.player_bar, PlayerBarStyle::Floating { .. })
            || matches!(v.sidebar, SidebarStyle::Floating { .. })
    };
    match filter {
        ThemeStyleFilter::All => true,
        ThemeStyleFilter::Dark => theme.dark.is_some(),
        ThemeStyleFilter::Light => theme.light.is_some(),
        ThemeStyleFilter::Glass => {
            theme.dark.as_ref().is_some_and(has_glass_v)
                || theme.light.as_ref().is_some_and(has_glass_v)
        }
        ThemeStyleFilter::Floating => {
            theme.dark.as_ref().is_some_and(has_float_v)
                || theme.light.as_ref().is_some_and(has_float_v)
        }
    }
}

/// Helper: returns whether a previewed community/installed CSS theme matches
/// the active style filter.
pub(super) fn matches_preview_style(
    previews: Option<&crate::ui::theme_preview::Previews>,
    dark_hint: bool,
    filter: ThemeStyleFilter,
) -> bool {
    match filter {
        ThemeStyleFilter::All => true,
        ThemeStyleFilter::Dark => match previews {
            Some(p) => {
                if p[0].styled || p[1].styled {
                    (p[0].styled && p[0].dark) || (p[1].styled && p[1].dark)
                } else {
                    p[0].dark || dark_hint
                }
            }
            None => dark_hint,
        },
        ThemeStyleFilter::Light => match previews {
            Some(p) => {
                if p[0].styled || p[1].styled {
                    (p[1].styled && !p[1].dark) || (p[0].styled && !p[0].dark)
                } else {
                    !p[0].dark || !p[1].dark || !dark_hint
                }
            }
            None => !dark_hint,
        },
        ThemeStyleFilter::Glass => previews.is_some_and(|p| p[0].has_glass || p[1].has_glass),
        ThemeStyleFilter::Floating => previews.is_some_and(|p| {
            p[0].bar_float.is_some()
                || p[0].side_float.is_some()
                || p[1].bar_float.is_some()
                || p[1].side_float.is_some()
        }),
    }
}

/// Extracts a representative `[window, surface, accent]` swatch triple for a
/// built-in or custom `NativeTheme` without rasterizing a preview.
fn native_swatches(theme: &NativeTheme, app_dark: bool) -> [Color32; 3] {
    let base = if app_dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    let variant = if app_dark {
        theme.dark.as_ref().or(theme.light.as_ref())
    } else {
        theme.light.as_ref().or(theme.dark.as_ref())
    };
    let Some(v) = variant else {
        return [base.window, base.surface, base.accent];
    };
    let win = v.palette.window.unwrap_or(base.window);
    let surf = v
        .palette
        .surface
        .or(v.palette.sidebar)
        .or(v.palette.panel)
        .or(v.regions.sidebar.fill)
        .unwrap_or(base.surface);
    let acc = v
        .palette
        .accent
        .or(v.palette.playing_lossless)
        .unwrap_or(base.accent);
    [win, surf, acc]
}

/// Selects the right preview slot for `app_dark`, automatically falling back
/// to the opposite slot when a single-mode theme (`Tidal Light`, adaptive
/// Cotton Candy) is only styled in the other polarity.
fn pick_preview_slot(
    previews: &crate::ui::theme_preview::Previews,
    app_dark: bool,
) -> &crate::ui::theme_preview::ThemePreview {
    let idx = usize::from(!app_dark);
    if !previews[idx].styled && previews[1 - idx].styled {
        &previews[1 - idx]
    } else {
        &previews[idx]
    }
}

/// Paints a crisp 3-dot color palette swatch strip right-aligned at `(right_x, cy)`.
fn paint_theme_swatches(ui: &Ui, palette: &Palette, right_x: f32, cy: f32, colors: [Color32; 3]) {
    let r = 4.0;
    let gap = 3.0;
    let step = r * 2.0 + gap;
    let ring = if palette.dark {
        Color32::from_white_alpha(52)
    } else {
        Color32::from_black_alpha(44)
    };
    for (i, col) in colors.into_iter().rev().enumerate() {
        let cx = right_x - r - i as f32 * step;
        let opaque = Color32::from_rgb(col.r(), col.g(), col.b());
        ui.painter().circle_filled(pos2(cx, cy), r, opaque);
        ui.painter()
            .circle_stroke(pos2(cx, cy), r, Stroke::new(1.0, ring));
    }
}

const SWATCH_STRIP_W: f32 = 34.0;

fn style_filter_items() -> Vec<(ThemeStyleFilter, String, Option<usize>)> {
    vec![
        (ThemeStyleFilter::All, "All".into(), None),
        (ThemeStyleFilter::Dark, "Dark".into(), None),
        (ThemeStyleFilter::Light, "Light".into(), None),
        (ThemeStyleFilter::Glass, "Glass".into(), None),
        (ThemeStyleFilter::Floating, "Floating".into(), None),
    ]
}

/// Lays `count` cells out in a grid of `1..=max_cols` columns, `row_h` high,
/// drawing only visible rows.
pub(super) fn grid_cols(
    ui: &mut Ui,
    count: usize,
    min_w: f32,
    max_cols: usize,
    row_h: f32,
    mut cell: impl FnMut(&mut Ui, usize, Rect),
) -> Option<(f32, f32)> {
    if count == 0 {
        return None;
    }
    let avail = ui.available_width();
    let cols = (((avail + GRID_GAP) / (min_w + GRID_GAP)).floor() as usize).clamp(1, max_cols);
    let w = (avail - GRID_GAP * (cols as f32 - 1.0)) / cols as f32;
    let rows = count.div_ceil(cols);
    let total = rows as f32 * row_h + (rows as f32 - 1.0) * GRID_GAP;
    let (area, _) = ui.allocate_exact_size(vec2(avail, total), Sense::hover());
    let clip = ui.clip_rect();
    for r in 0..rows {
        let top = area.top() + r as f32 * (row_h + GRID_GAP);
        if top + row_h < clip.top() - 8.0 || top > clip.bottom() + 8.0 {
            continue;
        }
        for c in 0..cols {
            let i = r * cols + c;
            if i >= count {
                break;
            }
            let left = area.left() + c as f32 * (w + GRID_GAP);
            cell(ui, i, Rect::from_min_size(pos2(left, top), vec2(w, row_h)));
        }
    }
    Some((area.top(), area.bottom()))
}

/// Card corner radius honoring active `NativeTheme` card corners.
pub(super) fn card_corner_radius() -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(12), |nt| {
        CornerRadius::same(nt.corners.card.clamp(0.0, 24.0).round() as u8)
    })
}

/// Paints a Theme / Store / Plugin card container honoring active
/// `NativeTheme` `Cards` glass/fill, outline and `nt.corners.card`.
pub(super) fn paint_card_box(
    ui: &Ui,
    palette: &Palette,
    rect: Rect,
    hovered: bool,
    active: bool,
    error: bool,
) -> Color32 {
    let radius = card_corner_radius();
    let fill = if hovered {
        palette.surface_hover
    } else {
        palette.surface
    };
    if let Some(nt) = crate::native_theme::active() {
        let cards = crate::native_theme::RegionKind::Cards;
        let painted = crate::native_theme::paint::paint_region(
            ui,
            rect,
            radius,
            cards,
            &nt.regions.page_cards,
            nt.edge_of(cards),
        );
        if !painted {
            ui.painter().rect_filled(rect, radius, fill);
            nt.edge_of(cards).paint(ui.painter(), rect, radius);
        } else if hovered {
            ui.painter()
                .rect_filled(rect, radius, palette.surface_hover.gamma_multiply(0.35));
        }
    } else {
        ui.painter().rect_filled(rect, radius, fill);
        let subtle = Stroke::new(1.0, palette.hairline());
        ui.painter()
            .rect_stroke(rect, radius, subtle, egui::StrokeKind::Inside);
    }
    if error {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, palette.danger.gamma_multiply(0.85)),
            egui::StrokeKind::Inside,
        );
    } else if active {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, palette.text.gamma_multiply(0.65)),
            egui::StrokeKind::Inside,
        );
    }
    fill
}

/// Kept for unit tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn fact_lines(facts: &[String], fits: impl Fn(&str) -> bool) -> Vec<String> {
    let joined = facts.join("  ·  ");
    if facts.len() < 2 || fits(&joined) {
        vec![joined]
    } else {
        facts.to_vec()
    }
}

fn full_on_hover(ui: &Ui, galley: &egui::Galley, rect: Rect, id: egui::Id, full: &str) {
    if galley.elided {
        ui.interact(rect, id, Sense::hover()).on_hover_text(full);
    }
}

pub(super) fn line(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    widgets::ellipsized(ui, text, font, color, width.max(20.0), 1)
}

/// Subtle warning dot/icon beside a title when a plugin has a compat note.
pub(super) fn paint_compat_dot(
    ui: &Ui,
    palette: &Palette,
    locale: Locale,
    center: egui::Pos2,
    note: crate::luna::CompatNote,
    id: egui::Id,
) {
    let color = match note.level {
        crate::luna::Compat::NotSupported => palette.danger,
        crate::luna::Compat::PartlySupported => palette.warning,
        crate::luna::Compat::NeedsPermission => super::ui_accent(palette),
    };
    let rect = Rect::from_center_size(center, vec2(14.0, 14.0));
    Icon::CircleAlert.image(color, 13.0).paint_at(ui, rect);
    let tip = format!("{}: {}", note.level.label(locale), note.reason_in(locale));
    let resp = ui.interact(rect.expand(2.0), id, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tip.as_str()));
    resp.on_hover_text(tip);
}

pub(super) fn mode_switch_target(
    palette: &Palette,
    previews: Option<&crate::ui::theme_preview::Previews>,
) -> Option<crate::settings::ThemeChoice> {
    let light_only = crate::ui::theme_preview::only_in(previews?)?;
    (light_only == palette.dark).then_some(if light_only {
        crate::settings::ThemeChoice::Light
    } else {
        crate::settings::ThemeChoice::Dark
    })
}

fn mode_switch_label(locale: Locale, choice: crate::settings::ThemeChoice) -> String {
    gettext(
        locale,
        match choice {
            crate::settings::ThemeChoice::Light => "Switch to Light",
            _ => "Switch to Dark",
        },
    )
    .into_owned()
}

pub(super) fn mode_note(
    locale: Locale,
    palette: &Palette,
    previews: Option<&crate::ui::theme_preview::Previews>,
) -> Option<String> {
    let light_only = crate::ui::theme_preview::only_in(previews?)?;
    (light_only == palette.dark).then(|| {
        gettext(
            locale,
            if light_only {
                "Shows only in Light mode"
            } else {
                "Shows only in Dark mode"
            },
        )
        .into_owned()
    })
}

fn skeleton_cards(ui: &mut Ui, palette: &Palette, count: usize) {
    grid_cols(
        ui,
        count,
        PLUGIN_CARD_MIN_W,
        2,
        PLUGIN_CARD_H,
        |ui, _, rect| {
            paint_card_box(ui, palette, rect, false, false, false);
            let pad = 14.0;
            skeleton::paint_text(
                ui,
                palette,
                rect.left() + pad,
                rect.top() + pad,
                rect.width() * 0.45,
                18.0,
                15.0,
            );
            for k in 0..2 {
                skeleton::paint_text(
                    ui,
                    palette,
                    rect.left() + pad,
                    rect.top() + 44.0 + k as f32 * 18.0,
                    rect.width() * (0.8 - 0.2 * k as f32),
                    14.0,
                    12.5,
                );
            }
        },
    );
}

// ----------------------------------------------------------------- updates

/// URLs of installed plugins with a newer build published.
pub(super) fn updates(snapshot: &LunaSnapshot) -> Vec<String> {
    snapshot
        .plugins
        .iter()
        .filter(|p| p.update_available && p.dev.is_none())
        .map(|p| p.url.clone())
        .collect()
}

fn update_all_label(locale: Locale, count: usize) -> String {
    format!("{} ({count})", gettext(locale, "Update all"))
}

/// How wide [`update_all_button`] draws; nothing when there is nothing to
/// update.
pub(super) fn update_all_width(ui: &Ui, locale: Locale, snapshot: &LunaSnapshot) -> f32 {
    let count = updates(snapshot).len();
    if count == 0 {
        return 0.0;
    }
    let label = update_all_label(locale, count);
    ui.painter()
        .layout_no_wrap(label, theme::semibold(13.0), Color32::WHITE)
        .size()
        .x
        + 36.0
}

/// Compact right-aligned `Update all (N)` pill button when updates exist.
pub(super) fn update_all_button(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    out: &mut Vec<Do>,
) {
    let urls = updates(snapshot);
    if urls.is_empty() {
        return;
    }
    let label = update_all_label(locale, urls.len());
    let r = theme::pill_button_named(ui, palette, &label, &gettext(locale, "Update all"), true);
    if r.clicked() {
        out.push(Do::UpdateAll(urls));
    }
}

// ------------------------------------------------------------ Segmented UI

pub(super) fn segmented_bar_width<T>(ui: &Ui, items: &[(T, String, Option<usize>)]) -> f32 {
    if items.is_empty() {
        return 0.0;
    }
    let mut inner_w = 0.0;
    for (_, label, count) in items {
        let gw = ui
            .painter()
            .layout_no_wrap(label.clone(), theme::semibold(12.5), Color32::WHITE)
            .size()
            .x;
        let bw = count.map_or(0.0, |n| {
            ui.painter()
                .layout_no_wrap(n.to_string(), theme::medium(11.0), Color32::WHITE)
                .size()
                .x
                + 18.0
        });
        inner_w += gw + bw + 22.0;
    }
    inner_w + 2.0 * (items.len().saturating_sub(1) as f32) + 8.0
}

/// Renders a horizontal segmented pill bar inside a neutral track (ZERO bottom
/// underlines). Always lays pills out strictly left-to-right even when placed
/// inside a `right_to_left` container.
pub(super) fn segmented_bar<T: Copy + PartialEq>(
    ui: &mut Ui,
    palette: &Palette,
    items: &[(T, String, Option<usize>)],
    active: &mut T,
) -> bool {
    let mut changed = false;
    let track_r = super::pill_track_radius();
    let tile_r = super::pill_tile_radius();
    let track_fill = super::pill_track_fill(palette);
    let tile_fill = super::pill_active_fill(palette);
    let hover_fill = super::pill_hover_fill(palette);
    let track_stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, palette.hairline()));
    let measured: Vec<_> = items
        .iter()
        .map(|(val, label, count)| {
            let selected = *active == *val;
            let text_col = if selected {
                palette.text
            } else {
                palette.secondary
            };
            let font = if selected {
                theme::semibold(12.5)
            } else {
                theme::medium(12.5)
            };
            let galley = ui.painter().layout_no_wrap(label.clone(), font, text_col);
            let badge_galley = count.map(|n| {
                ui.painter().layout_no_wrap(
                    n.to_string(),
                    theme::medium(11.0),
                    if selected { palette.text } else { palette.dim },
                )
            });
            let badge_w = badge_galley
                .as_ref()
                .map_or(0.0, |g| g.size().x + 12.0 + 6.0);
            let w = galley.size().x + badge_w + 22.0;
            (
                *val,
                label.clone(),
                *count,
                selected,
                text_col,
                galley,
                badge_galley,
                w,
            )
        })
        .collect();
    let inner_w: f32 =
        measured.iter().map(|m| m.7).sum::<f32>() + 2.0 * (measured.len().saturating_sub(1) as f32);
    Frame::new()
        .fill(track_fill)
        .stroke(track_stroke)
        .corner_radius(track_r)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w, 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (val, label, count, selected, text_col, galley, badge_galley, w) in measured
                    {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 28.0), Sense::click());
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, tile_r, hover_fill);
                        }
                        let tx = rect.left() + 11.0;
                        let ty = rect.center().y - galley.size().y * 0.5;
                        let text_right = tx + galley.size().x;
                        ui.painter().galley(pos2(tx, ty), galley, text_col);
                        if let Some(bg) = badge_galley {
                            let bw = bg.size().x + 10.0;
                            let bh = 18.0;
                            let br = Rect::from_center_size(
                                pos2(text_right + 6.0 + bw * 0.5, rect.center().y),
                                vec2(bw, bh),
                            );
                            let chip_fill = if selected {
                                palette.text.gamma_multiply(0.12)
                            } else {
                                palette.text.gamma_multiply(0.07)
                            };
                            ui.painter().rect_filled(br, 6.0, chip_fill);
                            ui.painter().galley(
                                pos2(
                                    br.center().x - bg.size().x * 0.5,
                                    br.center().y - bg.size().y * 0.5,
                                ),
                                bg,
                                if selected { palette.text } else { palette.dim },
                            );
                        }
                        let accessible = match count {
                            Some(n) => format!("{label} ({n})"),
                            None => label,
                        };
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                accessible.as_str(),
                            )
                        });
                        if resp.clicked() && !selected {
                            *active = val;
                            changed = true;
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                },
            );
        });
    changed
}

fn sort_items(locale: Locale, popular: bool) -> Vec<(Sort, String, Option<usize>)> {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let mut items = Vec::with_capacity(3);
    if popular {
        items.push((Sort::Popular, t("Popular"), None));
    }
    items.push((Sort::Updated, "Updated".into(), None));
    items.push((Sort::Name, t("Name"), None));
    items
}

/// The order a list is shown in: `Popular` needs stars, and reads as `Updated`
/// until they load. The user's choice itself stays.
fn shown_sort(choice: Sort, popular: bool) -> Sort {
    if choice == Sort::Popular && !popular {
        Sort::Updated
    } else {
        choice
    }
}

fn sort_switcher(ui: &mut Ui, palette: &Palette, locale: Locale, sort: &mut Sort, popular: bool) {
    let items = sort_items(locale, popular);
    let mut shown = shown_sort(*sort, popular);
    if segmented_bar(ui, palette, &items, &mut shown) {
        *sort = shown;
    }
}

// ------------------------------------------------------------ Plugin Store

#[allow(clippy::too_many_arguments)]
pub(super) fn store_tab(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    now: i64,
    page: &mut PageState,
    anchors: &mut scroll_anchor::AnchorPass,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let now_s = ui.input(|i| i.time);

    let query = page.search.trim().to_lowercase();
    let popular = index.plugins.values().any(|d| d.stars > 0);
    let sort = shown_sort(page.plugin_sort, popular);
    let key = view_key(snapshot, index, &query, sort, now);
    if page.view.as_ref().is_none_or(|v| v.key != key) {
        page.view = Some(build_view(snapshot, index, &query, sort, now, key));
    }
    let Some(view) = page.view.take() else {
        return;
    };

    if page.store_sub == StoreSubTab::New && view.new.is_empty() {
        page.store_sub = StoreSubTab::All;
    }

    let store_count = snapshot.stores.len() + usize::from(snapshot.dev_store.is_some());
    let mut sub_items: Vec<(StoreSubTab, String, Option<usize>)> = Vec::with_capacity(3);
    sub_items.push((StoreSubTab::All, "All".into(), None));
    if !view.new.is_empty() {
        sub_items.push((StoreSubTab::New, t("New"), None));
    }
    sub_items.push((StoreSubTab::Stores, t("Stores"), Some(store_count)));

    // Sub-bar: [All | New | Stores (N)] left, [Popular | Updated | Name] + Update all right.
    let left_w = segmented_bar_width(ui, &sub_items);
    let sort_w = segmented_bar_width(ui, &sort_items(locale, popular));
    let update_w = update_all_width(ui, locale, snapshot);
    let right_w = if page.store_sub != StoreSubTab::Stores {
        sort_w + if update_w > 0.0 { update_w + 8.0 } else { 0.0 }
    } else {
        0.0
    };
    let single_row = right_w <= 0.0 || ui.available_width() >= left_w + right_w + 16.0;
    if single_row {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            segmented_bar(ui, palette, &sub_items, &mut page.store_sub);
            if page.store_sub != StoreSubTab::Stores {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    update_all_button(ui, palette, locale, snapshot, out);
                    sort_switcher(ui, palette, locale, &mut page.plugin_sort, popular);
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            segmented_bar(ui, palette, &sub_items, &mut page.store_sub);
        });
        ui.add_space(8.0);
        let beside = sort_w + 8.0 + update_w <= ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            sort_switcher(ui, palette, locale, &mut page.plugin_sort, popular);
            if beside {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    update_all_button(ui, palette, locale, snapshot, out);
                });
            }
        });
        if !beside {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    update_all_button(ui, palette, locale, snapshot, out);
                });
            });
        }
    }
    ui.add_space(16.0);

    let mut jump_to: Option<String> = None;
    let mut open_creator_id: Option<AuthorId> = None;
    let mut open_detail_url: Option<String> = None;
    if page.store_sub == StoreSubTab::Stores {
        stores_view(ui, palette, locale, snapshot, page, anchors, out);
    } else {
        let loading = snapshot.stores.iter().any(|s| s.loading);
        let total: usize = snapshot
            .stores
            .iter()
            .chain(snapshot.dev_store.iter())
            .map(|s| s.plugins.len())
            .sum();
        let active_list: &[(usize, usize)] = match page.store_sub {
            StoreSubTab::All => &view.all,
            StoreSubTab::New => &view.new,
            StoreSubTab::Stores => &[],
        };
        if total == 0 && loading {
            skeleton_cards(ui, palette, 4);
        } else if active_list.is_empty() {
            caption(ui, "No plugins match.", palette.secondary);
        } else {
            let done = out.len();
            let span = grid_cols(
                ui,
                active_list.len(),
                PLUGIN_CARD_MIN_W,
                2,
                PLUGIN_CARD_H,
                |ui, i, rect| {
                    let pos = active_list[i];
                    let (s, p) = pos;
                    let Some(store) = store_at(snapshot, s) else {
                        return;
                    };
                    let Some(plugin) = store.plugins.get(p) else {
                        return;
                    };
                    let Some(cached) = view.cards.get(&pos) else {
                        return;
                    };
                    plugin_cell(
                        ui,
                        palette,
                        locale,
                        snapshot,
                        &view,
                        creators_idx,
                        art,
                        plugin,
                        cached,
                        index.dates(&plugin.url),
                        sort,
                        now,
                        now_s,
                        &mut page.store_pending,
                        &mut page.store_errors,
                        &mut jump_to,
                        &mut open_creator_id,
                        &mut open_detail_url,
                        rect,
                        out,
                    );
                },
            );
            if let Some((top, bottom)) = span {
                anchors.block(
                    ("plugin-shelf", page.store_sub as u8),
                    top,
                    bottom,
                    out.len() > done,
                );
            }
        }
    }

    page.view = Some(view);
    if let Some(cid) = open_creator_id {
        creators::open_creator(page, creators_idx, cid, None);
        ui.ctx().request_repaint();
    } else if let Some(url) = open_detail_url {
        page.drawer_plugin = None;
        page.drawer_creator = None;
        page.creator_return = None;
        page.drawer_store_plugin = Some(url);
        ui.ctx().request_repaint();
    } else if let Some(plugin_name) = jump_to {
        let ctx = ui.ctx();
        page.scrolls[Tab::Store as usize] = scroll_anchor::offset(ctx);
        page.active_custom_tab = None;
        page.tab = Tab::Plugins;
        page.search.clear();
        page.plugin_filter = PluginFilter::All;
        page.drawer_creator = None;
        page.creator_return = None;
        page.drawer_store_plugin = None;
        page.drawer_plugin = Some(plugin_name.clone());
        page.drawer_view = super::drawer::DrawerView::Settings;
        page.scroll_to_plugin = Some(plugin_name);
        scroll_anchor::reset(ctx);
        ctx.request_repaint();
    }
}

pub(super) fn reconcile_store_pending(
    page: &mut PageState,
    snapshot: &LunaSnapshot,
    locale: Locale,
    now_s: f64,
    out: &mut Vec<Do>,
) {
    if page.store_pending.is_empty() {
        return;
    }
    let keys: Vec<String> = page.store_pending.keys().cloned().collect();
    for norm in keys {
        let Some(&(seen, started_at)) = page.store_pending.get(&norm) else {
            continue;
        };
        if let Some(o) = snapshot
            .install_outcomes
            .iter()
            .rev()
            .find(|o| o.seq > seen && o.url == norm)
        {
            page.store_pending.remove(&norm);
            match &o.result {
                Ok(name) => {
                    page.store_errors.remove(&norm);
                    out.push(Do::Toast(installed_message(snapshot, name, locale)));
                }
                Err(err) => {
                    page.store_errors.insert(norm, err.clone());
                    out.push(Do::Toast(format!("Install failed: {err}")));
                }
            }
        } else if now_s - started_at > 60.0 {
            page.store_pending.remove(&norm);
        }
    }
}

fn installed_info<'a>(
    snapshot: &'a LunaSnapshot,
    view: &StoreView,
    plugin: &StorePlugin,
) -> Option<&'a PluginInfo> {
    let idx = view
        .installed_by_url
        .get(&plugin.url)
        .copied()
        .or_else(|| {
            plugin
                .name
                .as_deref()
                .and_then(|n| view.installed_by_name.get(n).copied())
        })?;
    snapshot.plugins.get(idx)
}

/// Spacious 2-column Store plugin card matching the tonal design:
/// Clean formatted display title + optional compat dot, 2-line readable
/// description, footer with `[16px round avatar] @author · ★ N · 3d ago`,
/// and calm right-aligned tonal `Install` / `Installed ⚙` / `Update` action.
/// Clicking the card body opens the Store Plugin Detail slide-over drawer.
#[allow(clippy::too_many_arguments)]
fn plugin_cell(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    view: &StoreView,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    plugin: &StorePlugin,
    cached: &StoreCardMeta,
    dates: PluginDates,
    active_sort: Sort,
    now: i64,
    now_s: f64,
    store_pending: &mut HashMap<String, (u64, f64)>,
    store_errors: &mut HashMap<String, String>,
    jump_to: &mut Option<String>,
    open_creator_id: &mut Option<AuthorId>,
    open_detail_url: &mut Option<String>,
    rect: Rect,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let raw_name = &cached.name;
    let display_name = &cached.display_name;
    let info = installed_info(snapshot, view, plugin).filter(|_| plugin.installed);
    let update = info.is_some_and(|i| i.update_available);
    // An installed plugin is updated from the address it was installed from,
    // which the listing's need not be.
    let norm_url = crate::luna::normalize_plugin_url(info.map_or(&plugin.url, |i| &i.url));
    let is_pending = store_pending.contains_key(&norm_url)
        || info
            .is_some_and(|i| matches!(i.status, PluginStatus::Installing | PluginStatus::Loading));
    let store_err = store_errors.get(&norm_url).cloned();
    let card_resp = ui
        .interact(
            rect,
            egui::Id::new(("luna-card", &plugin.url)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    paint_card_box(
        ui,
        palette,
        rect,
        card_resp.hovered() || ui.rect_contains_pointer(rect),
        false,
        store_err.is_some(),
    );
    let pad = 16.0;
    let x = rect.left() + pad;
    let right = rect.right() - pad;
    let body_w = (right - x).max(40.0);

    // Top row: bold 1-line formatted title (raw `@scope/pkg` in tooltip) + compat dot.
    let compat_w = if cached.compat.is_some() { 20.0 } else { 0.0 };
    let title = line(
        ui,
        display_name,
        theme::semibold(15.0),
        palette.text,
        body_w - compat_w,
    );
    let title_rect = Rect::from_min_size(pos2(x, rect.top() + pad), title.size());
    if title.elided || display_name != raw_name {
        ui.interact(
            title_rect,
            egui::Id::new(("luna-card-name", &plugin.url)),
            Sense::hover(),
        )
        .on_hover_text(raw_name);
    }
    ui.painter().galley(title_rect.min, title, palette.text);
    if let Some(note) = cached.compat {
        paint_compat_dot(
            ui,
            palette,
            locale,
            pos2(title_rect.right() + 10.0, title_rect.center().y),
            note,
            egui::Id::new(("luna-card-compat", &plugin.url)),
        );
    }

    // Middle: readable 2-line description (full text on hover), or inline error.
    let desc_y = title_rect.bottom() + 7.0;
    if let Some(err) = &store_err {
        let galley = line(ui, err, theme::medium(12.5), palette.danger, body_w);
        let at = Rect::from_min_size(pos2(x, desc_y), galley.size());
        ui.interact(
            at,
            egui::Id::new(("luna-card-err", &plugin.url)),
            Sense::hover(),
        )
        .on_hover_text(err);
        ui.painter().galley(at.min, galley, palette.danger);
    } else if !cached.desc.is_empty() {
        let galley = widgets::ellipsized(
            ui,
            &cached.desc,
            theme::regular(13.0),
            palette.secondary,
            body_w,
            2,
        );
        let at = Rect::from_min_size(pos2(x, desc_y), galley.size());
        full_on_hover(
            ui,
            &galley,
            at,
            egui::Id::new(("luna-card-desc", &plugin.url)),
            &cached.desc,
        );
        ui.painter().galley(at.min, galley, palette.secondary);
    }

    // Footer: left `[16px round avatar] @author · ★ N · 3d ago`, right calm action.
    let footer = Rect::from_min_max(
        pos2(x, rect.bottom() - pad - 28.0),
        pos2(right, rect.bottom() - pad),
    );
    let mut action_clicked = false;
    let mut f = ui.new_child(
        UiBuilder::new()
            .max_rect(footer)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("luna-card-foot", &plugin.url)),
    );
    f.spacing_mut().item_spacing.x = 6.0;
    let seen_seq = snapshot.install_outcomes.last().map_or(0, |o| o.seq);
    if is_pending {
        f.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            theme::spinner(ui, 13.0, palette.secondary);
            theme::text(ui, "Installing...", theme::medium(12.0), palette.secondary);
        });
    } else if update {
        let label = t("Update {name}").replace("{name}", raw_name);
        let r = store_action_btn(
            &mut f,
            palette,
            &t("Update"),
            &label,
            ActionTone::Accent,
            None,
        );
        if r.clicked()
            && let Some(info) = info
        {
            action_clicked = true;
            store_pending.insert(norm_url.clone(), (seen_seq, now_s));
            store_errors.remove(&norm_url);
            out.push(Do::Update(info.url.clone()));
        }
    } else if let Some(info) = info {
        let more = overflow_btn(&mut f, palette, &format!("Actions for {raw_name}"));
        if more.clicked() {
            action_clicked = true;
        }
        widgets::menu_popup(&more)
            .frame(widgets::menu_frame(palette))
            .show(|ui| {
                if widgets::menu_item(ui, palette, Some(Icon::Settings), "Configure") {
                    *jump_to = Some(info.name.clone());
                }
                if let Some(link) = &cached.repo_link
                    && widgets::menu_item(ui, palette, Some(Icon::ExternalLink), "Open repository")
                {
                    out.push(Do::OpenUrl(link.clone()));
                }
                if widgets::menu_item(ui, palette, Some(Icon::Trash), &t("Uninstall plugin")) {
                    out.push(Do::Uninstall(info.name.clone()));
                }
            });
        let inst = store_action_btn(
            &mut f,
            palette,
            &t("Installed"),
            &t("Installed"),
            ActionTone::Installed,
            Some(Icon::Settings),
        )
        .on_hover_text("Open settings");
        if inst.clicked() {
            action_clicked = true;
            *jump_to = Some(info.name.clone());
        }
    } else {
        let btn_text = if store_err.is_some() {
            t("Retry")
        } else {
            t("Install")
        };
        let label = t("Install {name}").replace("{name}", raw_name);
        let r = store_action_btn(
            &mut f,
            palette,
            &btn_text,
            &label,
            ActionTone::Install,
            None,
        );
        if r.clicked() {
            action_clicked = true;
            store_pending.insert(norm_url.clone(), (seen_seq, now_s));
            store_errors.remove(&norm_url);
            out.push(Do::Install(plugin.url.clone()));
        }
    }
    let actions_w = f.min_rect().width();
    let meta_room = (footer.width() - actions_w - 10.0).max(20.0);

    let creator_id = creators_idx.creator_for_plugin(&plugin.url, raw_name);
    let author_text = creator_id
        .and_then(|cid| creators_idx.display_handle_for(cid))
        .or_else(|| plugin.author.as_deref().and_then(author::format_handle));
    let stars_text =
        (dates.stars > 0).then(|| format!("★ {}", count_text(locale, u64::from(dates.stars))));
    let age_text = dates
        .updated
        .and_then(|ts| compact_age(now, ts).map(|a| (a, ts)));

    let mut cur_x = footer.left();
    let meta_right = footer.left() + meta_room;
    let font = theme::regular(12.0);
    let mut author_clicked = false;
    let mut facts_said: Vec<String> = Vec::new();

    if let Some(a_handle) = author_text.as_deref() {
        facts_said.push(a_handle.to_string());
        let av_sz = 16.0;
        if cur_x + av_sz + 4.0 < meta_right {
            let av_rect = Rect::from_center_size(
                pos2(cur_x + av_sz * 0.5, footer.center().y),
                vec2(av_sz, av_sz),
            );
            let av_url = creator_id
                .and_then(|cid| creators_idx.avatar_for(cid))
                .or(cached.author_ref.avatar.as_deref());
            creators::paint_author_avatar(
                ui,
                palette,
                av_rect,
                av_url,
                a_handle,
                creator_id.is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
                art,
            );
            let tx = av_rect.right() + 6.0;
            // Reserve room for priority sort token when card is narrow.
            let reserve_for_token = if stars_text.is_some() || age_text.is_some() {
                62.0
            } else {
                0.0
            };
            let max_aw = (meta_right - tx - reserve_for_token).max((meta_right - tx).min(90.0));
            let ag = line(ui, a_handle, font.clone(), palette.dim, max_aw.max(20.0));
            let ar =
                Rect::from_min_size(pos2(tx, footer.center().y - ag.size().y * 0.5), ag.size());
            ui.painter().galley(ar.min, ag, palette.dim);
            if let Some(cid) = creator_id {
                let hit = Rect::from_min_max(
                    pos2(av_rect.left(), av_rect.top().min(ar.top())),
                    pos2(ar.right(), av_rect.bottom().max(ar.bottom())),
                );
                let lr = ui
                    .interact(
                        hit,
                        egui::Id::new(("luna-card-author", &plugin.url)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("View creator profile");
                let clean_lbl = a_handle.trim_start_matches('@');
                lr.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Link, true, clean_lbl)
                });
                if lr.hovered() {
                    ui.painter().line_segment(
                        [pos2(ar.left(), ar.bottom()), pos2(ar.right(), ar.bottom())],
                        Stroke::new(1.0, palette.dim),
                    );
                }
                if lr.clicked() {
                    author_clicked = true;
                    *open_creator_id = Some(cid.clone());
                }
            }
            cur_x = ar.right();
        }
    }

    // Build ordered metadata tokens: prioritize active Sort token when tight!
    let mut tokens: Vec<(String, Option<i64>)> = Vec::with_capacity(2);
    if active_sort == Sort::Updated {
        if let Some((a, ts)) = &age_text {
            tokens.push((a.clone(), Some(*ts)));
        }
        if let Some(s) = &stars_text {
            tokens.push((s.clone(), None));
        }
    } else {
        if let Some(s) = &stars_text {
            tokens.push((s.clone(), None));
        }
        if let Some((a, ts)) = &age_text {
            tokens.push((a.clone(), Some(*ts)));
        }
    }
    let sep_w = ui
        .painter()
        .layout_no_wrap(" · ".into(), font.clone(), palette.dim)
        .size()
        .x;
    for (tok, ts_opt) in tokens {
        facts_said.push(tok.clone());
        let needs_sep = cur_x > footer.left() + 1.0;
        let tg = ui
            .painter()
            .layout_no_wrap(tok.clone(), font.clone(), palette.dim);
        let needed = (if needs_sep { sep_w } else { 0.0 }) + tg.size().x;
        if cur_x + needed > meta_right + 1.0 {
            continue;
        }
        if needs_sep {
            let sg = ui
                .painter()
                .layout_no_wrap(" · ".into(), font.clone(), palette.dim);
            ui.painter().galley(
                pos2(cur_x, footer.center().y - sg.size().y * 0.5),
                sg,
                palette.dim,
            );
            cur_x += sep_w;
        }
        let tr = Rect::from_min_size(
            pos2(cur_x, footer.center().y - tg.size().y * 0.5),
            tg.size(),
        );
        ui.painter().galley(tr.min, tg, palette.dim);
        if let Some(ts) = ts_opt {
            ui.interact(
                tr,
                egui::Id::new(("luna-card-date", &plugin.url)),
                Sense::hover(),
            )
            .on_hover_text(exact_date_tooltip(now, ts));
        }
        cur_x = tr.right();
    }

    if card_resp.clicked() && !action_clicked && !author_clicked {
        *open_detail_url = Some(plugin.url.clone());
    }

    let mut said = vec![raw_name.clone()];
    if display_name != raw_name {
        said.push(display_name.clone());
    }
    if let Some(note) = cached.compat {
        said.push(format!(
            "{}: {}",
            note.level.label(locale),
            note.reason_in(locale)
        ));
    }
    if !cached.desc.is_empty() {
        said.push(cached.desc.clone());
    }
    if !facts_said.is_empty() {
        said.push(facts_said.join(" · "));
    }
    card_resp
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, said.join(", ")));
}

/// Calm tonal action button for Store & Creator cards:
/// - `Install`: subtle tonal surface + crisp hairline border (NOT blinding white!)
/// - `Installed`: muted surface + optional gear/check icon
/// - `Accent`: calm themed/neutral accent pill for available updates
pub(super) fn store_action_btn(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    accessible: &str,
    tone: ActionTone,
    trailing_icon: Option<Icon>,
) -> egui::Response {
    let radius = super::button_corner_radius();
    let ui_acc = super::ui_accent(palette);
    let (fill, hover_fill, stroke_col, ink, icon_col) = match tone {
        ActionTone::Install => (
            if palette.dark {
                palette.surface_hover
            } else {
                palette.panel
            },
            palette.surface_active,
            palette
                .text
                .gamma_multiply(if palette.dark { 0.16 } else { 0.18 }),
            palette.text,
            palette.secondary,
        ),
        ActionTone::Installed => (
            palette.surface,
            palette.surface_hover,
            palette.hairline(),
            palette.secondary,
            palette.secondary,
        ),
        ActionTone::Accent => (
            ui_acc.gamma_multiply(0.18),
            ui_acc.gamma_multiply(0.28),
            ui_acc.gamma_multiply(0.45),
            if palette.themed || crate::native_theme::is_active() {
                palette.text
            } else {
                ui_acc
            },
            ui_acc,
        ),
    };
    let font = match tone {
        ActionTone::Accent | ActionTone::Install => theme::medium(12.0),
        ActionTone::Installed => theme::regular(12.0),
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let gw = galley.size().x;
    let gh = galley.size().y;
    let icon_w = if trailing_icon.is_some() { 18.0 } else { 0.0 };
    let size = vec2(gw + icon_w + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() { hover_fill } else { fill };
    ui.painter().rect_filled(rect, radius, bg);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, stroke_col),
        egui::StrokeKind::Inside,
    );
    let content_w = gw + icon_w;
    let start_x = rect.center().x - content_w * 0.5;
    ui.painter()
        .galley(pos2(start_x, rect.center().y - gh * 0.5), galley, ink);
    if let Some(ic) = trailing_icon {
        let ir =
            Rect::from_center_size(pos2(start_x + gw + 11.0, rect.center().y), vec2(13.0, 13.0));
        ic.image(
            if resp.hovered() {
                palette.text
            } else {
                icon_col
            },
            13.0,
        )
        .paint_at(ui, ir);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, accessible));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn card_action_btn(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    accessible: &str,
    primary: bool,
) -> egui::Response {
    store_action_btn(
        ui,
        palette,
        label,
        accessible,
        if primary {
            ActionTone::Accent
        } else {
            ActionTone::Installed
        },
        None,
    )
}

pub(super) fn overflow_btn(ui: &mut Ui, palette: &Palette, label: &str) -> egui::Response {
    let radius = super::button_corner_radius();
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, palette.surface_active);
    }
    let ink = if resp.hovered() {
        palette.text
    } else {
        palette.secondary
    };
    Icon::Ellipsis
        .image(ink, 15.0)
        .paint_at(ui, Rect::from_center_size(rect.center(), vec2(15.0, 15.0)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ------------------------------------------------------------ Stores sub-view

#[allow(clippy::too_many_arguments)]
fn stores_view(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    anchors: &mut scroll_anchor::AnchorPass,
    out: &mut Vec<Do>,
) {
    add_store_row(ui, palette, locale, snapshot, page, out);
    ui.add_space(16.0);

    let mut all_stores: Vec<(&StoreInfo, bool)> =
        Vec::with_capacity(snapshot.stores.len() + usize::from(snapshot.dev_store.is_some()));
    if let Some(dev) = &snapshot.dev_store {
        all_stores.push((dev, true));
    }
    for s in &snapshot.stores {
        all_stores.push((s, false));
    }
    if all_stores.is_empty() {
        caption(ui, "No stores configured.", palette.secondary);
        return;
    }

    let done = out.len();
    let span = grid_cols(
        ui,
        all_stores.len(),
        STORE_CARD_MIN_W,
        2,
        STORE_CARD_H,
        |ui, i, rect| {
            let (store, dev) = all_stores[i];
            store_cell(ui, palette, locale, store, dev, rect, out);
        },
    );
    if let Some((top, bottom)) = span {
        anchors.block("stores-grid", top, bottom, out.len() > done);
    }
}

fn add_store_row(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let mut submit = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let btn_w = 88.0;
        let field_w = (ui.available_width() - btn_w - 8.0).max(160.0);
        let r = Frame::new()
            .fill(super::input_fill(palette))
            .stroke(Stroke::new(1.0, palette.hairline()))
            .corner_radius(super::button_corner_radius())
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                widgets::text_edit(
                    ui,
                    locale,
                    egui::TextEdit::singleline(&mut page.add_store_url)
                        .hint_text(RichText::new("Add store URL").color(palette.dim))
                        .font(theme::regular(13.5))
                        .frame(egui::Frame::NONE)
                        .desired_width((field_w - 24.0).max(80.0)),
                )
            })
            .inner;
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Add store URL")
        });
        if r.changed() {
            page.add_store_error = None;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        let can_add = !page.add_store_url.trim().is_empty();
        if ui
            .add_enabled_ui(can_add, |ui| {
                theme::soft_button(ui, palette, Some(Icon::Plus), "Add", false)
            })
            .inner
            .clicked()
        {
            submit = true;
        }
    });
    if submit {
        let raw = page.add_store_url.trim();
        let is_url = (raw.starts_with("https://") || raw.starts_with("http://"))
            && url::Url::parse(raw).is_ok();
        if !is_url {
            page.add_store_error = Some(t("Invalid URL"));
        } else {
            let base = norm_store(raw);
            if snapshot.stores.iter().any(|s| s.url == base) {
                page.add_store_error = Some(t("Store already added"));
            } else {
                out.push(Do::AddStore(base.clone()));
                out.push(Do::Toast(t("Added store {url}!").replace("{url}", &base)));
                page.add_store_url.clear();
                page.add_store_error = None;
            }
        }
    }
    if let Some(err) = &page.add_store_error {
        ui.add_space(4.0);
        caption(ui, err, palette.danger);
    }
}

fn store_cell(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    store: &StoreInfo,
    dev: bool,
    rect: Rect,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let hover = ui.interact(
        rect,
        egui::Id::new(("luna-store-card", &store.url, dev)),
        Sense::hover(),
    );
    paint_card_box(
        ui,
        palette,
        rect,
        hover.hovered() || ui.rect_contains_pointer(rect),
        false,
        store.error.is_some(),
    );
    let pad = 14.0;
    let x = rect.left() + pad;
    let right = rect.right() - pad;

    let name = store.name.clone().unwrap_or_else(|| t("Unknown Store"));
    let count_text = if store.plugins.len() == 1 {
        "1 plugin".to_string()
    } else {
        format!("{} plugins", store.plugins.len())
    };
    let short_host = short_url_label(&store.url);

    // Top-right action icons: Refresh + Remove.
    let act_rect = Rect::from_min_max(
        pos2(right - 68.0, rect.top() + 8.0),
        pos2(right, rect.top() + 38.0),
    );
    let mut act = ui.new_child(
        UiBuilder::new()
            .max_rect(act_rect)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("luna-store-act", &store.url, dev)),
    );
    act.spacing_mut().item_spacing.x = 4.0;
    let removable = !dev && !crate::luna::is_pinned_store(&store.url);
    if icon_btn(
        &mut act,
        palette,
        Icon::Trash,
        &t("Remove store"),
        removable,
        palette.secondary,
    ) {
        out.push(Do::RemoveStore(store.url.clone()));
    }
    if spinning_btn(
        &mut act,
        palette,
        &t("Reload store"),
        store.loading,
        !store.loading,
    ) {
        out.push(if dev {
            Do::ReloadDevStore
        } else {
            Do::AddStore(store.url.clone())
        });
    }

    // Title + optional DEV badge + plugin count pill.
    let dev_w = if dev { 38.0 } else { 0.0 };
    let pill_galley =
        ui.painter()
            .layout_no_wrap(count_text.clone(), theme::medium(11.0), palette.secondary);
    let pill_w = pill_galley.size().x + 14.0;
    let title_max = (right - x - 74.0 - dev_w - pill_w - 8.0).max(40.0);
    let title = line(ui, &name, theme::semibold(14.5), palette.text, title_max);
    let title_rect = Rect::from_min_size(pos2(x, rect.top() + pad), title.size());
    full_on_hover(
        ui,
        &title,
        title_rect,
        egui::Id::new(("luna-store-title", &store.url)),
        &name,
    );
    ui.painter().galley(title_rect.min, title, palette.text);

    let mut badge_x = title_rect.right() + 8.0;
    if dev {
        let dev_col = super::ui_accent(palette);
        let dg = ui
            .painter()
            .layout_no_wrap("DEV".into(), theme::semibold(10.0), dev_col);
        let dw = dg.size().x + 10.0;
        let dr = Rect::from_center_size(
            pos2(badge_x + dw * 0.5, title_rect.center().y),
            vec2(dw, 18.0),
        );
        ui.painter()
            .rect_filled(dr, 5.0, dev_col.gamma_multiply(0.16));
        ui.painter().galley(
            pos2(
                dr.center().x - dg.size().x * 0.5,
                dr.center().y - dg.size().y * 0.5,
            ),
            dg,
            dev_col,
        );
        badge_x = dr.right() + 6.0;
    }

    let pr = Rect::from_center_size(
        pos2(badge_x + pill_w * 0.5, title_rect.center().y),
        vec2(pill_w, 20.0),
    );
    ui.painter().rect_filled(pr, 6.0, palette.surface_hover);
    ui.painter().galley(
        pos2(
            pr.center().x - pill_galley.size().x * 0.5,
            pr.center().y - pill_galley.size().y * 0.5,
        ),
        pill_galley,
        palette.secondary,
    );

    // Clean short host/path line (full URL in tooltip).
    let host_galley = line(
        ui,
        &short_host,
        theme::regular(12.0),
        palette.dim,
        (right - x).max(40.0),
    );
    let host_rect = Rect::from_min_size(pos2(x, title_rect.bottom() + 6.0), host_galley.size());
    ui.interact(
        host_rect,
        egui::Id::new(("luna-store-host", &store.url)),
        Sense::hover(),
    )
    .on_hover_text(&store.url);
    ui.painter().galley(host_rect.min, host_galley, palette.dim);

    // Bottom status / error line if present.
    let mut status_acc: Option<String> = None;
    if let Some(err) = &store.error {
        status_acc = Some(err.clone());
        let eg = line(
            ui,
            err,
            theme::regular(11.5),
            palette.danger,
            (right - x).max(40.0),
        );
        let er = Rect::from_min_size(pos2(x, rect.bottom() - pad - eg.size().y), eg.size());
        ui.interact(
            er,
            egui::Id::new(("luna-store-err", &store.url)),
            Sense::hover(),
        )
        .on_hover_text(err);
        ui.painter().galley(er.min, eg, palette.danger);
    } else if store.loading && store.plugins.is_empty() {
        let msg = "Loading...";
        status_acc = Some(msg.to_string());
        let lg = line(
            ui,
            msg,
            theme::regular(11.5),
            palette.secondary,
            (right - x).max(40.0),
        );
        ui.painter().galley(
            pos2(x, rect.bottom() - pad - lg.size().y),
            lg,
            palette.secondary,
        );
    }

    let mut acc_parts = vec![name];
    if dev {
        acc_parts.push("DEV".into());
    }
    acc_parts.push(count_text);
    acc_parts.push(short_host);
    if let Some(st) = status_acc {
        acc_parts.push(st);
    }
    let acc_label = acc_parts.join(", ");
    hover.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, acc_label.as_str())
    });
}

// ----------------------------------------------------------- Themes Tab

/// Standalone Native Themes view when TidaLuna runtime is disabled.
pub(super) fn native_themes_standalone(
    ui: &mut Ui,
    palette: &Palette,
    native: NativeThemesCtx<'_>,
    out: &mut Vec<Do>,
) {
    let mut anchors = scroll_anchor::start(ui);
    let sub_id = egui::Id::new("standalone-themes-sub");
    let mut sub: ThemesSubTab = ui
        .data(|d| d.get_temp(sub_id))
        .unwrap_or(ThemesSubTab::BuiltIn);
    if sub == ThemesSubTab::Community {
        sub = ThemesSubTab::BuiltIn;
    }

    ui.horizontal(|ui| {
        theme::text(ui, "Themes", theme::bold(20.0), palette.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if theme::pill_button(ui, palette, "Customize", true).clicked() {
                out.push(Do::OpenThemeStudio(None));
            }
            if theme::soft_button(ui, palette, Some(Icon::Plus), "Import", false)
                .on_hover_text("Import .tidalfast-theme.json or .css")
                .clicked()
            {
                out.push(Do::ImportNativeThemeFile);
            }
        });
    });
    ui.add_space(14.0);

    let builtins = NativeThemeStore::all_builtins();
    let custom = native.store.all_custom();
    let items = vec![
        (
            ThemesSubTab::BuiltIn,
            "Built-in".into(),
            Some(builtins.len()),
        ),
        (
            ThemesSubTab::MyThemes,
            "My Themes".into(),
            Some(custom.len()),
        ),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        segmented_bar(ui, palette, &items, &mut sub);
        if let Some(id) = native.active_id.filter(|&id| id != presets::DEFAULT_ID)
            && let Some(active_theme) = native.store.find(id)
        {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active_theme_pill(ui, palette, &active_theme.name, None) {
                    out.push(Do::SetNativeTheme(None));
                }
            });
        }
    });
    ui.add_space(16.0);

    match sub {
        ThemesSubTab::BuiltIn => {
            let mut unused_creator = None;
            draw_native_grid(
                ui,
                palette,
                builtins.iter().collect::<Vec<_>>().as_slice(),
                0,
                native.active_id,
                false,
                None,
                None,
                None,
                "native-builtins",
                &mut anchors,
                &mut unused_creator,
                out,
            );
        }
        ThemesSubTab::MyThemes | ThemesSubTab::Community => {
            if custom.is_empty() {
                caption(ui, "No custom themes yet.", palette.secondary);
            } else {
                let mut unused_creator = None;
                draw_native_grid(
                    ui,
                    palette,
                    custom.iter().collect::<Vec<_>>().as_slice(),
                    native.store.revision(),
                    native.active_id,
                    true,
                    None,
                    None,
                    None,
                    "native-custom",
                    &mut anchors,
                    &mut unused_creator,
                    out,
                );
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(sub_id, sub));
    anchors.settle(ui);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn themes_tab(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    now: i64,
    page: &mut PageState,
    anchors: &mut scroll_anchor::AnchorPass,
    native: Option<NativeThemesCtx<'_>>,
    out: &mut Vec<Do>,
) {
    let now_s = ui.input(|i| i.time);
    let first = out.len();
    let query = page.search.trim().to_lowercase();

    if native.is_none() {
        settle_optimistic(&mut page.install, snapshot, now_s);
    } else {
        page.install.theme_on = None;
    }

    let added_pair = page
        .install
        .theme_added
        .as_ref()
        .map(|(id, url, _)| (id.as_str(), url.as_str()));
    let tv_key = themes_view_key(
        snapshot,
        index,
        &query,
        page.theme_sort,
        locale,
        now,
        added_pair.map(|(id, _)| id),
    );
    if page.themes_view.as_ref().is_none_or(|v| v.key != tv_key) {
        page.themes_view = Some(build_themes_view(
            snapshot,
            index,
            &query,
            page.theme_sort,
            locale,
            added_pair,
            tv_key,
        ));
    }
    let Some(tview) = page.themes_view.take() else {
        return;
    };

    // When headless tests omit NativeThemesCtx, default from BuiltIn to Community
    // (or MyThemes if only installed themes exist and catalogue is empty).
    if native.is_none() && page.themes_sub == ThemesSubTab::BuiltIn {
        page.themes_sub = if !tview.sorted_catalog.is_empty() || tview.installed_rows.is_empty() {
            ThemesSubTab::Community
        } else {
            ThemesSubTab::MyThemes
        };
    }

    let all_builtins = NativeThemeStore::all_builtins();
    let all_custom: &[NativeTheme] = native.map_or(&[], |nt| nt.store.all_custom());
    let my_count = if native.is_some() {
        all_custom.len()
    } else {
        tview.installed_rows.len()
    };
    let community_count = index.themes.len();

    struct ActivePillInfo {
        name: String,
        luna_url: Option<String>,
        mode_target: Option<crate::settings::ThemeChoice>,
        mode_hint: Option<String>,
    }

    // Active theme info for the compact `Active: <Name> ×` pill.
    let active_pill_info: Option<ActivePillInfo> = if let Some(nt) = native {
        nt.active_id
            .filter(|&id| id != presets::DEFAULT_ID)
            .and_then(|id| nt.store.find(id))
            .map(|th| ActivePillInfo {
                name: th.name.clone(),
                luna_url: None,
                mode_target: None,
                mode_hint: None,
            })
    } else {
        tview.installed_rows.iter().find_map(|row| {
            let th = row.snapshot_idx.and_then(|i| snapshot.themes.get(i))?;
            let on = shown_on_id(&page.install, &row.id, th.enabled, now_s);
            on.then(|| {
                let previews = row_previews(th, row.catalog_idx, index);
                ActivePillInfo {
                    name: row.name.clone(),
                    luna_url: Some(row.url.clone()),
                    mode_target: mode_switch_target(palette, previews),
                    mode_hint: mode_note(locale, palette, previews),
                }
            })
        })
    };

    // Sub-bar: [Built-in (12) | My Themes (N) | Community (N)] left, Active pill + Sort right.
    let mut sub_items: Vec<(ThemesSubTab, String, Option<usize>)> = Vec::with_capacity(3);
    if native.is_some() {
        sub_items.push((
            ThemesSubTab::BuiltIn,
            "Built-in".into(),
            Some(all_builtins.len()),
        ));
    }
    sub_items.push((ThemesSubTab::MyThemes, "My Themes".into(), Some(my_count)));
    sub_items.push((
        ThemesSubTab::Community,
        "Community".into(),
        Some(community_count),
    ));

    let show_sort = (page.themes_sub == ThemesSubTab::Community || !query.is_empty())
        && !tview.sorted_catalog.is_empty();
    let left_w = segmented_bar_width(ui, &sub_items);
    let sort_w = if show_sort {
        segmented_bar_width(ui, &sort_items(locale, tview.popular))
    } else {
        0.0
    };
    let row1_single = sort_w <= 0.0 || ui.available_width() >= left_w + sort_w + 16.0;
    if row1_single {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            segmented_bar(ui, palette, &sub_items, &mut page.themes_sub);
            if show_sort {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    sort_switcher(ui, palette, locale, &mut page.theme_sort, tview.popular);
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            segmented_bar(ui, palette, &sub_items, &mut page.themes_sub);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            sort_switcher(ui, palette, locale, &mut page.theme_sort, tview.popular);
        });
    }

    // Row 2 (always present so toggling `Active: <Name> x` keeps vertical
    // height 100% stable without reflow jitter!):
    // Style filter pills `[All | Dark | Light | Glass | Floating]` left,
    // `Active: <Name> x` + optional mode switch right.
    ui.add_space(10.0);
    let filters = style_filter_items();
    let filter_w = segmented_bar_width(ui, &filters);
    let pill_w = active_pill_info.as_ref().map_or(0.0, |info| {
        let lbl = format!("Active: {}", info.name);
        let gw = ui
            .painter()
            .layout_no_wrap(lbl, theme::medium(12.0), palette.text)
            .size()
            .x
            .min(200.0);
        let mode_w = info.mode_target.map_or(0.0, |_| 126.0);
        gw + 44.0 + mode_w
    });
    let row2_single = pill_w <= 0.0 || ui.available_width() >= filter_w + pill_w + 12.0;
    if row2_single {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            segmented_bar(ui, palette, &filters, &mut page.theme_style_filter);
            if let Some(info) = &active_pill_info {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(target) = info.mode_target {
                        let lbl = mode_switch_label(locale, target);
                        if theme::soft_button(ui, palette, None, &lbl, false).clicked() {
                            out.push(Do::SetAppTheme(target));
                        }
                    }
                    if active_theme_pill(ui, palette, &info.name, info.mode_hint.as_deref()) {
                        if let Some(url) = &info.luna_url {
                            out.push(Do::SetThemeEnabled(url.clone(), false));
                        } else {
                            out.push(Do::SetNativeTheme(None));
                        }
                    }
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            segmented_bar(ui, palette, &filters, &mut page.theme_style_filter);
        });
        if let Some(info) = &active_pill_info {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if active_theme_pill(ui, palette, &info.name, info.mode_hint.as_deref()) {
                    if let Some(url) = &info.luna_url {
                        out.push(Do::SetThemeEnabled(url.clone(), false));
                    } else {
                        out.push(Do::SetNativeTheme(None));
                    }
                }
                if let Some(target) = info.mode_target {
                    let lbl = mode_switch_label(locale, target);
                    if theme::soft_button(ui, palette, None, &lbl, false).clicked() {
                        out.push(Do::SetAppTheme(target));
                    }
                }
            });
        }
    }
    ui.add_space(16.0);

    let style_filter = page.theme_style_filter;
    let mut open_creator_id: Option<AuthorId> = None;

    // Cross-tab search when search box is non-empty: show matches across ALL 3 groups.
    if !query.is_empty() {
        let mut any_match = false;
        if let Some(nt) = native {
            let builtins: Vec<&NativeTheme> = all_builtins
                .iter()
                .filter(|t| {
                    t.name.to_lowercase().contains(&query) && matches_native_style(t, style_filter)
                })
                .collect();
            if !builtins.is_empty() {
                any_match = true;
                section_head(ui, palette, "Built-in", Some(builtins.len()));
                draw_native_grid(
                    ui,
                    palette,
                    &builtins,
                    0,
                    nt.active_id,
                    false,
                    Some(snapshot),
                    Some(creators_idx),
                    art,
                    "search-builtins",
                    anchors,
                    &mut open_creator_id,
                    out,
                );
                ui.add_space(20.0);
            }
            let custom: Vec<&NativeTheme> = all_custom
                .iter()
                .filter(|t| {
                    t.name.to_lowercase().contains(&query) && matches_native_style(t, style_filter)
                })
                .collect();
            if !custom.is_empty() {
                any_match = true;
                section_head(ui, palette, "My Themes", Some(custom.len()));
                draw_native_grid(
                    ui,
                    palette,
                    &custom,
                    nt.store.revision(),
                    nt.active_id,
                    true,
                    Some(snapshot),
                    Some(creators_idx),
                    art,
                    "search-custom",
                    anchors,
                    &mut open_creator_id,
                    out,
                );
                ui.add_space(20.0);
            }
        } else {
            let rows: Vec<&InstalledRowCache> = tview
                .installed_rows
                .iter()
                .filter(|r| {
                    let text_ok = r.name.to_lowercase().contains(&query)
                        || r.author
                            .as_deref()
                            .is_some_and(|a| a.to_lowercase().contains(&query));
                    if !text_ok {
                        return false;
                    }
                    let previews = r
                        .snapshot_idx
                        .and_then(|i| snapshot.themes.get(i))
                        .and_then(|th| row_previews(th, r.catalog_idx, index));
                    let dark_hint = r
                        .catalog_idx
                        .and_then(|i| index.themes.get(i))
                        .is_none_or(|c| c.dark);
                    matches_preview_style(previews, dark_hint, style_filter)
                })
                .collect();
            if !rows.is_empty() {
                any_match = true;
                section_head(ui, palette, "My Themes", Some(rows.len()));
                draw_luna_installed_grid(
                    ui,
                    palette,
                    locale,
                    snapshot,
                    index,
                    creators_idx,
                    art,
                    &rows,
                    &page.install,
                    native,
                    now_s,
                    anchors,
                    &mut open_creator_id,
                    out,
                );
                ui.add_space(20.0);
            }
        }
        let filtered_comm: Vec<usize> = tview
            .sorted_catalog
            .iter()
            .copied()
            .filter(|&idx| {
                index.themes.get(idx).is_some_and(|ct| {
                    matches_preview_style(ct.preview.as_deref(), ct.dark, style_filter)
                })
            })
            .collect();
        if !filtered_comm.is_empty() {
            any_match = true;
            section_head(ui, palette, "Community", Some(filtered_comm.len()));
            draw_community_grid(
                ui,
                palette,
                locale,
                snapshot,
                index,
                creators_idx,
                art,
                &tview,
                &filtered_comm,
                &page.install,
                native,
                now,
                shown_sort(page.theme_sort, tview.popular),
                "search-community",
                anchors,
                &mut open_creator_id,
                out,
            );
        }
        if !any_match {
            caption(ui, "No themes match.", palette.secondary);
        }
    } else {
        match page.themes_sub {
            ThemesSubTab::BuiltIn => {
                if let Some(nt) = native {
                    let builtins: Vec<&NativeTheme> = all_builtins
                        .iter()
                        .filter(|t| matches_native_style(t, style_filter))
                        .collect();
                    if builtins.is_empty() {
                        caption(ui, "No themes match.", palette.secondary);
                    } else {
                        draw_native_grid(
                            ui,
                            palette,
                            &builtins,
                            0,
                            nt.active_id,
                            false,
                            Some(snapshot),
                            Some(creators_idx),
                            art,
                            "native-builtins",
                            anchors,
                            &mut open_creator_id,
                            out,
                        );
                    }
                }
            }
            ThemesSubTab::MyThemes => {
                if let Some(nt) = native {
                    if all_custom.is_empty() {
                        caption(
                            ui,
                            "No custom themes yet. Customize a built-in theme or import a file.",
                            palette.secondary,
                        );
                    } else {
                        let custom: Vec<&NativeTheme> = all_custom
                            .iter()
                            .filter(|t| matches_native_style(t, style_filter))
                            .collect();
                        if custom.is_empty() {
                            caption(ui, "No themes match.", palette.secondary);
                        } else {
                            draw_native_grid(
                                ui,
                                palette,
                                &custom,
                                nt.store.revision(),
                                nt.active_id,
                                true,
                                Some(snapshot),
                                Some(creators_idx),
                                art,
                                "native-custom",
                                anchors,
                                &mut open_creator_id,
                                out,
                            );
                        }
                    }
                } else if tview.installed_rows.is_empty() {
                    caption(ui, "No custom themes yet.", palette.secondary);
                } else {
                    let rows: Vec<&InstalledRowCache> = tview
                        .installed_rows
                        .iter()
                        .filter(|r| {
                            let previews = r
                                .snapshot_idx
                                .and_then(|i| snapshot.themes.get(i))
                                .and_then(|th| row_previews(th, r.catalog_idx, index));
                            let dark_hint = r
                                .catalog_idx
                                .and_then(|i| index.themes.get(i))
                                .is_none_or(|c| c.dark);
                            matches_preview_style(previews, dark_hint, style_filter)
                        })
                        .collect();
                    if rows.is_empty() {
                        caption(ui, "No themes match.", palette.secondary);
                    } else {
                        draw_luna_installed_grid(
                            ui,
                            palette,
                            locale,
                            snapshot,
                            index,
                            creators_idx,
                            art,
                            &rows,
                            &page.install,
                            native,
                            now_s,
                            anchors,
                            &mut open_creator_id,
                            out,
                        );
                    }
                }
            }
            ThemesSubTab::Community => {
                let filtered_comm: Vec<usize> = tview
                    .sorted_catalog
                    .iter()
                    .copied()
                    .filter(|&idx| {
                        index.themes.get(idx).is_some_and(|ct| {
                            matches_preview_style(ct.preview.as_deref(), ct.dark, style_filter)
                        })
                    })
                    .collect();
                if filtered_comm.is_empty() {
                    if index.loading && tview.sorted_catalog.is_empty() {
                        caption(ui, "Loading community themes...", palette.secondary);
                    } else if tview.sorted_catalog.is_empty() {
                        caption(ui, "No community themes available.", palette.secondary);
                    } else {
                        caption(ui, "No themes match.", palette.secondary);
                    }
                } else {
                    draw_community_grid(
                        ui,
                        palette,
                        locale,
                        snapshot,
                        index,
                        creators_idx,
                        art,
                        &tview,
                        &filtered_comm,
                        &page.install,
                        native,
                        now,
                        shown_sort(page.theme_sort, tview.popular),
                        "community",
                        anchors,
                        &mut open_creator_id,
                        out,
                    );
                }
            }
        }
    }

    if let Some(cid) = open_creator_id {
        creators::open_creator(page, creators_idx, cid, None);
        ui.ctx().request_repaint();
    }

    page.themes_view = Some(tview);

    if index.loading {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
    if native.is_none() {
        for d in &out[first..] {
            let on = match d {
                Do::SetThemeEnabled(url, on) => Some(on.then(|| themes::identity(url))),
                Do::ApplyTheme(url, ..) | Do::InstallTheme(url) => {
                    Some(Some(themes::identity(url)))
                }
                Do::UninstallTheme(url) => page
                    .install
                    .theme_on
                    .as_ref()
                    .filter(|(id, _)| id.as_deref() == Some(themes::identity(url).as_str()))
                    .map(|_| None),
                _ => None,
            };
            if let Some(on) = on {
                page.install.theme_on = Some((on, now_s));
            }
        }
        if page.install.theme_on.is_some() || page.install.theme_added.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    } else if page.install.theme_added.is_some() {
        let stale = page
            .install
            .theme_added
            .as_ref()
            .is_some_and(|(_, _, at)| now_s - at >= 3.0);
        if stale {
            page.install.theme_added = None;
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

/// Compact `Active: <Name> ×` pill button; returns true when clicked to disable.
fn active_theme_pill(ui: &mut Ui, palette: &Palette, name: &str, note: Option<&str>) -> bool {
    let label = format!("Active: {name}");
    let galley = widgets::ellipsized(ui, &label, theme::medium(12.0), palette.text, 200.0, 1);
    let size = vec2(galley.size().x + 42.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let radius = super::button_corner_radius();
    let fill = if resp.hovered() {
        palette.surface_active
    } else {
        palette.surface
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, palette.hairline()),
        egui::StrokeKind::Inside,
    );
    ui.painter().circle_filled(
        pos2(rect.left() + 11.0, rect.center().y),
        3.5,
        super::ui_accent(palette),
    );
    ui.painter().galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        palette.text,
    );
    let x_rect =
        Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(12.0, 12.0));
    Icon::X
        .image(
            if resp.hovered() {
                palette.text
            } else {
                palette.secondary
            },
            12.0,
        )
        .paint_at(ui, x_rect);
    let acc = match note {
        Some(n) => format!("{label} ({n})"),
        None => label,
    };
    let tip = match note {
        Some(n) => format!("{n} - Reset {name} (Ctrl+Shift+T)"),
        None => format!("Reset {name} (Ctrl+Shift+T)"),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, acc.as_str()));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

#[allow(clippy::too_many_arguments)]
fn draw_native_grid(
    ui: &mut Ui,
    palette: &Palette,
    themes: &[&NativeTheme],
    revision: u64,
    active_id: Option<&str>,
    editable: bool,
    snapshot: Option<&LunaSnapshot>,
    creators_idx: Option<&creators::CreatorIndex>,
    art: Option<&crate::images::ArtLoader>,
    anchor_id: &'static str,
    anchors: &mut scroll_anchor::AnchorPass,
    open_creator_id: &mut Option<AuthorId>,
    out: &mut Vec<Do>,
) {
    let done = out.len();
    let span = grid_cols(
        ui,
        themes.len(),
        THEME_CARD_MIN_W,
        3,
        THEME_CARD_H,
        |ui, i, rect| {
            let theme = themes[i];
            let active = if theme.id == presets::DEFAULT_ID {
                active_id.is_none() || active_id == Some(presets::DEFAULT_ID)
            } else {
                active_id == Some(theme.id.as_str())
            };
            native_theme_card(
                ui,
                palette,
                theme,
                revision,
                active,
                editable,
                snapshot,
                creators_idx,
                art,
                rect,
                open_creator_id,
                out,
            );
        },
    );
    if let Some((top, bottom)) = span {
        anchors.block(anchor_id, top, bottom, out.len() > done);
    }
}

/// Floating dark frosted hover action pill anchored at the top-right corner of
/// a theme thumbnail so the 2-line footer never truncates theme titles.
fn floating_thumb_actions(
    ui: &mut Ui,
    preview: Rect,
    id_salt: impl Hash + std::fmt::Debug,
    actions: &[(Icon, &str)],
) -> Option<usize> {
    if actions.is_empty() {
        return None;
    }
    let btn_sz = 24.0;
    let gap = 2.0;
    let pad = 3.0;
    let total_w =
        actions.len() as f32 * btn_sz + (actions.len().saturating_sub(1)) as f32 * gap + pad * 2.0;
    let total_h = btn_sz + pad * 2.0;
    let pill = Rect::from_min_size(
        pos2(preview.right() - total_w - 6.0, preview.top() + 6.0),
        vec2(total_w, total_h),
    );
    let r = super::button_corner_radius();
    ui.painter()
        .rect_filled(pill, r, Color32::from_rgba_unmultiplied(16, 16, 20, 218));
    ui.painter().rect_stroke(
        pill,
        r,
        Stroke::new(1.0, Color32::from_white_alpha(40)),
        egui::StrokeKind::Inside,
    );
    let mut clicked = None;
    let mut bar = ui.new_child(
        UiBuilder::new()
            .max_rect(pill.shrink(pad))
            .layout(Layout::left_to_right(Align::Center))
            .id_salt(id_salt),
    );
    bar.spacing_mut().item_spacing.x = gap;
    for (idx, &(icon, tip)) in actions.iter().enumerate() {
        let (br, resp) = bar.allocate_exact_size(vec2(btn_sz, btn_sz), Sense::click());
        if resp.hovered() {
            bar.painter()
                .rect_filled(br, r, Color32::from_white_alpha(38));
        }
        icon.image(Color32::WHITE, 13.0)
            .paint_at(&bar, Rect::from_center_size(br.center(), vec2(13.0, 13.0)));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
        {
            clicked = Some(idx);
        }
    }
    clicked
}

#[allow(clippy::too_many_arguments)]
fn native_theme_card(
    ui: &mut Ui,
    palette: &Palette,
    theme: &NativeTheme,
    revision: u64,
    active: bool,
    editable: bool,
    snapshot: Option<&LunaSnapshot>,
    creators_idx: Option<&creators::CreatorIndex>,
    art: Option<&crate::images::ArtLoader>,
    rect: Rect,
    open_creator_id: &mut Option<AuthorId>,
    out: &mut Vec<Do>,
) {
    let resp = ui
        .interact(
            rect,
            egui::Id::new(("native-theme-card", &theme.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let pointer_in = ui.rect_contains_pointer(rect);
    let show_actions = pointer_in || resp.has_focus();
    let fill = paint_card_box(
        ui,
        palette,
        rect,
        resp.hovered() || pointer_in,
        active,
        false,
    );
    let pad = 10.0;
    let preview = Rect::from_min_size(
        pos2(rect.left() + pad, rect.top() + pad),
        vec2(rect.width() - pad * 2.0, THEME_THUMB_H),
    );
    let app_dark = preview_dark(ui, palette);
    crate::ui::theme_preview::paint_native(ui, preview, theme, revision, app_dark, fill);

    // Floating top-right hover overlay (never clutters the 2-line footer!).
    let mut act_clicked = false;
    if show_actions {
        let mut acts: Vec<(Icon, &str)> = vec![(Icon::Pencil, "Customize theme")];
        if editable {
            acts.push((Icon::Download, "Export theme"));
            // The plugin runtime fetches it. A "Save as new" copy keeps the
            // address, and is the user's own.
            let imported = theme.source_url.is_some() && theme.id.starts_with("luna:");
            if imported && snapshot.is_some() {
                acts.push((Icon::Refresh, "Reload theme"));
            }
            acts.push((Icon::Trash, "Delete theme"));
        }
        if let Some(hit) =
            floating_thumb_actions(ui, preview, ("native-thumb-act", &theme.id), &acts)
        {
            act_clicked = true;
            match acts[hit].0 {
                Icon::Pencil => out.push(Do::OpenThemeStudio(Some(theme.id.clone()))),
                Icon::Download => out.push(Do::ExportNativeTheme(theme.id.clone())),
                Icon::Refresh => {
                    if let Some(url) = &theme.source_url {
                        out.push(Do::ReloadTheme(url.clone()));
                    }
                }
                Icon::Trash => out.push(delete_theme_card(theme, snapshot)),
                _ => {}
            }
        }
    }

    // Clean 2-line footer: full name + active check on line 1,
    // avatar/author/Built-in left + 3-dot palette swatches right on line 2.
    let fx = rect.left() + pad + 2.0;
    let fw = (rect.width() - pad * 2.0 - 4.0).max(40.0);
    let check_w = if active { 18.0 } else { 0.0 };
    let title = line(
        ui,
        &theme.name,
        theme::semibold(14.0),
        palette.text,
        fw - check_w,
    );
    let title_y = preview.bottom() + 10.0;
    let title_rect = Rect::from_min_size(pos2(fx, title_y), title.size());
    full_on_hover(
        ui,
        &title,
        title_rect,
        egui::Id::new(("native-title", &theme.id)),
        &theme.name,
    );
    ui.painter().galley(title_rect.min, title, palette.text);
    if active {
        let cr =
            Rect::from_center_size(pos2(fx + fw - 7.0, title_rect.center().y), vec2(14.0, 14.0));
        Icon::Check
            .image(super::ui_accent(palette), 14.0)
            .paint_at(ui, cr);
    }

    let sub_y = title_rect.bottom() + 5.0;
    let row2_cy = sub_y + 8.0;
    paint_theme_swatches(
        ui,
        palette,
        fx + fw,
        row2_cy,
        native_swatches(theme, app_dark),
    );

    let notes_tip = match &theme.compat {
        CompatBadge::VisualImportSimplified { notes } if !notes.is_empty() => Some(notes),
        _ => None,
    };
    let left_budget =
        (fw - SWATCH_STRIP_W - 8.0 - if notes_tip.is_some() { 18.0 } else { 0.0 }).max(40.0);
    let creator_key = theme.source_url.as_deref().unwrap_or(theme.id.as_str());
    let creator_id = creators_idx.and_then(|ci| ci.creator_for_theme(creator_key));
    let mut author_clicked = false;
    let sub_end_x = if editable
        && let Some(handle) = creator_id
            .and_then(|cid| creators_idx.and_then(|ci| ci.display_handle_for(cid)))
            .or_else(|| theme.author.as_deref().and_then(author::format_handle))
    {
        let av_sz = 16.0;
        let av_rect = Rect::from_center_size(pos2(fx + av_sz * 0.5, row2_cy), vec2(av_sz, av_sz));
        let av_url = creator_id.and_then(|cid| creators_idx.and_then(|ci| ci.avatar_for(cid)));
        creators::paint_author_avatar(
            ui,
            palette,
            av_rect,
            av_url,
            &handle,
            creator_id.is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
            art,
        );
        let tx = av_rect.right() + 6.0;
        let sg = line(
            ui,
            &handle,
            theme::regular(11.5),
            palette.dim,
            (left_budget - av_sz - 6.0).max(20.0),
        );
        let sr = Rect::from_min_size(pos2(tx, row2_cy - sg.size().y * 0.5), sg.size());
        ui.painter().galley(sr.min, sg, palette.dim);
        if let Some(cid) = creator_id {
            let hit = Rect::from_min_max(
                pos2(av_rect.left(), av_rect.top().min(sr.top())),
                pos2(sr.right(), av_rect.bottom().max(sr.bottom())),
            );
            let lr = ui
                .interact(
                    hit,
                    egui::Id::new(("native-author", &theme.id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("View creator profile");
            if lr.hovered() {
                ui.painter().line_segment(
                    [pos2(sr.left(), sr.bottom()), pos2(sr.right(), sr.bottom())],
                    Stroke::new(1.0, palette.dim),
                );
            }
            if lr.clicked() {
                author_clicked = true;
                *open_creator_id = Some(cid.clone());
            }
        }
        sr.right()
    } else {
        let subtitle = if !editable { "Built-in" } else { "Custom" };
        let sg = line(ui, subtitle, theme::regular(11.5), palette.dim, left_budget);
        let sr = Rect::from_min_size(pos2(fx, row2_cy - sg.size().y * 0.5), sg.size());
        ui.painter().galley(sr.min, sg, palette.dim);
        sr.right()
    };

    if let Some(notes) = notes_tip {
        let ir = Rect::from_center_size(pos2(sub_end_x + 10.0, row2_cy), vec2(13.0, 13.0));
        Icon::Info.image(palette.dim, 12.0).paint_at(ui, ir);
        ui.interact(
            ir,
            egui::Id::new(("native-compat", &theme.id)),
            Sense::hover(),
        )
        .on_hover_text(notes.join("\n"));
    }

    if resp.clicked() && !act_clicked && !author_clicked {
        if theme.id == presets::DEFAULT_ID || active {
            out.push(Do::SetNativeTheme(None));
        } else {
            out.push(Do::SetNativeTheme(Some(theme.id.clone())));
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &theme.name));
}

/// What the trash button of a theme card asks for.
fn delete_theme_card(theme: &NativeTheme, snapshot: Option<&LunaSnapshot>) -> Do {
    // A "Save as new" copy keeps the address, and is deleted on its own.
    let imported = theme.id.starts_with("luna:");
    let luna_url = theme
        .source_url
        .as_deref()
        .filter(|_| imported)
        .and_then(|url| {
            let id = themes::identity(url);
            snapshot.and_then(|s| {
                s.themes
                    .iter()
                    .find(|th| themes::identity(&th.url) == id)
                    .map(|th| th.url.clone())
            })
        });
    match luna_url {
        Some(url) => Do::UninstallTheme(url),
        None => Do::DeleteNativeTheme(theme.id.clone()),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_community_grid(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Index,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    tview: &ThemesView,
    indices: &[usize],
    field: &InstallField,
    native: Option<NativeThemesCtx<'_>>,
    now: i64,
    active_sort: Sort,
    shelf: &'static str,
    anchors: &mut scroll_anchor::AnchorPass,
    open_creator_id: &mut Option<AuthorId>,
    out: &mut Vec<Do>,
) {
    let done = out.len();
    let span = grid_cols(
        ui,
        indices.len(),
        THEME_CARD_MIN_W,
        3,
        THEME_CARD_H,
        |ui, i, rect| {
            let idx = indices[i];
            let Some(ct) = index.themes.get(idx) else {
                return;
            };
            let Some(cached) = tview.catalog_meta.get(idx) else {
                return;
            };
            community_theme_card(
                ui,
                palette,
                locale,
                snapshot,
                index,
                creators_idx,
                art,
                tview,
                ct,
                cached,
                field,
                native,
                now,
                active_sort,
                rect,
                open_creator_id,
                out,
            );
        },
    );
    if let Some((top, bottom)) = span {
        anchors.block(("theme-shelf", shelf), top, bottom, out.len() > done);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_luna_installed_grid(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Index,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    rows: &[&InstalledRowCache],
    field: &InstallField,
    native: Option<NativeThemesCtx<'_>>,
    now_s: f64,
    anchors: &mut scroll_anchor::AnchorPass,
    open_creator_id: &mut Option<AuthorId>,
    out: &mut Vec<Do>,
) {
    let placeholder = ThemeInfo {
        enabled: true,
        loading: true,
        ..ThemeInfo::default()
    };
    let done = out.len();
    let app_dark = preview_dark(ui, palette);
    let span = grid_cols(
        ui,
        rows.len(),
        THEME_CARD_MIN_W,
        3,
        THEME_CARD_H,
        |ui, i, rect| {
            let row = rows[i];
            let th = row
                .snapshot_idx
                .and_then(|idx| snapshot.themes.get(idx))
                .unwrap_or(&placeholder);
            let active = is_luna_theme_active(native, field, &row.id, &row.url, th.enabled, now_s);
            let resp = ui
                .interact(
                    rect,
                    egui::Id::new(("luna-my-theme-card", &row.id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let pointer_in = ui.rect_contains_pointer(rect);
            let fill = paint_card_box(
                ui,
                palette,
                rect,
                resp.hovered() || pointer_in,
                active,
                th.error.is_some(),
            );
            let pad = 10.0;
            let preview = Rect::from_min_size(
                pos2(rect.left() + pad, rect.top() + pad),
                vec2(rect.width() - pad * 2.0, THEME_THUMB_H),
            );
            let previews = row_previews(th, row.catalog_idx, index);
            paint_preview_isolated(ui, palette, preview, previews, th.loading, app_dark, fill);

            let mut act_clicked = false;
            if pointer_in || resp.has_focus() {
                let mut acts = vec![
                    (Icon::Refresh, "Reload theme"),
                    (Icon::Trash, "Delete theme"),
                ];
                if row.repo_link.is_some() {
                    acts.insert(0, (Icon::ExternalLink, "Open repository"));
                }
                if let Some(hit) =
                    floating_thumb_actions(ui, preview, ("luna-my-act", &row.id), &acts)
                {
                    act_clicked = true;
                    match acts[hit].0 {
                        Icon::ExternalLink => {
                            if let Some(link) = &row.repo_link {
                                out.push(Do::OpenUrl(link.clone()));
                            }
                        }
                        Icon::Refresh => out.push(Do::ReloadTheme(row.url.clone())),
                        Icon::Trash => out.push(Do::UninstallTheme(row.url.clone())),
                        _ => {}
                    }
                }
            }

            let fx = rect.left() + pad + 2.0;
            let fw = (rect.width() - pad * 2.0 - 4.0).max(40.0);
            let check_w = if active { 18.0 } else { 0.0 };
            let title = line(
                ui,
                &row.name,
                theme::semibold(14.0),
                palette.text,
                fw - check_w,
            );
            let title_y = preview.bottom() + 10.0;
            let title_rect = Rect::from_min_size(pos2(fx, title_y), title.size());
            ui.painter().galley(title_rect.min, title, palette.text);
            if active {
                let cr = Rect::from_center_size(
                    pos2(fx + fw - 7.0, title_rect.center().y),
                    vec2(14.0, 14.0),
                );
                Icon::Check
                    .image(super::ui_accent(palette), 14.0)
                    .paint_at(ui, cr);
            }

            let row2_cy = title_rect.bottom() + 13.0;
            if let Some(ps) = previews {
                let p = pick_preview_slot(ps, app_dark);
                paint_theme_swatches(
                    ui,
                    palette,
                    fx + fw,
                    row2_cy,
                    [p.window, p.sidebar, p.accent],
                );
            }

            let creator_id = creators_idx.creator_for_theme(&row.url);
            let author_handle = creator_id
                .and_then(|cid| creators_idx.display_handle_for(cid))
                .or_else(|| row.author.as_deref().and_then(author::format_handle));
            let sub_budget = (fw - SWATCH_STRIP_W - 8.0).max(30.0);
            let mut author_clicked = false;
            let sub = if let Some(handle) = author_handle {
                let av_sz = 16.0;
                let av_rect =
                    Rect::from_center_size(pos2(fx + av_sz * 0.5, row2_cy), vec2(av_sz, av_sz));
                let av_url = creator_id
                    .and_then(|cid| creators_idx.avatar_for(cid))
                    .or(row.author_ref.avatar.as_deref());
                creators::paint_author_avatar(
                    ui,
                    palette,
                    av_rect,
                    av_url,
                    &handle,
                    creator_id.is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
                    art,
                );
                let tx = av_rect.right() + 6.0;
                let sg = line(
                    ui,
                    &handle,
                    theme::regular(11.5),
                    palette.dim,
                    (sub_budget - av_sz - 6.0).max(20.0),
                );
                let sr = Rect::from_min_size(pos2(tx, row2_cy - sg.size().y * 0.5), sg.size());
                ui.painter().galley(sr.min, sg, palette.dim);
                if let Some(cid) = creator_id {
                    let hit = Rect::from_min_max(
                        pos2(av_rect.left(), av_rect.top().min(sr.top())),
                        pos2(sr.right(), av_rect.bottom().max(sr.bottom())),
                    );
                    let lr = ui
                        .interact(
                            hit,
                            egui::Id::new(("luna-my-theme-author", &row.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("View creator profile");
                    let clean_lbl = handle.trim_start_matches('@');
                    lr.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Link, true, clean_lbl)
                    });
                    if lr.hovered() {
                        ui.painter().line_segment(
                            [pos2(sr.left(), sr.bottom()), pos2(sr.right(), sr.bottom())],
                            Stroke::new(1.0, palette.dim),
                        );
                    }
                    if lr.clicked() {
                        author_clicked = true;
                        *open_creator_id = Some(cid.clone());
                    }
                }
                handle
            } else {
                let sg = line(ui, "Custom", theme::regular(11.5), palette.dim, sub_budget);
                let sr = Rect::from_min_size(pos2(fx, row2_cy - sg.size().y * 0.5), sg.size());
                ui.painter().galley(sr.min, sg, palette.dim);
                "Custom".to_string()
            };

            if resp.clicked() && !act_clicked && !author_clicked {
                out.push(Do::SetThemeEnabled(row.url.clone(), !active));
            }
            let tip = mode_note(locale, palette, previews);
            let mut said = vec![row.name.clone(), sub];
            if active {
                said.push("Active".into());
            }
            if let Some(n) = tip {
                said.push(n);
            }
            let label = said.join(", ");
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_str())
            });
        },
    );
    if let Some((top, bottom)) = span {
        anchors.block("luna-installed-themes", top, bottom, out.len() > done);
    }
}

/// Paints a theme preview isolated from active-theme polarity leakage:
/// picks `app_dark`, falls back to the styled opposite slot for single-mode
/// themes (`Tidal Light`), and uses calm neutral slate when `preview` is `None`.
pub(super) fn paint_preview_isolated(
    ui: &Ui,
    palette: &Palette,
    rect: Rect,
    preview: Option<&crate::ui::theme_preview::Previews>,
    loading: bool,
    app_dark: bool,
    card: Color32,
) {
    if let Some(p) = preview {
        let chosen = pick_preview_slot(p, app_dark);
        crate::ui::theme_preview::paint(ui, rect, chosen, card);
        return;
    }
    let radius = 8.0;
    let neutral_bg = if app_dark {
        Color32::from_rgb(28, 30, 36)
    } else {
        Color32::from_rgb(232, 234, 240)
    };
    let neutral_icon = if app_dark {
        Color32::from_rgb(120, 124, 138)
    } else {
        Color32::from_rgb(132, 136, 150)
    };
    ui.painter().rect_filled(rect, radius, neutral_bg);
    if loading {
        skeleton::paint(ui, palette, rect, radius);
    } else {
        Icon::Sparkles
            .image(neutral_icon, 22.0)
            .paint_at(ui, Rect::from_center_size(rect.center(), vec2(22.0, 22.0)));
    }
}

#[allow(clippy::too_many_arguments)]
fn community_theme_card(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Index,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    tview: &ThemesView,
    ct: &CatalogTheme,
    cached: &CatalogCardCache,
    field: &InstallField,
    native: Option<NativeThemesCtx<'_>>,
    now: i64,
    active_sort: Sort,
    rect: Rect,
    open_creator_id: &mut Option<AuthorId>,
    out: &mut Vec<Do>,
) {
    let id = &cached.id;
    let installed = tview
        .installed_by_id
        .get(id)
        .and_then(|&idx| snapshot.themes.get(idx));
    let now_s = ui.input(|i| i.time);
    let active = if native.is_some() {
        is_luna_theme_active(
            native,
            field,
            id,
            installed.map_or(ct.url.as_str(), |th| th.url.as_str()),
            installed.is_some_and(|th| th.enabled),
            now_s,
        )
    } else {
        installed.is_some_and(|th| shown_on_id(field, id, th.enabled, now_s))
            || field.theme_on.as_ref().is_some_and(|(on, at)| {
                now_s - at < OPTIMISTIC_SECS && on.as_deref() == Some(id.as_str())
            })
    };
    let resp = ui
        .interact(
            rect,
            egui::Id::new(("luna-theme-card", &ct.url)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let pointer_in = ui.rect_contains_pointer(rect);
    let fill = paint_card_box(
        ui,
        palette,
        rect,
        resp.hovered() || pointer_in,
        active,
        false,
    );
    let pad = 10.0;
    let preview = Rect::from_min_size(
        pos2(rect.left() + pad, rect.top() + pad),
        vec2(rect.width() - pad * 2.0, THEME_THUMB_H),
    );
    let previews = installed
        .and_then(|th| th.preview.as_deref())
        .or(ct.preview.as_deref());
    let app_dark = preview_dark(ui, palette);
    paint_preview_isolated(
        ui,
        palette,
        preview,
        previews,
        index.loading,
        app_dark,
        fill,
    );

    let note = mode_note(locale, palette, previews);
    if let Some(note) = &note {
        let text = line(
            ui,
            note,
            theme::regular(11.0),
            palette.text,
            preview.width() - 24.0,
        );
        let chip = Rect::from_min_size(
            pos2(
                preview.left() + 6.0,
                preview.bottom() - 6.0 - text.size().y - 6.0,
            ),
            text.size() + vec2(14.0, 6.0),
        );
        ui.painter().rect_filled(
            chip,
            chip.height() / 2.0,
            palette.surface.gamma_multiply(0.92),
        );
        ui.painter()
            .galley(chip.min + vec2(7.0, 3.0), text, palette.text);
    }

    // Floating top-right hover action overlay.
    let mut act_clicked = false;
    if pointer_in || resp.has_focus() {
        let mut acts: Vec<(Icon, &str)> = Vec::new();
        if cached.repo_link.is_some() {
            acts.push((Icon::ExternalLink, "Open repository"));
        }
        if installed.is_some() {
            acts.push((Icon::Refresh, "Reload theme"));
            acts.push((Icon::Trash, "Delete theme"));
        }
        if let Some(hit) = floating_thumb_actions(ui, preview, ("luna-comm-act", &ct.url), &acts) {
            act_clicked = true;
            match acts[hit].0 {
                Icon::ExternalLink => {
                    if let Some(link) = &cached.repo_link {
                        out.push(Do::OpenUrl(link.clone()));
                    }
                }
                Icon::Refresh => {
                    if let Some(th) = installed {
                        out.push(Do::ReloadTheme(th.url.clone()));
                    }
                }
                Icon::Trash => {
                    if let Some(th) = installed {
                        out.push(Do::UninstallTheme(th.url.clone()));
                    }
                }
                _ => {}
            }
        }
    }

    // Clean 2-line footer: Line 1 = full name + active check;
    // Line 2 = `[16px avatar] @author · ★ N · 3w ago` left + 3-dot swatches right.
    let fx = rect.left() + pad + 2.0;
    let fw = (rect.width() - pad * 2.0 - 4.0).max(40.0);
    let check_w = if active { 18.0 } else { 0.0 };
    let title = line(
        ui,
        &ct.name,
        theme::semibold(14.0),
        palette.text,
        fw - check_w,
    );
    let title_y = preview.bottom() + 10.0;
    let title_rect = Rect::from_min_size(pos2(fx, title_y), title.size());
    full_on_hover(
        ui,
        &title,
        title_rect,
        egui::Id::new(("luna-theme-title", &ct.url)),
        &ct.name,
    );
    ui.painter().galley(title_rect.min, title, palette.text);
    if active {
        let cr =
            Rect::from_center_size(pos2(fx + fw - 7.0, title_rect.center().y), vec2(14.0, 14.0));
        Icon::Check
            .image(super::ui_accent(palette), 14.0)
            .paint_at(ui, cr);
    }

    let row2_cy = title_rect.bottom() + 13.0;
    let swatches = if let Some(ps) = previews {
        let p = pick_preview_slot(ps, app_dark);
        Some([p.window, p.sidebar, p.accent])
    } else if ct.colors.len() >= 3 {
        Some([
            Color32::from_rgb(ct.colors[0][0], ct.colors[0][1], ct.colors[0][2]),
            Color32::from_rgb(ct.colors[1][0], ct.colors[1][1], ct.colors[1][2]),
            Color32::from_rgb(ct.colors[2][0], ct.colors[2][1], ct.colors[2][2]),
        ])
    } else {
        None
    };
    let swatch_reserve = if let Some(sw) = swatches {
        paint_theme_swatches(ui, palette, fx + fw, row2_cy, sw);
        SWATCH_STRIP_W + 8.0
    } else {
        0.0
    };

    let meta_right = fx + (fw - swatch_reserve).max(40.0);
    let mut cur_x = fx;
    let font = theme::regular(11.5);
    let creator_id = creators_idx.creator_for_theme(&ct.url);
    let author_text = creator_id
        .and_then(|cid| creators_idx.display_handle_for(cid))
        .or_else(|| author::format_handle(&ct.author));
    let stars_text = cached.stars_short.as_ref().map(|s| format!("★ {s}"));
    let age_text = ct
        .updated
        .and_then(|ts| compact_age(now, ts).map(|a| (a, ts)));
    let mut author_clicked = false;
    let mut sub_parts: Vec<String> = Vec::new();

    if let Some(a_handle) = author_text.as_deref() {
        sub_parts.push(a_handle.to_string());
        let av_sz = 16.0;
        let av_rect =
            Rect::from_center_size(pos2(cur_x + av_sz * 0.5, row2_cy), vec2(av_sz, av_sz));
        let av_url = creator_id
            .and_then(|cid| creators_idx.avatar_for(cid))
            .or(cached.author_ref.avatar.as_deref());
        creators::paint_author_avatar(
            ui,
            palette,
            av_rect,
            av_url,
            a_handle,
            creator_id.is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
            art,
        );
        let tx = av_rect.right() + 6.0;
        let reserve = if stars_text.is_some() || age_text.is_some() {
            54.0
        } else {
            0.0
        };
        let max_aw = (meta_right - tx - reserve).max((meta_right - tx).min(80.0));
        let ag = line(ui, a_handle, font.clone(), palette.dim, max_aw.max(20.0));
        let ar = Rect::from_min_size(pos2(tx, row2_cy - ag.size().y * 0.5), ag.size());
        ui.painter().galley(ar.min, ag, palette.dim);
        if let Some(cid) = creator_id {
            let hit = Rect::from_min_max(
                pos2(av_rect.left(), av_rect.top().min(ar.top())),
                pos2(ar.right(), av_rect.bottom().max(ar.bottom())),
            );
            let lr = ui
                .interact(
                    hit,
                    egui::Id::new(("luna-theme-author", &ct.url)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("View creator profile");
            let clean_lbl = a_handle.trim_start_matches('@');
            lr.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, clean_lbl));
            if lr.hovered() {
                ui.painter().line_segment(
                    [pos2(ar.left(), ar.bottom()), pos2(ar.right(), ar.bottom())],
                    Stroke::new(1.0, palette.dim),
                );
            }
            if lr.clicked() {
                author_clicked = true;
                *open_creator_id = Some(cid.clone());
            }
        }
        cur_x = ar.right();
    }

    let mut tokens: Vec<(String, Option<i64>)> = Vec::with_capacity(2);
    if active_sort == Sort::Updated {
        if let Some((a, ts)) = &age_text {
            tokens.push((a.clone(), Some(*ts)));
        }
        if let Some(s) = &stars_text {
            tokens.push((s.clone(), None));
        }
    } else {
        if let Some(s) = &stars_text {
            tokens.push((s.clone(), None));
        }
        if let Some((a, ts)) = &age_text {
            tokens.push((a.clone(), Some(*ts)));
        }
    }
    let sep_w = ui
        .painter()
        .layout_no_wrap(" · ".into(), font.clone(), palette.dim)
        .size()
        .x;
    for (tok, ts_opt) in tokens {
        sub_parts.push(tok.clone());
        let needs_sep = cur_x > fx + 1.0;
        let tg = ui.painter().layout_no_wrap(tok, font.clone(), palette.dim);
        let needed = (if needs_sep { sep_w } else { 0.0 }) + tg.size().x;
        if cur_x + needed > meta_right + 1.0 {
            continue;
        }
        if needs_sep {
            let sg = ui
                .painter()
                .layout_no_wrap(" · ".into(), font.clone(), palette.dim);
            ui.painter()
                .galley(pos2(cur_x, row2_cy - sg.size().y * 0.5), sg, palette.dim);
            cur_x += sep_w;
        }
        let tr = Rect::from_min_size(pos2(cur_x, row2_cy - tg.size().y * 0.5), tg.size());
        ui.painter().galley(tr.min, tg, palette.dim);
        if let Some(ts) = ts_opt {
            ui.interact(
                tr,
                egui::Id::new(("luna-theme-date", &ct.url)),
                Sense::hover(),
            )
            .on_hover_text(exact_date_tooltip(now, ts));
        }
        cur_x = tr.right();
    }

    if sub_parts.is_empty() {
        let sg = line(
            ui,
            "Community",
            font,
            palette.dim,
            (meta_right - fx).max(20.0),
        );
        ui.painter()
            .galley(pos2(fx, row2_cy - sg.size().y * 0.5), sg, palette.dim);
        sub_parts.push("Community".to_string());
    }
    let sub = sub_parts.join(" · ");

    // Clicking the card toggles/applies the theme in 1 click.
    if resp.clicked() && !act_clicked && !author_clicked {
        let target_url = installed.map_or_else(|| ct.url.clone(), |th| th.url.clone());
        if active {
            out.push(Do::SetThemeEnabled(target_url, false));
        } else {
            out.push(Do::ApplyTheme(
                target_url,
                snapshot
                    .themes
                    .iter()
                    .filter(|th| th.enabled && themes::identity(&th.url) != *id)
                    .map(|th| th.url.clone())
                    .collect(),
                installed.is_some(),
            ));
        }
    }

    let mut said = vec![ct.name.clone(), sub];
    if active {
        said.push("Active".into());
    }
    if let Some(n) = note {
        said.push(n);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, said.join(", ")));
}

const OPTIMISTIC_SECS: f64 = 5.0;

fn shown_on_id(field: &InstallField, id: &str, enabled: bool, now: f64) -> bool {
    match &field.theme_on {
        Some((on, at)) if now - at < OPTIMISTIC_SECS => on.as_deref() == Some(id),
        _ => enabled,
    }
}

fn is_luna_theme_active(
    native: Option<NativeThemesCtx<'_>>,
    field: &InstallField,
    id: &str,
    url: &str,
    enabled: bool,
    now: f64,
) -> bool {
    if let Some(nt) = native {
        if let Some(imported) = nt.store.imported_by_source_url(url) {
            return nt.active_id == Some(imported.id.as_str());
        }
        return false;
    }
    shown_on_id(field, id, enabled, now)
}

fn row_previews<'a>(
    th: &'a ThemeInfo,
    catalog_idx: Option<usize>,
    index: &'a Index,
) -> Option<&'a crate::ui::theme_preview::Previews> {
    th.preview.as_deref().or_else(|| {
        catalog_idx
            .and_then(|i| index.themes.get(i))
            .and_then(|c| c.preview.as_deref())
    })
}

fn settle_optimistic(field: &mut InstallField, snapshot: &LunaSnapshot, now: f64) {
    if let Some((id, at)) = &field.theme_on {
        let on: Vec<String> = snapshot
            .themes
            .iter()
            .filter(|th| th.enabled)
            .map(|th| themes::identity(&th.url))
            .collect();
        let agrees = match id {
            Some(id) => on.len() == 1 && on[0] == *id,
            None => on.is_empty(),
        };
        if agrees || now - at >= OPTIMISTIC_SECS {
            field.theme_on = None;
        }
    }
    if let Some((id, _, at)) = &field.theme_added {
        let loaded = snapshot
            .themes
            .iter()
            .any(|th| themes::identity(&th.url) == *id && !th.loading);
        if (loaded && now - at >= 3.0) || now - at >= 30.0 {
            field.theme_added = None;
        }
    }
}

#[allow(dead_code)]
pub(super) fn theme_label(th: &ThemeInfo, index: &Index) -> (String, Option<String>) {
    let id = themes::identity(&th.url);
    let listed = index.themes.iter().find(|c| themes::identity(&c.url) == id);
    let (from_url, owner) = themes::name_from_url(&th.url);
    let name = th
        .name
        .clone()
        .or_else(|| listed.map(|c| c.name.clone()))
        .unwrap_or(from_url);
    let author = th
        .author
        .clone()
        .or_else(|| listed.map(|c| c.author.clone()))
        .or(owner);
    (name, author)
}

// ------------------------------------------------------------ Unified Top Nav

/// Unified navigation row: neutral segmented pill nav `[Plugins | Store |
/// Themes | Settings]` + custom tabs on the left, compact search pill +
/// contextual action buttons (`+ Install`, `+ Import` + `Customize`) on the right.
pub(super) fn nav_bar(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    if let Some(active_id) = &page.active_custom_tab
        && !snapshot.custom_tabs.iter().any(|ct| ct.id == *active_id)
    {
        page.active_custom_tab = None;
    }

    let save_scroll = |ctx: &egui::Context, page: &mut PageState| {
        let off = scroll_anchor::offset(ctx);
        if let Some(id) = &page.active_custom_tab {
            page.custom_scrolls.insert(id.clone(), off);
        } else {
            page.scrolls[page.tab as usize] = off;
        }
    };

    let searchable = page.active_custom_tab.is_none()
        && matches!(page.tab, Tab::Plugins | Tab::Store | Tab::Themes);

    let track_r = super::pill_track_radius();
    let tile_r = super::pill_tile_radius();
    let track_fill = super::pill_track_fill(palette);
    let tile_fill = super::pill_active_fill(palette);
    let track_stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, palette.hairline()));

    let mut right_beside = false;
    let full = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.spacing_mut().item_spacing.y = 10.0;

        // Segmented pill track (ZERO bottom underlines).
        let track = Frame::new()
            .fill(track_fill)
            .stroke(track_stroke)
            .corner_radius(track_r)
            .inner_margin(Margin::same(3))
            .show(ui, |ui| {
                // Tabs a narrow page has no room for go on a second line.
                ui.set_max_width(full - 6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    for (choice, label) in [
                        (Tab::Plugins, t("Plugins")),
                        (Tab::Store, "Store".to_string()),
                        (Tab::Themes, t("Themes")),
                        (Tab::Settings, t("Settings")),
                    ] {
                        let selected = page.active_custom_tab.is_none() && page.tab == choice;
                        let col = if selected {
                            palette.text
                        } else {
                            palette.secondary
                        };
                        let font = if selected {
                            theme::semibold(13.0)
                        } else {
                            theme::medium(13.0)
                        };
                        let galley = ui.painter().layout_no_wrap(label.clone(), font, col);
                        let size = vec2(galley.size().x + 26.0, 30.0);
                        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if resp.hovered() {
                            ui.painter()
                                .rect_filled(rect, tile_r, super::pill_hover_fill(palette));
                        }
                        ui.painter().galley(
                            pos2(
                                rect.center().x - galley.size().x * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            col,
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                label.as_str(),
                            )
                        });
                        if resp.clicked() && !selected {
                            let ctx = ui.ctx();
                            save_scroll(ctx, page);
                            page.active_custom_tab = None;
                            page.tab = choice;
                            page.search.clear();
                            if choice != Tab::Plugins {
                                page.drawer_plugin = None;
                            }
                            page.drawer_creator = None;
                            page.creator_return = None;
                            page.drawer_store_plugin = None;
                            scroll_anchor::reset(ctx);
                            scroll_anchor::goto(ctx, page.scrolls[choice as usize]);
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                    for ct in &snapshot.custom_tabs {
                        let selected = page.active_custom_tab.as_deref() == Some(ct.id.as_str());
                        let col = if selected {
                            palette.text
                        } else {
                            palette.secondary
                        };
                        let font = if selected {
                            theme::semibold(13.0)
                        } else {
                            theme::medium(13.0)
                        };
                        let galley = ui.painter().layout_no_wrap(ct.label.clone(), font, col);
                        let size = vec2(galley.size().x + 24.0, 30.0);
                        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if resp.hovered() {
                            ui.painter()
                                .rect_filled(rect, tile_r, super::pill_hover_fill(palette));
                        }
                        ui.painter().galley(
                            pos2(
                                rect.center().x - galley.size().x * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            col,
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                ct.label.as_str(),
                            )
                        });
                        if resp.clicked() && !selected {
                            let ctx = ui.ctx();
                            save_scroll(ctx, page);
                            page.active_custom_tab = Some(ct.id.clone());
                            page.search.clear();
                            page.drawer_plugin = None;
                            page.drawer_creator = None;
                            page.creator_return = None;
                            page.drawer_store_plugin = None;
                            let next_scroll =
                                page.custom_scrolls.get(&ct.id).copied().unwrap_or(0.0);
                            scroll_anchor::reset(ctx);
                            scroll_anchor::goto(ctx, next_scroll);
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
            });

        let room = full - track.response.rect.width() - 12.0;
        let inline_min_w = if page.tab == Tab::Themes {
            390.0
        } else {
            280.0
        };
        if searchable && room >= inline_min_w {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                nav_actions(ui, palette, page, out);
                page_search(ui, palette, locale, page, 230.0);
            });
            right_beside = true;
        }
    });

    if searchable && !right_beside {
        ui.add_space(10.0);
        let action_reserve = if page.tab == Tab::Themes {
            210.0
        } else {
            112.0
        };
        // Too narrow for both: the buttons go under the search field.
        let beside = full - action_reserve >= 140.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let width = if beside {
                ui.available_width() - action_reserve
            } else {
                ui.available_width()
            };
            page_search(ui, palette, locale, page, width);
            if beside {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    nav_actions(ui, palette, page, out);
                });
            }
        });
        if !beside {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    nav_actions(ui, palette, page, out);
                });
            });
        }
    }
}

fn nav_actions(ui: &mut Ui, palette: &Palette, page: &mut PageState, out: &mut Vec<Do>) {
    match page.tab {
        Tab::Plugins | Tab::Store => {
            let open = super::install_strip_visible(page);
            let r = nav_action_btn(
                ui,
                palette,
                Some(Icon::Plus),
                "Install",
                "+ Install",
                true,
                open,
            );
            if r.clicked() {
                page.install_open = !open;
                if !page.install_open {
                    page.install.error = None;
                }
            }
        }
        Tab::Themes => {
            if nav_action_btn(ui, palette, None, "Customize", "Customize", true, false).clicked() {
                out.push(Do::OpenThemeStudio(None));
            }
            let open = super::install_strip_visible(page);
            if nav_action_btn(
                ui,
                palette,
                Some(Icon::Plus),
                "Import",
                "+ Import",
                false,
                open,
            )
            .clicked()
            {
                page.install_open = !open;
                if !page.install_open {
                    page.install.error = None;
                }
            }
        }
        Tab::Settings => {}
    }
}

fn nav_action_btn(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    accessible: &str,
    primary: bool,
    active: bool,
) -> egui::Response {
    let radius = super::button_corner_radius();
    let (fill, hover, ink) = if primary {
        (
            palette.text,
            palette.text.gamma_multiply(0.86),
            palette.window,
        )
    } else if active {
        (palette.surface_active, palette.surface_active, palette.text)
    } else {
        (palette.surface, palette.surface_hover, palette.text)
    };
    let font = if primary {
        theme::semibold(13.0)
    } else {
        theme::medium(13.0)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let icon_w = if icon.is_some() { 18.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 24.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    ui.painter()
        .rect_filled(rect, radius, if resp.hovered() { hover } else { fill });
    if !primary {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, palette.hairline()),
            egui::StrokeKind::Inside,
        );
    }
    let content_w = galley.size().x + icon_w;
    let mut x = rect.center().x - content_w * 0.5;
    if let Some(ic) = icon {
        ic.image(ink, 14.0).paint_at(
            ui,
            Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(14.0, 14.0)),
        );
        x += icon_w;
    }
    ui.painter().galley(
        pos2(x, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, accessible));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn page_search(ui: &mut Ui, palette: &Palette, locale: Locale, page: &mut PageState, max: f32) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let hint = if page.tab == Tab::Themes {
        t("Search themes...")
    } else {
        t("Search plugins...")
    };
    widgets::search_field_as(
        ui,
        palette,
        locale,
        egui::Id::new("luna-page-search"),
        &mut page.search,
        &hint,
        ui.available_width().min(max),
        widgets::STORE_SEARCH,
    );
}

/// What the Plugins tab says under "You have no plugins installed!".
pub(super) fn find_hint(locale: Locale) -> String {
    gettext(locale, "Find some in the Plugin Store.").into_owned()
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn view_keys_invalidate_when_index_metadata_changes() {
        let snap = LunaSnapshot::default();
        let now = 1_700_000_000_i64;
        let base = Arc::new(Index::default());
        let t_base = themes_view_key(&snap, &base, "", Sort::Updated, Locale::English, now, None);
        let s_base = view_key(&snap, &base, "", Sort::Updated, now);
        assert_eq!(
            themes_view_key(&snap, &base, "", Sort::Updated, Locale::English, now, None),
            t_base
        );
        assert_eq!(view_key(&snap, &base, "", Sort::Updated, now), s_base);

        let fetched = Arc::new(Index {
            fetched_at: Some(now),
            ..Index::default()
        });
        assert_ne!(
            themes_view_key(
                &snap,
                &fetched,
                "",
                Sort::Updated,
                Locale::English,
                now,
                None
            ),
            t_base
        );
        assert_ne!(view_key(&snap, &fetched, "", Sort::Updated, now), s_base);

        let loading = Arc::new(Index {
            loading: true,
            ..Index::default()
        });
        assert_ne!(
            themes_view_key(
                &snap,
                &loading,
                "",
                Sort::Updated,
                Locale::English,
                now,
                None
            ),
            t_base
        );
        assert_ne!(view_key(&snap, &loading, "", Sort::Updated, now), s_base);

        let with_theme = Arc::new(Index {
            themes: vec![CatalogTheme::default()],
            ..Index::default()
        });
        assert_ne!(
            themes_view_key(
                &snap,
                &with_theme,
                "",
                Sort::Updated,
                Locale::English,
                now,
                None
            ),
            t_base
        );
        assert_ne!(view_key(&snap, &with_theme, "", Sort::Updated, now), s_base);

        let mut plugins = HashMap::new();
        plugins.insert("https://example.test/p".into(), PluginDates::default());
        let with_plugin = Arc::new(Index {
            plugins,
            ..Index::default()
        });
        assert_ne!(
            themes_view_key(
                &snap,
                &with_plugin,
                "",
                Sort::Updated,
                Locale::English,
                now,
                None
            ),
            t_base
        );
        assert_ne!(
            view_key(&snap, &with_plugin, "", Sort::Updated, now),
            s_base
        );
    }
}

#[cfg(test)]
mod theme_card_tests {
    use super::*;

    #[test]
    fn the_trash_button_of_a_saved_copy_deletes_the_copy() {
        let url = "https://example.com/ocean.css";
        let snapshot = LunaSnapshot {
            themes: vec![crate::luna::ThemeInfo {
                url: url.into(),
                ..Default::default()
            }],
            ..LunaSnapshot::default()
        };
        let mut theme = NativeTheme {
            id: "user:ocean-copy".into(),
            source_url: Some(url.into()),
            ..NativeTheme::default()
        };
        assert_eq!(
            delete_theme_card(&theme, Some(&snapshot)),
            Do::DeleteNativeTheme("user:ocean-copy".into())
        );
        theme.id = "luna:ocean".into();
        assert_eq!(
            delete_theme_card(&theme, Some(&snapshot)),
            Do::UninstallTheme(url.into())
        );
    }

    #[test]
    fn a_store_theme_is_not_applied_while_a_saved_copy_of_it_is() {
        let url = "https://example.com/ocean.css";
        let mut store = NativeThemeStore::default();
        for id in ["user:ocean-copy", "luna:ocean"] {
            store
                .save(NativeTheme {
                    id: id.into(),
                    source_url: Some(url.into()),
                    ..NativeTheme::default()
                })
                .unwrap();
            let native = NativeThemesCtx {
                store: &store,
                active_id: Some(id),
            };
            let field = InstallField::default();
            let tid = themes::identity(url);
            assert_eq!(
                is_luna_theme_active(Some(native), &field, &tid, url, false, 0.0),
                id == "luna:ocean",
                "{id}"
            );
        }
    }
}
