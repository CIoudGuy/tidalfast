//! Settings -> Plugins: TidaLuna's settings hub, drawn natively with a clean
//! neutral tonal aesthetic honoring active `Palette` and `NativeTheme`.
//! Submodules handle the `Store`/`Themes` views (`plugins_store.rs`), the
//! right-side `Plugin Settings` slide-over drawer (`plugins_drawer.rs`), and
//! the minimal `Settings` tab (`plugins_settings.rs`).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui,
    UiBuilder, Vec2, pos2, vec2,
};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::luna::import::ImportScan;
use crate::luna::{
    DevLog, Luna, LunaSnapshot, PluginInfo, PluginStatus, SETTINGS_RETRY, SettingValue,
    SettingsMeta, SettingsNode, StoreInfo, StorePlugin, ThemeInfo,
};
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

use super::{scroll_anchor, skeleton, typing, widgets};

#[path = "plugins_creators.rs"]
mod creators;
#[path = "plugins_drawer.rs"]
mod drawer;
#[cfg(any(test, feature = "demo"))]
#[path = "plugins_fixture.rs"]
mod fixture;
#[path = "plugins_settings.rs"]
mod settings_tab;
#[path = "plugins_store.rs"]
mod store;

use crate::luna::author::{self, AuthorId};
use crate::plugins::store_index::{self, Index};
use drawer::DrawerView;
use settings_tab::DevLogFilter;
use store::{Sort, StoreSubTab, StoreView, ThemeStyleFilter, ThemesSubTab, ThemesView};

/// Context passed from the live app into the Themes tab so built-in and
/// custom Native Themes render alongside the TidaLuna community catalogue.
/// `None` in headless unit tests (`plugins_tests.rs`).
#[derive(Clone, Copy)]
pub(super) struct NativeThemesCtx<'a> {
    pub(super) store: &'a crate::native_theme::NativeThemeStore,
    pub(super) active_id: Option<&'a str>,
}

/// Precomputed per-plugin card metadata for the Plugins tab.
struct PluginCardCache {
    display_name: String,
    author_ref: AuthorRef,
    desc: Option<String>,
    compat: Option<crate::luna::CompatNote>,
    repo_link: Option<String>,
}

#[derive(Default)]
struct PluginsView {
    key: u64,
    cards: Vec<PluginCardCache>,
}

/// Cached sorted developer log indices `(plugin_idx, log_idx)` for Settings tab.
#[derive(Default)]
struct DevLogView {
    key: (u64, bool, usize, usize),
    total: usize,
    entries: Vec<(Option<usize>, usize)>,
}

/// Primary navigation tabs.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Tab {
    #[default]
    Plugins,
    Store,
    Themes,
    Settings,
}

/// Filter pills on the Plugins tab.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum PluginFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    Errors,
}

#[derive(Default)]
enum ImportState {
    #[default]
    Idle,
    Scanning(Receiver<Result<ImportScan, String>>),
    Ready {
        scan: ImportScan,
        picked: Vec<bool>,
        add_stores: bool,
    },
    Failed(String),
    Done(String),
}

/// Collapsible URL install / import strip state.
#[derive(Default)]
struct InstallField {
    value: String,
    /// When the value last changed (egui time), until it is acted on.
    changed_at: Option<f64>,
    /// A plugin install waiting for its outcome: (url, outcomes seen).
    pending: Option<(String, u64)>,
    success: Option<(String, f64)>,
    error: Option<String>,
    /// A theme just added from the field: (identity, url, when).
    theme_added: Option<(String, String, f64)>,
    /// Optimistic theme switch state in headless/non-native mode.
    theme_on: Option<(Option<String>, f64)>,
}

#[derive(Clone, PartialEq, Debug)]
enum Confirm {
    Import(PathBuf),
    Reset,
    /// Put this plugin back to its defaults (by name).
    ResetPlugin(String),
    /// Uninstall this plugin after asking (by name).
    UninstallPlugin(String),
}

/// The page's own state, kept in egui's memory (nothing to persist).
#[derive(Default)]
struct PageState {
    tab: Tab,
    store_sub: StoreSubTab,
    themes_sub: ThemesSubTab,
    theme_style_filter: ThemeStyleFilter,
    search: String,
    /// Whether the collapsible `+ Install` / `+ Import` URL strip is toggled open.
    install_open: bool,
    install: InstallField,
    import: ImportState,
    /// Per-store auto-retry state (completion time and capped exponential backoff).
    store_retries: StoreRetryState,
    /// Where each tab was scrolled to when the page left it, by [`Tab`].
    scrolls: [f32; 4],
    /// Plugin-registered custom tab currently open, if any.
    active_custom_tab: Option<String>,
    /// Scroll offset remembered per plugin-registered custom tab id.
    custom_scrolls: HashMap<String, f32>,
    /// Active filter pill on the Plugins tab.
    plugin_filter: PluginFilter,
    /// Plugin currently open in the right-side slide-over drawer.
    drawer_plugin: Option<String>,
    /// Active sub-view inside the right-side drawer (`Settings` / `Permissions` / `Logs`).
    drawer_view: DrawerView,
    /// Creator currently open in the right-side Creator Profile drawer.
    drawer_creator: Option<AuthorId>,
    /// Active tab inside the Creator Profile drawer (`Plugins` / `Themes`).
    creator_tab: creators::CreatorTab,
    /// Optional return target for `<- Back` inside Creator Profile drawer.
    creator_return: Option<creators::CreatorReturn>,
    /// Store plugin URL currently open in the right-side Store Detail drawer.
    drawer_store_plugin: Option<String>,
    /// Cached cross-tab Creator Profile index.
    creators_index: Option<creators::CreatorIndex>,
    #[cfg(feature = "demo")]
    demo_creator_applied: bool,
    #[cfg(feature = "demo")]
    demo_store_drawer_applied: bool,
    /// Plugin name to scroll into view after jumping from Store.
    scroll_to_plugin: Option<String>,
    /// In-flight Store card installs/updates (`norm_url -> (outcomes_seen, started_at)`).
    store_pending: HashMap<String, (u64, f64)>,
    /// Inline Store card install errors (`norm_url -> message`).
    store_errors: HashMap<String, String>,
    /// Draft URL for the compact `Add store` input inside the Stores sub-view.
    add_store_url: String,
    /// Inline validation error for the compact `Add store` input.
    add_store_error: Option<String>,
    include_code: bool,
    import_path: String,
    confirm: Option<Confirm>,
    transfer_seen: u64,
    transfer: Option<Result<String, String>>,
    filter_draft: Option<String>,
    /// Developer log filter level segmented selector on Settings tab.
    dev_log_filter: DevLogFilter,
    /// Optional timestamp cutoff when user clicks `Clear` in the log console.
    dev_log_cleared_at: Option<std::time::SystemTime>,
    /// Draft path/URL for `Install dev plugin` on Settings tab.
    dev_plugin_path: String,
    /// Async folder picker receiver for `Install dev plugin`.
    dev_pick_rx: Option<Receiver<Option<PathBuf>>>,
    /// The developer log also lists debug lines.
    show_debug: bool,
    plugin_sort: Sort,
    theme_sort: Sort,
    /// What the Plugin Store tab lists, kept until its inputs change.
    view: Option<StoreView>,
    /// Cached Themes tab catalogue/installed lookup maps and sorted lists.
    themes_view: Option<ThemesView>,
    /// Cached Plugins tab metadata.
    plugins_view: Option<PluginsView>,
    /// Cached sorted developer log entries for the Settings tab.
    dev_log_view: Option<DevLogView>,
    /// Cached store-index snapshot keyed by monotonic `store_index::generation()`.
    index_cache: Option<(u64, Arc<Index>)>,
    /// The snapshot last copied from the runtime, and its version.
    cached: Option<(u64, Arc<LunaSnapshot>)>,
}

type Shared = Arc<Mutex<PageState>>;

/// What the user did on the page, applied after drawing.
#[derive(Clone, Debug, PartialEq)]
enum Do {
    Install(String),
    Update(String),
    InstallDev(String),
    Uninstall(String),
    SetEnabled(String, bool),
    Reload(String),
    /// Clear what the plugin stored and its permissions, and run it again.
    ResetPlugin(String),
    SetLiveReload(String, bool),
    #[allow(dead_code)]
    SetHideSettings(String, bool),
    AddStore(String),
    ReloadDevStore,
    RemoveStore(String),
    InstallTheme(String),
    /// Apply a theme: turn the listed others off, then enable or install it.
    ApplyTheme(String, Vec<String>, bool),
    /// Update every listed installed plugin.
    UpdateAll(Vec<String>),
    SetThemeEnabled(String, bool),
    SetAppTheme(crate::settings::ThemeChoice),
    ReloadTheme(String),
    UninstallTheme(String),
    Setting(String, String, SettingValue),
    OpenUrl(String),
    Toast(String),
    SetDevLog(DevLog),
    Export(bool),
    Import(PathBuf),
    ResetAll,
    ImportPlugin(String, bool, Option<serde_json::Value>),
    /// Take back "Always allow" for a program: plugin name, program path.
    RevokeProgram(String, String),
    RevokeAccountWrites(String),
    /// Take back a granted permission.
    RevokePermission(String, crate::luna::Access),
    /// Clear session-denied permissions for a plugin so it asks again.
    ClearDenied(String),
    /// Native Theme Engine actions.
    SetNativeTheme(Option<String>),
    OpenThemeStudio(Option<String>),
    ImportNativeThemeFile,
    ExportNativeTheme(String),
    DeleteNativeTheme(String),
}

pub(super) fn success_color(palette: &Palette) -> Color32 {
    if palette.dark {
        Color32::from_rgb(0x4c, 0xaf, 0x50)
    } else {
        Color32::from_rgb(0x16, 0x79, 0x4b)
    }
}

/// Calm neutral control accent on stock Default Dark/Light (matching TIDAL's
/// native controls), while preserving full themed accents whenever a custom or
/// native theme is active.
pub(crate) fn ui_accent(palette: &Palette) -> Color32 {
    if palette.themed || crate::native_theme::is_active() {
        palette.accent
    } else if palette.dark {
        Color32::from_rgb(228, 228, 231)
    } else {
        palette.text
    }
}

/// Contrasting ink/thumb color paired with [`ui_accent`].
pub(crate) fn on_ui_accent(palette: &Palette) -> Color32 {
    if palette.themed || crate::native_theme::is_active() {
        palette.on_accent
    } else if palette.dark {
        Color32::from_rgb(18, 18, 20)
    } else {
        Color32::WHITE
    }
}

/// Whether the Plugin Settings slide-over drawer was open on the previous UI pass.
pub(crate) fn drawer_open_last_pass(ctx: &egui::Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<u64>(egui::Id::new(drawer::DRAWER_OPEN_PASS_KEY))
            .is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr())
    })
}

/// Balanced column width so 2-col Plugins, 3-col Store, and 4-col Themes
/// breathe cleanly on wide windows and adapt down on narrower viewports.
const COLUMN_WIDTH: f32 = 1040.0;
const PLUGIN_GRID_MIN_W: f32 = 360.0;
const PLUGIN_GRID_ROW_H: f32 = 132.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    let full = ui.available_width();
    let width = full.min(COLUMN_WIDTH);
    let top_left = pos2(ui.cursor().left() + (full - width) / 2.0, ui.cursor().top());
    ui.scope_builder(
        UiBuilder::new().max_rect(Rect::from_min_size(top_left, vec2(width, f32::INFINITY))),
        |ui| {
            ui.set_width(width);
            page(app, ui);
        },
    );
}

fn page(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let t = |s: &'static str| gettext(locale, s).into_owned();
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        if theme::icon_button(
            ui,
            Icon::ChevronLeft,
            20.0,
            palette.secondary,
            palette.text,
            &t("Settings"),
        )
        .clicked()
        {
            app.actions.push(Action::Open(Page::Settings));
        }
        // Keep PAGE_TITLE DOM anchor hook intact so plugins can still read/style it.
        let title = t("Plugins");
        let shown = super::plugin_dom::text(crate::luna::dom_anchors::keys::PAGE_TITLE, &title);
        let color = super::plugin_dom::color(crate::luna::dom_anchors::keys::PAGE_TITLE)
            .unwrap_or(palette.text);
        let response = theme::text(ui, shown.as_ref(), theme::bold(26.0), color);
        super::plugin_dom::page_title(ui, &title, response.rect, true);
    });
    ui.add_space(18.0);
    if !app.settings.plugins.luna_enabled && app.plugins.luna.is_none() {
        note(
            ui,
            &t("TidaLuna plugins are off. Turn them on in Settings."),
            palette.secondary,
        );
        ui.add_space(20.0);
        let mut out = Vec::new();
        let native_ctx = NativeThemesCtx {
            store: &app.native_themes,
            active_id: app.settings.native_theme.as_deref(),
        };
        store::native_themes_standalone(ui, &palette, native_ctx, &mut out);
        apply_native_only(app, out);
        return;
    }
    if let Some(error) = &app.plugins.luna_error {
        note(
            ui,
            &format!("{} {error}", t("The plugin runtime could not start:")),
            palette.danger,
        );
    }
    let Some(runtime) = app.plugins.luna.clone() else {
        return;
    };
    let shared: Shared = ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_insert_with::<Shared>(
            egui::Id::new("luna-plugins-page"),
            Default::default,
        )
        .clone()
    });
    let Ok(mut page) = shared.lock() else {
        return;
    };
    let version = runtime.snapshot_version();
    let snapshot = match &page.cached {
        Some((v, s)) if *v == version => s.clone(),
        _ => {
            let s = Arc::new(runtime.snapshot());
            page.cached = Some((version, s.clone()));
            s
        }
    };
    let dir = app.dirs.luna_dir();
    let now = store_index::now_secs();
    let index_gen = store_index::generation();
    let index = match &page.index_cache {
        Some((g, cached)) if *g == index_gen => cached.clone(),
        _ => {
            let fresh = store_index::snapshot(&dir);
            let next_gen = store_index::generation();
            page.index_cache = Some((next_gen, fresh.clone()));
            fresh
        }
    };
    #[cfg(feature = "demo")]
    let (snapshot, index) = match fixture::demo(now) {
        Some((s, i)) => (Arc::new(s), Arc::new(i)),
        None => (snapshot, index),
    };
    if let Some(error) = &snapshot.runtime_error {
        note(ui, error, palette.danger);
    }
    if !page.store_retries.initialized {
        #[cfg(feature = "demo")]
        apply_demo_env(&mut page);
        runtime.look_for_updates();
    }
    match stores_to_load(&snapshot, &mut page.store_retries, now) {
        StoreLoad::Nothing => {}
        StoreLoad::Later(secs) => {
            let wait = std::time::Duration::from_secs(secs.max(1));
            ui.ctx().request_repaint_after(wait);
        }
        StoreLoad::All => {
            runtime.refresh_stores();
        }
        StoreLoad::Again(urls) => {
            urls.iter().for_each(|url| runtime.add_store(url));
        }
    }
    if stores_listed(&snapshot) {
        if store_index::due(now) {
            let ctx = ui.ctx().clone();
            let stores = snapshot
                .stores
                .iter()
                .filter(|s| !s.plugins.is_empty())
                .map(|s| store_index::ListedStore {
                    url: s.url.clone(),
                    plugins: s
                        .plugins
                        .iter()
                        .map(|p| store_index::Listed {
                            url: p.url.clone(),
                            file: p.file.clone(),
                            hash: p.hash.clone(),
                        })
                        .collect(),
                })
                .collect();
            let wake = ctx.clone();
            if store_index::refresh(&dir, stores, now, move || wake.request_repaint()) {
                page.index_cache = None;
                ctx.request_repaint();
            }
        }
    } else if index.themes.iter().any(|t| t.preview.is_none()) && store_index::themes_due(now) {
        // Community theme previews use raw GitHub links and do not depend on
        // plugin stores finishing first: start fetching them right away.
        let ctx = ui.ctx().clone();
        let wake = ctx.clone();
        if store_index::refresh_themes(&dir, now, move || wake.request_repaint()) {
            page.index_cache = None;
            ctx.request_repaint();
        }
    }
    let native_ctx = NativeThemesCtx {
        store: &app.native_themes,
        active_id: app.settings.native_theme.as_deref(),
    };
    let art = app.backend.art();
    let higher_modal_open = app.dialog.is_some()
        || app.has_pending_plugin_install()
        || app.plugins.pending_program().is_some()
        || app.plugins.pending_permission().is_some()
        || app.plugins.pending_message_box().is_some();
    let out = draw_with(
        ui,
        &palette,
        locale,
        &snapshot,
        &index,
        now,
        &mut page,
        Some(native_ctx),
        Some(art),
        higher_modal_open,
    );
    if page.tab == Tab::Plugins || page.drawer_plugin.is_some() || page.active_custom_tab.is_some()
    {
        app.plugins.settings_drawn = true;
    }
    let pending_install = page.install.pending.as_ref().map(|(url, _)| url.clone());
    for d in &out {
        match d {
            Do::AddStore(url) => page
                .store_retries
                .note_manual_request(url, snapshot.version, now),
            Do::RemoveStore(url) => page.store_retries.note_removed(url),
            _ => {}
        }
    }
    drop(page);
    apply(
        app,
        &runtime,
        &snapshot,
        &index,
        pending_install.as_deref(),
        out,
    );
}

#[cfg(feature = "demo")]
fn apply_demo_env(page: &mut PageState) {
    if let Ok(tab) = std::env::var("TIDALFAST_DEMO_LUNA_TAB") {
        page.tab = match tab.as_str() {
            "store" => Tab::Store,
            "themes" => Tab::Themes,
            "settings" => Tab::Settings,
            _ => Tab::Plugins,
        };
    }
    if let Ok(sub) = std::env::var("TIDALFAST_DEMO_LUNA_SUB") {
        match sub.to_ascii_lowercase().as_str() {
            "all" => page.store_sub = StoreSubTab::All,
            "new" => page.store_sub = StoreSubTab::New,
            "stores" => page.store_sub = StoreSubTab::Stores,
            "builtin" | "built-in" => page.themes_sub = ThemesSubTab::BuiltIn,
            "my" | "my-themes" => page.themes_sub = ThemesSubTab::MyThemes,
            "community" => page.themes_sub = ThemesSubTab::Community,
            _ => {}
        }
    }
    if let Ok(drawer_spec) = std::env::var("TIDALFAST_DEMO_LUNA_DRAWER") {
        let trimmed = drawer_spec.trim();
        if !trimmed.is_empty() {
            let (name, view) = match trimmed.rsplit_once(':') {
                Some((n, v))
                    if matches!(
                        v.to_ascii_lowercase().as_str(),
                        "settings" | "permissions" | "logs"
                    ) =>
                {
                    let dv = match v.to_ascii_lowercase().as_str() {
                        "permissions" => DrawerView::Permissions,
                        "logs" => DrawerView::Logs,
                        _ => DrawerView::Settings,
                    };
                    (n.trim(), dv)
                }
                _ => (trimmed, DrawerView::Settings),
            };
            if !name.is_empty() {
                page.tab = Tab::Plugins;
                page.drawer_plugin = Some(name.to_string());
                page.drawer_view = view;
            }
        }
    }
    if let Ok(add) = std::env::var("TIDALFAST_DEMO_LUNA_ADD")
        && let Some((url, at)) = add.rsplit_once('@')
        && let Ok(at) = at.parse::<f64>()
    {
        page.install.value = url.to_string();
        page.install.changed_at = Some(at - 0.5);
        page.install_open = true;
    }
}

#[cfg(feature = "demo")]
fn apply_demo_drawers(
    page: &mut PageState,
    snapshot: &LunaSnapshot,
    creators_idx: &creators::CreatorIndex,
) {
    if !page.demo_creator_applied
        && let Ok(spec) = std::env::var("TIDALFAST_DEMO_LUNA_CREATOR")
    {
        let trimmed = spec.trim();
        if !trimmed.is_empty() {
            let (query, tab) = match trimmed.rsplit_once(':') {
                Some((q, t)) if t.eq_ignore_ascii_case("plugins") => {
                    (q.trim(), Some(creators::CreatorTab::Plugins))
                }
                Some((q, t)) if t.eq_ignore_ascii_case("themes") => {
                    (q.trim(), Some(creators::CreatorTab::Themes))
                }
                _ => (trimmed, None),
            };
            if let Some(id) = creators_idx.find_by_query(query) {
                creators::open_creator(page, creators_idx, id, None);
                if let Some(t) = tab {
                    page.creator_tab = t;
                }
                page.demo_creator_applied = true;
            }
        } else {
            page.demo_creator_applied = true;
        }
    }
    if !page.demo_store_drawer_applied
        && let Ok(spec) = std::env::var("TIDALFAST_DEMO_LUNA_STORE_DRAWER")
    {
        let needle = spec.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            if let Some(found) = snapshot
                .stores
                .iter()
                .flat_map(|s| s.plugins.iter())
                .find(|p| {
                    p.name.as_deref().is_some_and(|n| {
                        n.eq_ignore_ascii_case(&needle) || n.to_ascii_lowercase().contains(&needle)
                    }) || p.url.eq_ignore_ascii_case(&needle)
                })
            {
                page.tab = Tab::Store;
                page.drawer_plugin = None;
                page.drawer_creator = None;
                page.drawer_store_plugin = Some(found.url.clone());
                page.demo_store_drawer_applied = true;
            }
        } else {
            page.demo_store_drawer_applied = true;
        }
    }
}

/// The whole page below the title; returns what the user did.
#[cfg(test)]
fn draw(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    now: i64,
    page: &mut PageState,
) -> Vec<Do> {
    draw_with(
        ui, palette, locale, snapshot, index, now, page, None, None, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_with(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Arc<Index>,
    now: i64,
    page: &mut PageState,
    native: Option<NativeThemesCtx<'_>>,
    art: Option<&crate::images::ArtLoader>,
    higher_modal_open: bool,
) -> Vec<Do> {
    let mut out = Vec::new();
    let mut anchors = scroll_anchor::start(ui);

    // Always resolve in-flight URL installs even while the strip is collapsed.
    let now_s = ui.input(|i| i.time);
    resolve_install(&mut page.install, snapshot, &mut out, locale, now_s);
    // Store installs can start in a drawer over any tab.
    store::reconcile_store_pending(page, snapshot, locale, now_s, &mut out);
    if !page.store_pending.is_empty() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }

    // Rebuild cached CreatorIndex only when snapshot/index/native changes.
    let c_key = creators::CreatorIndex::cache_key(snapshot, index, native);
    if page.creators_index.as_ref().is_none_or(|c| c.key != c_key) {
        page.creators_index = Some(creators::CreatorIndex::build(
            snapshot, index, native, c_key,
        ));
    }
    let Some(creators_idx) = page.creators_index.take() else {
        return out;
    };

    #[cfg(feature = "demo")]
    apply_demo_drawers(page, snapshot, &creators_idx);

    store::nav_bar(ui, palette, locale, snapshot, page, &mut out);

    // Collapsible inline URL install / theme import strip directly under nav.
    if page.active_custom_tab.is_none()
        && matches!(page.tab, Tab::Plugins | Tab::Store | Tab::Themes)
        && install_strip_visible(page)
    {
        ui.add_space(12.0);
        let width = ui.available_width();
        install_strip(
            ui,
            palette,
            locale,
            snapshot,
            page,
            page.tab == Tab::Themes,
            width,
            &mut out,
        );
    }

    ui.add_space(18.0);
    if let Some(custom_id) = page.active_custom_tab.as_deref()
        && let Some(ct) = snapshot.custom_tabs.iter().find(|t| t.id == custom_id)
    {
        custom_tab_view(ui, palette, locale, ct, &mut out);
        page.creators_index = Some(creators_idx);
        anchors.settle(ui);
        return out;
    }
    match page.tab {
        Tab::Plugins => plugins_tab(
            ui,
            palette,
            locale,
            snapshot,
            index,
            &creators_idx,
            art,
            now,
            page,
            &mut anchors,
            &mut out,
        ),
        Tab::Store => store::store_tab(
            ui,
            palette,
            locale,
            snapshot,
            index,
            &creators_idx,
            art,
            now,
            page,
            &mut anchors,
            &mut out,
        ),
        Tab::Themes => store::themes_tab(
            ui,
            palette,
            locale,
            snapshot,
            index,
            &creators_idx,
            art,
            now,
            page,
            &mut anchors,
            native,
            &mut out,
        ),
        Tab::Settings => settings_tab::draw(ui, palette, locale, snapshot, page, &mut out),
    }

    // Mutually exclusive right-side slide-over drawers (render cleanly over page).
    if page.drawer_creator.is_some() {
        creators::draw_creator_drawer(
            ui.ctx(),
            palette,
            locale,
            snapshot,
            &creators_idx,
            now,
            page,
            native,
            art,
            higher_modal_open,
            &mut out,
        );
    } else if page.drawer_store_plugin.is_some() {
        creators::draw_store_detail_drawer(
            ui.ctx(),
            palette,
            locale,
            snapshot,
            index,
            &creators_idx,
            now,
            page,
            art,
            higher_modal_open,
            &mut out,
        );
    } else if page.drawer_plugin.is_some() {
        drawer::draw(
            ui.ctx(),
            palette,
            locale,
            snapshot,
            &creators_idx,
            page,
            art,
            higher_modal_open,
            &mut out,
        );
    }

    page.creators_index = Some(creators_idx);
    anchors.settle(ui);
    out
}

fn custom_tab_view(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    tab: &crate::luna::CustomSettingsTab,
    out: &mut Vec<Do>,
) {
    card(ui, palette, false, |ui| {
        ui.horizontal(|ui| {
            theme::text(ui, &tab.label, theme::semibold(18.0), palette.text);
            if !tab.plugin.is_empty() {
                ui.add_space(8.0);
                caption(ui, &tab.plugin, palette.dim);
            }
        });
        ui.add_space(8.0);
        let mut changes = Vec::new();
        let mut links = Vec::new();
        for node in &tab.tree {
            settings_tree(
                ui,
                palette,
                locale,
                &tab.plugin,
                node,
                &mut changes,
                &mut links,
            );
        }
        for (id, value) in changes {
            out.push(Do::Setting(tab.plugin.clone(), id, value));
        }
        out.extend(links.into_iter().map(Do::OpenUrl));
    });
}

fn apply_native_only(app: &mut App, out: Vec<Do>) {
    for d in out {
        match d {
            Do::SetNativeTheme(id) => app.actions.push(Action::SetNativeTheme(id)),
            Do::OpenThemeStudio(id) => app.actions.push(Action::OpenThemeStudio(id)),
            Do::ImportNativeThemeFile => app.actions.push(Action::ImportNativeThemeFile),
            Do::ExportNativeTheme(id) => app.actions.push(Action::ExportNativeTheme(id)),
            Do::DeleteNativeTheme(id) => {
                let name = app
                    .native_themes
                    .find(&id)
                    .map(|t| t.name.clone())
                    .unwrap_or_default();
                app.actions.push(Action::ShowDialog(
                    crate::model::Dialog::ConfirmDeleteTheme {
                        id: Some(id),
                        name,
                        luna_url: None,
                    },
                ));
            }
            _ => {}
        }
    }
}

fn resolve_theme_meta(
    url: &str,
    snapshot: &LunaSnapshot,
    index: &Index,
) -> (String, Option<String>) {
    let id = crate::luna::themes::identity(url);
    if let Some(th) = snapshot
        .themes
        .iter()
        .find(|t| crate::luna::themes::identity(&t.url) == id)
    {
        return store::theme_label(th, index);
    }
    if let Some(ct) = index
        .themes
        .iter()
        .find(|c| crate::luna::themes::identity(&c.url) == id)
    {
        let author = (!ct.author.is_empty()).then(|| ct.author.clone());
        return (ct.name.clone(), author);
    }
    crate::luna::themes::name_from_url(url)
}

fn apply_luna_theme_native(
    app: &mut App,
    runtime: &Luna,
    snapshot: &LunaSnapshot,
    index: &Index,
    url: String,
    installed: bool,
) {
    if let Some(existing) = app.native_themes.imported_by_source_url(&url) {
        let id = existing.id.clone();
        app.actions.push(Action::SetNativeTheme(Some(id)));
        return;
    }
    if let Some(css) = crate::luna::themes::cached_applied_css(&url) {
        let (name, author) = resolve_theme_meta(&url, snapshot, index);
        app.actions.push(Action::ImportCssTheme {
            id: None,
            name,
            author,
            source_url: Some(url),
            css,
            activate: true,
        });
        return;
    }
    if installed {
        runtime.set_theme_enabled(&url, true);
    } else {
        runtime.install_theme(&url);
    }
}

fn should_update_instead_of_install(
    snapshot: &LunaSnapshot,
    pending_install_url: Option<&str>,
    url: &str,
) -> bool {
    let norm = crate::luna::normalize_plugin_url(url);
    if pending_install_url == Some(norm.as_str()) {
        return false;
    }
    let id = crate::luna::plugin_identity(&norm);
    snapshot
        .plugins
        .iter()
        .any(|p| p.url == norm || crate::luna::plugin_identity(&p.url) == id)
}

fn apply(
    app: &mut App,
    runtime: &Luna,
    snapshot: &LunaSnapshot,
    index: &Index,
    pending_install_url: Option<&str>,
    out: Vec<Do>,
) {
    for d in out {
        if matches!(
            d,
            Do::Uninstall(_) | Do::SetEnabled(_, false) | Do::Reload(_) | Do::ResetPlugin(_)
        ) {
            app.plugins.retitles.clear();
        }
        match d {
            Do::Install(url) => {
                if should_update_instead_of_install(snapshot, pending_install_url, &url) {
                    runtime.update(&url);
                } else {
                    runtime.install(&url);
                }
            }
            Do::Update(url) => runtime.update(&url),
            Do::InstallDev(source) => runtime.install_dev(&source),
            Do::Uninstall(name) => runtime.uninstall(&name),
            Do::SetEnabled(name, on) => runtime.set_enabled(&name, on),
            Do::Reload(name) => runtime.reload(&name),
            Do::ResetPlugin(name) => runtime.reset_plugin(&name),
            Do::SetLiveReload(name, on) => runtime.set_live_reload(&name, on),
            Do::SetHideSettings(name, hide) => runtime.set_hide_settings(&name, hide),
            Do::RevokeProgram(plugin, program) => runtime.revoke_program(&plugin, &program),
            Do::RevokeAccountWrites(plugin) => runtime.revoke_account_writes(&plugin),
            Do::RevokePermission(plugin, access) => runtime.revoke_permission(&plugin, &access),
            Do::ClearDenied(plugin) => runtime.clear_denied(&plugin),
            Do::AddStore(url) => runtime.add_store(&url),
            Do::ReloadDevStore => runtime.refresh_dev_store(),
            Do::RemoveStore(url) => runtime.remove_store(&url),
            Do::InstallTheme(url) => runtime.install_theme(&url),
            Do::ApplyTheme(url, others, installed) => {
                for other in others {
                    runtime.set_theme_enabled(&other, false);
                }
                apply_luna_theme_native(app, runtime, snapshot, index, url, installed);
            }
            Do::UpdateAll(urls) => {
                for url in urls {
                    runtime.update(&url);
                }
            }
            Do::SetThemeEnabled(url, on) => {
                if on {
                    apply_luna_theme_native(app, runtime, snapshot, index, url, true);
                } else {
                    if app.native_themes.find_by_source_url(&url).is_some_and(|t| {
                        app.settings.native_theme.as_deref() == Some(t.id.as_str())
                    }) {
                        app.actions.push(Action::SetNativeTheme(None));
                    }
                    runtime.set_theme_enabled(&url, false);
                }
            }
            Do::SetAppTheme(choice) => app.actions.push(Action::SetTheme(choice)),
            Do::ReloadTheme(url) => runtime.reload_theme(&url),
            Do::UninstallTheme(url) => {
                let native_match = app
                    .native_themes
                    .find_by_source_url(&url)
                    .filter(|t| t.id.starts_with("luna:"));
                let name = native_match
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| resolve_theme_meta(&url, snapshot, index).0);
                let id = native_match.map(|t| t.id.clone());
                app.actions.push(Action::ShowDialog(
                    crate::model::Dialog::ConfirmDeleteTheme {
                        id,
                        name,
                        luna_url: Some(url),
                    },
                ));
            }
            Do::SetNativeTheme(id) => {
                if snapshot.themes.iter().any(|t| t.enabled) {
                    runtime.disable_themes();
                }
                app.actions.push(Action::SetNativeTheme(id));
            }
            Do::OpenThemeStudio(id) => app.actions.push(Action::OpenThemeStudio(id)),
            Do::ImportNativeThemeFile => app.actions.push(Action::ImportNativeThemeFile),
            Do::ExportNativeTheme(id) => app.actions.push(Action::ExportNativeTheme(id)),
            Do::DeleteNativeTheme(id) => {
                let name = app
                    .native_themes
                    .find(&id)
                    .map(|t| t.name.clone())
                    .unwrap_or_default();
                app.actions.push(Action::ShowDialog(
                    crate::model::Dialog::ConfirmDeleteTheme {
                        id: Some(id),
                        name,
                        luna_url: None,
                    },
                ));
            }
            Do::Setting(plugin, id, value) => runtime.settings_input(&plugin, &id, value),
            Do::OpenUrl(url) => {
                if url.starts_with("https://") || url.starts_with("http://") {
                    app.actions.push(Action::OpenUrl(url));
                }
            }
            Do::Toast(text) => app.toast(text),
            Do::SetDevLog(log) => runtime.set_dev_log(log),
            Do::Export(include_code) => runtime.export_settings(
                export_dir().join(crate::luna::export_file_name()),
                include_code,
            ),
            Do::Import(path) => runtime.import_settings(path),
            Do::ResetAll => runtime.reset_all(),
            Do::ImportPlugin(url, enabled, storage) => {
                runtime.import_plugin(&url, enabled, storage)
            }
        }
    }
}

fn export_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| {
            u.download_dir()
                .map(Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .unwrap_or_else(std::env::temp_dir)
}

fn note(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(16.0);
        ui.label(RichText::new(text).font(theme::regular(12.5)).color(color));
    });
}

const MAKING_PLUGINS_URL: &str =
    "https://github.com/CIoudGuy/tidalfast/blob/main/docs/_guide/making-plugins.md";

fn caption(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).font(theme::regular(12.5)).color(color));
}

fn stores_listed(snapshot: &LunaSnapshot) -> bool {
    !snapshot.stores.iter().any(|s| s.loading)
        && snapshot.stores.iter().any(|s| !s.plugins.is_empty())
}

/// Base retry cooldown while no store has listed any plugins (looks offline).
const STORE_RETRY_BASE_OFFLINE_SECS: u64 = 30;
/// Base retry cooldown when at least one other store already listed plugins.
const STORE_RETRY_BASE_LISTED_SECS: u64 = 300;
/// Maximum capped exponential backoff between automatic store retries (30 min).
const STORE_RETRY_MAX_BACKOFF_SECS: u64 = 1800;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StoreFailure {
    /// Whether a load/retry for this store was observed `loading == true`.
    in_flight: bool,
    /// Snapshot version at which a load/retry/manual request was dispatched
    /// while awaiting the runtime to publish `loading = true` (or a newer
    /// version). Prevents stale pre-retry snapshots from double-counting a
    /// failure or re-dispatching `Again`.
    dispatched_version: Option<u64>,
    /// Unix timestamp (seconds) when the latest failure completed.
    failed_at: Option<i64>,
    /// Consecutive completed failures driving capped exponential backoff.
    failures: u32,
}

#[derive(Clone, Debug, Default)]
struct StoreRetryState {
    initialized: bool,
    per_store: HashMap<String, StoreFailure>,
}

impl StoreRetryState {
    /// Resets cooldown and backoff when the user manually adds or reloads a
    /// store, preventing an immediate duplicate retry or double-counted failure
    /// before the runtime snapshot observes `loading = true`.
    fn note_manual_request(&mut self, url: &str, snapshot_version: u64, now: i64) {
        self.per_store.insert(
            norm_store(url),
            StoreFailure {
                in_flight: false,
                dispatched_version: Some(snapshot_version),
                failed_at: Some(now),
                failures: 0,
            },
        );
    }

    fn note_removed(&mut self, url: &str) {
        self.per_store.remove(&norm_store(url));
    }

    fn note_all_dispatched(&mut self, snapshot: &LunaSnapshot) {
        for s in &snapshot.stores {
            self.per_store.insert(
                norm_store(&s.url),
                StoreFailure {
                    in_flight: false,
                    dispatched_version: Some(snapshot.version),
                    failed_at: None,
                    failures: 0,
                },
            );
        }
    }
}

/// Whether a store's error is permanent and must not be auto-retried
/// (e.g. a plain-HTTP URL rejected by `is_secure_source`).
fn is_permanent_store_error(store: &StoreInfo) -> bool {
    if store
        .error
        .as_deref()
        .is_some_and(|e| e.contains("not an https:// address") || e.contains("not https"))
    {
        return true;
    }
    url::Url::parse(store.url.trim()).is_ok() && !crate::luna::is_secure_source(&store.url)
}

fn store_retry_delay(listed: bool, failures: u32) -> u64 {
    let base = if listed {
        STORE_RETRY_BASE_LISTED_SECS
    } else {
        STORE_RETRY_BASE_OFFLINE_SECS
    };
    let shift = failures.saturating_sub(1).min(10);
    base.saturating_mul(1u64 << shift)
        .min(STORE_RETRY_MAX_BACKOFF_SECS)
}

fn should_load_stores(snapshot: &LunaSnapshot) -> bool {
    !snapshot.stores.iter().any(|s| s.loading)
        && (snapshot.stores.is_empty()
            || (snapshot
                .stores
                .iter()
                .all(|s| s.plugins.is_empty() || s.error.is_some())
                && snapshot
                    .stores
                    .iter()
                    .any(|s| s.error.is_none() || !is_permanent_store_error(s))))
}

/// What the page asks of the stores as it is drawn.
#[derive(Debug, PartialEq)]
enum StoreLoad {
    Nothing,
    All,
    /// These, which failed the last time and whose backoff elapsed.
    Again(Vec<String>),
    /// Some failed: in so many seconds.
    Later(u64),
}

/// Stores that failed with retryable errors are asked again after their
/// per-store completion-time cooldown with capped exponential backoff: soon
/// while none is listed (looks offline), and later when others answered.
fn stores_to_load(snapshot: &LunaSnapshot, state: &mut StoreRetryState, now: i64) -> StoreLoad {
    if !state.initialized {
        state.initialized = true;
        if should_load_stores(snapshot) {
            state.note_all_dispatched(snapshot);
            return StoreLoad::All;
        }
    }

    // Drop tracking for stores no longer present unless freshly added by a
    // manual request whose snapshot entry has not arrived yet.
    state.per_store.retain(|key, entry| {
        snapshot.stores.iter().any(|s| norm_store(&s.url) == *key)
            || entry.dispatched_version == Some(snapshot.version)
            || (entry.failures == 0
                && entry
                    .failed_at
                    .is_some_and(|at| u64::try_from(now.saturating_sub(at)).unwrap_or(0) <= 5))
    });

    // Update per-store completion timestamps and failure counts from the
    // current snapshot so timeout completion times are recorded accurately
    // even while another store is still loading.
    for s in &snapshot.stores {
        let key = norm_store(&s.url);
        if s.loading {
            let entry = state.per_store.entry(key).or_default();
            entry.in_flight = true;
            entry.dispatched_version = None;
            entry.failed_at = None;
        } else if s.error.is_some() {
            if is_permanent_store_error(s) {
                state.per_store.remove(&key);
            } else {
                let entry = state.per_store.entry(key).or_default();
                if entry.dispatched_version == Some(snapshot.version) {
                    continue;
                }
                if entry.in_flight
                    || entry.dispatched_version.is_some()
                    || entry.failed_at.is_none()
                {
                    entry.in_flight = false;
                    entry.dispatched_version = None;
                    entry.failed_at = Some(now);
                    entry.failures = entry.failures.saturating_add(1);
                }
            }
        } else if !state
            .per_store
            .get(&key)
            .is_some_and(|e| e.dispatched_version == Some(snapshot.version))
        {
            state.per_store.remove(&key);
        }
    }

    if snapshot.stores.iter().any(|s| s.loading) {
        return StoreLoad::Nothing;
    }

    let listed = stores_listed(snapshot);
    let mut due = Vec::new();
    let mut soonest_wait: Option<u64> = None;

    for s in &snapshot.stores {
        if s.error.is_none() || is_permanent_store_error(s) {
            continue;
        }
        let key = norm_store(&s.url);
        let Some(entry) = state.per_store.get(&key) else {
            continue;
        };
        if entry.dispatched_version == Some(snapshot.version) {
            continue;
        }
        let Some(failed_at) = entry.failed_at else {
            continue;
        };
        let wait = store_retry_delay(listed, entry.failures.max(1));
        let elapsed = u64::try_from(now.saturating_sub(failed_at)).unwrap_or(0);
        if elapsed >= wait {
            due.push(s.url.clone());
        } else {
            let rem = wait - elapsed;
            soonest_wait = Some(soonest_wait.map_or(rem, |prev| prev.min(rem)));
        }
    }

    if !due.is_empty() {
        for url in &due {
            if let Some(entry) = state.per_store.get_mut(&norm_store(url)) {
                entry.in_flight = false;
                entry.dispatched_version = Some(snapshot.version);
                entry.failed_at = None;
            }
        }
        StoreLoad::Again(due)
    } else if let Some(wait) = soonest_wait {
        StoreLoad::Later(wait)
    } else {
        StoreLoad::Nothing
    }
}

fn norm_store(url: &str) -> String {
    let url = url.trim();
    url.strip_suffix("/store.json")
        .unwrap_or(url)
        .trim_end_matches('/')
        .to_string()
}

fn strip_html(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' if !tag
                && chars
                    .peek()
                    .is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!')) =>
            {
                tag = true
            }
            '>' if tag => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

// ------------------------------------------------------------ shared tokens

pub(super) fn button_corner_radius() -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(8), |nt| {
        CornerRadius::same(nt.corners.button.clamp(0.0, 12.0).round() as u8)
    })
}

pub(super) fn pill_track_radius() -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(10), |nt| {
        if nt.corners.button <= 0.5 {
            CornerRadius::ZERO
        } else {
            CornerRadius::same((nt.corners.button + 3.0).clamp(4.0, 14.0).round() as u8)
        }
    })
}

pub(super) fn pill_tile_radius() -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(7), |nt| {
        if nt.corners.button <= 0.5 {
            CornerRadius::ZERO
        } else {
            CornerRadius::same(nt.corners.button.clamp(3.0, 11.0).round() as u8)
        }
    })
}

pub(super) fn pill_track_fill(palette: &Palette) -> Color32 {
    if palette.dark {
        palette.surface
    } else {
        palette.surface_hover
    }
}

pub(super) fn pill_active_fill(palette: &Palette) -> Color32 {
    if palette.dark {
        palette.surface_active
    } else {
        palette.panel
    }
}

pub(super) fn pill_hover_fill(palette: &Palette) -> Color32 {
    if palette.dark {
        palette.surface_hover.gamma_multiply(0.65)
    } else {
        palette.panel.gamma_multiply(0.6)
    }
}

pub(super) fn input_fill(palette: &Palette) -> Color32 {
    if palette.dark {
        Color32::from_white_alpha(14)
    } else {
        palette.panel
    }
}

/// Shared tonal card container (used by Settings tab & custom tabs).
fn card(ui: &mut Ui, palette: &Palette, error: bool, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let radius = store::card_corner_radius();
    let native = crate::native_theme::active();
    let bg_slot = native
        .as_deref()
        .filter(|nt| {
            let reg = nt.region(crate::native_theme::RegionKind::Cards);
            reg.has_glass() || reg.has_fill
        })
        .map(|_| ui.painter().add(egui::Shape::Noop));
    let mut frame = Frame::new()
        .fill(if bg_slot.is_some() {
            Color32::TRANSPARENT
        } else {
            palette.surface
        })
        .corner_radius(radius)
        .inner_margin(Margin::symmetric(16, 14));
    if error {
        frame = frame
            .fill(palette.surface.lerp_to_gamma(palette.danger, 0.12))
            .stroke(Stroke::NONE);
    } else if bg_slot.is_none() {
        let own = Stroke::new(1.0, palette.hairline());
        let cards = crate::native_theme::RegionKind::Cards;
        frame = frame.stroke(
            native
                .as_deref()
                .map_or(own, |nt| nt.edge_of(cards).stroke(own)),
        );
    }
    let resp = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        })
        .response;
    if let (Some(slot), Some(nt)) = (bg_slot, native.as_deref()) {
        let fallback_stroke = if error {
            Stroke::NONE
        } else {
            Stroke::new(1.0, palette.hairline())
        };
        widgets::paint_page_card_into(
            ui,
            slot,
            resp.rect,
            radius,
            nt,
            palette.surface,
            fallback_stroke,
        );
    }
    resp
}

pub(super) fn status_dot_label(ui: &mut Ui, palette: &Palette, text: &str, dot_color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
        ui.painter().circle_filled(dr.center(), 3.2, dot_color);
        let text_col = if dot_color == palette.dim {
            palette.dim
        } else {
            palette.secondary
        };
        ui.label(
            RichText::new(text)
                .font(theme::medium(12.0))
                .color(text_col),
        );
    });
}

fn github_repo(url: &str) -> Option<(&str, &str)> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("https://raw.githubusercontent.com/"))?;
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|o| !o.is_empty())?;
    let repo = parts.next().filter(|r| !r.is_empty())?;
    Some((owner, repo))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct AuthorRef {
    pub(super) link: Option<String>,
    pub(super) avatar: Option<String>,
}

pub(super) fn author_ref(
    name: Option<&str>,
    url: Option<&str>,
    avatar: Option<&str>,
    source: &str,
) -> AuthorRef {
    let Some(clean) = name.and_then(author::clean_name) else {
        return AuthorRef::default();
    };
    let owner = github_repo(source)
        .map(|(owner, _)| owner)
        .filter(|owner| author::is_login(&clean, owner));
    let clean_url = url.and_then(author::https_url);
    let link = clean_url
        .clone()
        .or_else(|| owner.map(|owner| format!("https://github.com/{owner}")));
    let login = clean_url
        .as_deref()
        .and_then(author::github_login)
        .or_else(|| owner.filter(|o| author::valid_login(o)).map(str::to_string));
    let avatar = avatar
        .map(str::to_string)
        .or_else(|| login.as_deref().map(author::github_avatar));
    AuthorRef { link, avatar }
}

pub(super) fn repo_link(url: &str) -> Option<String> {
    github_repo(url).map(|(owner, repo)| format!("https://github.com/{owner}/{repo}"))
}

fn icon_btn(
    ui: &mut Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
    color: Color32,
) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        theme::icon_button(ui, icon, 17.0, color, palette.text, label).clicked()
    })
    .inner
}

fn spinning_btn(ui: &mut Ui, palette: &Palette, label: &str, spin: bool, enabled: bool) -> bool {
    if spin {
        let r = theme::spinner(ui, 17.0, palette.secondary);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, false, label));
        return false;
    }
    icon_btn(
        ui,
        palette,
        Icon::Refresh,
        label,
        enabled,
        palette.secondary,
    )
}

fn switch_with_tip(ui: &mut Ui, palette: &Palette, tip: &str, on: &mut bool) -> bool {
    widgets::switch(ui, palette, tip, on)
        .on_hover_text(tip)
        .changed()
}

// ------------------------------------------------------------ Collapsible URL strip

fn install_strip_visible(page: &PageState) -> bool {
    page.install_open
        || !page.install.value.is_empty()
        || page.install.changed_at.is_some()
        || page.install.pending.is_some()
        || page.install.error.is_some()
        || page.install.success.is_some()
}

fn submit_install(
    input: &str,
    snapshot: &LunaSnapshot,
    field: &mut InstallField,
    out: &mut Vec<Do>,
    locale: Locale,
    now: f64,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let v = input.trim();
    if v.is_empty() {
        return;
    }
    let seen = snapshot.install_outcomes.last().map_or(0, |o| o.seq);
    let ok = |field: &mut InstallField, out: &mut Vec<Do>, msg: String| {
        field.value.clear();
        field.error = None;
        field.success = Some((msg.clone(), now));
        out.push(Do::Toast(msg));
    };
    let parsed_url = (v.starts_with("https://") || v.starts_with("http://"))
        .then(|| url::Url::parse(v).ok())
        .flatten();
    let is_url = parsed_url.is_some();
    let is_store_url = parsed_url.as_ref().is_some_and(|u| {
        v.ends_with("/store.json") || v.ends_with('/') || u.path().is_empty() || u.path() == "/"
    });
    if is_store_url {
        let url = norm_store(v);
        if snapshot.stores.iter().any(|s| s.url == url) {
            field.error = Some(t("Store already added"));
            return;
        }
        out.push(Do::AddStore(url));
        ok(field, out, t("Added store {url}!").replace("{url}", v));
        return;
    }
    if is_url
        && v.to_ascii_lowercase()
            .split('?')
            .next()
            .is_some_and(|p| p.ends_with(".css"))
    {
        use crate::luna::themes;
        let id = themes::identity(v);
        if let Some(th) = snapshot
            .themes
            .iter()
            .find(|th| themes::identity(&th.url) == id)
        {
            out.push(Do::SetThemeEnabled(th.url.clone(), true));
            let name = th
                .name
                .clone()
                .unwrap_or_else(|| themes::name_from_url(&th.url).0);
            field.theme_added = Some((id, th.url.clone(), now));
            ok(field, out, t("Applied: {name}").replace("{name}", &name));
            return;
        }
        let url = themes::canonical_url(v);
        out.push(Do::InstallTheme(url.clone()));
        let name = themes::name_from_url(&url).0;
        field.theme_added = Some((id, url, now));
        ok(field, out, t("Added theme {url}!").replace("{url}", &name));
        return;
    }
    if crate::luna::is_dev_source(v) {
        out.push(Do::InstallDev(v.to_string()));
        field.error = None;
        field.pending = Some((crate::luna::normalize_plugin_url(v.trim_matches('"')), seen));
        return;
    }
    if !is_url {
        field.error = Some(t("Invalid URL"));
        return;
    }
    out.push(Do::Install(v.to_string()));
    field.error = None;
    field.pending = Some((crate::luna::normalize_plugin_url(v), seen));
}

/// What is said of a finished install. The update of a plugin that is off
/// leaves it off.
fn installed_message(snapshot: &LunaSnapshot, name: &str, locale: Locale) -> String {
    let off = snapshot
        .plugins
        .iter()
        .find(|p| p.name == name && !p.enabled);
    match off.and_then(|p| p.version.as_deref()) {
        Some(version) => gettext(locale, "{name} updated to {version}")
            .replace("{name}", name)
            .replace("{version}", version),
        None => gettext(locale, "Loaded plugin {name}!").replace("{name}", name),
    }
}

fn resolve_install(
    field: &mut InstallField,
    snapshot: &LunaSnapshot,
    out: &mut Vec<Do>,
    locale: Locale,
    now: f64,
) {
    let Some((url, seen)) = field.pending.clone() else {
        return;
    };
    let Some(o) = snapshot
        .install_outcomes
        .iter()
        .rev()
        .find(|o| o.seq > seen && o.url == url)
    else {
        return;
    };
    field.pending = None;
    match &o.result {
        Ok(name) => {
            let msg = installed_message(snapshot, name, locale);
            field.value.clear();
            field.error = None;
            field.success = Some((msg.clone(), now));
            out.push(Do::Toast(msg));
        }
        Err(e) => {
            field.error = Some(e.clone());
            field.success = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn install_strip(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    theme_mode: bool,
    width: f32,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let now = ui.input(|i| i.time);
    let field = &mut page.install;
    if let Some((_, at)) = &field.success
        && now - at > 2.0
    {
        field.success = None;
    }
    let mut submit_now = false;
    let mut dismiss = false;
    let corner = store::card_corner_radius();
    Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.hairline()))
        .corner_radius(corner)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width((width - 24.0).max(160.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let extra_w = if theme_mode { 202.0 } else { 104.0 };
                let box_w = (ui.available_width() - extra_w).max(140.0);
                let hint = if theme_mode {
                    "Theme .css URL"
                } else {
                    "Plugin, store, or theme URL"
                };
                let r = Frame::new()
                    .fill(input_fill(palette))
                    .stroke(Stroke::new(1.0, palette.hairline()))
                    .corner_radius(button_corner_radius())
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        widgets::text_edit(
                            ui,
                            locale,
                            egui::TextEdit::singleline(&mut field.value)
                                .hint_text(RichText::new(hint).color(palette.dim))
                                .font(theme::regular(13.5))
                                .frame(egui::Frame::NONE)
                                .desired_width((box_w - 20.0).max(80.0)),
                        )
                    })
                    .inner;
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::TextEdit,
                        true,
                        t("Install from URL"),
                    )
                });
                if r.changed() {
                    if field.value.is_empty() {
                        field.error = None;
                    }
                    field.changed_at = Some(now);
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit_now = true;
                }
                let can_add = !field.value.trim().is_empty() && field.pending.is_none();
                if ui
                    .add_enabled_ui(can_add, |ui| {
                        theme::soft_button(ui, palette, None, "Add", false)
                    })
                    .inner
                    .clicked()
                {
                    submit_now = true;
                }
                if theme_mode
                    && theme::soft_button(ui, palette, Some(Icon::Upload), "Import file", false)
                        .on_hover_text("Import .tidalfast-theme.json or .css")
                        .clicked()
                {
                    out.push(Do::ImportNativeThemeFile);
                }
                if theme::icon_button(ui, Icon::X, 16.0, palette.secondary, palette.text, "Close")
                    .clicked()
                {
                    dismiss = true;
                }
            });
            match (&field.error, &field.success) {
                (Some(e), _) => {
                    ui.add_space(6.0);
                    caption(ui, e, palette.danger);
                }
                (None, Some((s, _))) => {
                    ui.add_space(6.0);
                    caption(ui, s, success_color(palette));
                }
                _ => {}
            }
        });
    if dismiss {
        page.install_open = false;
        page.install.value.clear();
        page.install.changed_at = None;
        page.install.error = None;
        return;
    }
    let before_len = out.len();
    if submit_now {
        page.install.changed_at = None;
        let value = page.install.value.clone();
        submit_install(&value, snapshot, &mut page.install, out, locale, now);
    } else if let Some(at) = page.install.changed_at {
        let wait = 0.5 - (now - at);
        if wait <= 0.0 {
            page.install.changed_at = None;
            let value = page.install.value.clone();
            submit_install(&value, snapshot, &mut page.install, out, locale, now);
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }
    if out[before_len..]
        .iter()
        .any(|d| matches!(d, Do::InstallTheme(_)))
    {
        page.themes_sub = ThemesSubTab::MyThemes;
    }
    if page.install.success.is_some() || page.install.pending.is_some() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
}

// ------------------------------------------------------------ Plugins tab

fn plugins_view_key(snapshot: &LunaSnapshot, index: &Arc<Index>, locale: Locale, now: i64) -> u64 {
    let mut h = DefaultHasher::new();
    snapshot.version.hash(&mut h);
    snapshot.plugins.len().hash(&mut h);
    Arc::as_ptr(index).hash(&mut h);
    index.fetched_at.hash(&mut h);
    index.loading.hash(&mut h);
    index.plugins.len().hash(&mut h);
    std::mem::discriminant(&locale).hash(&mut h);
    (now / 3600).hash(&mut h);
    h.finish()
}

fn build_plugins_view(snapshot: &LunaSnapshot, key: u64) -> PluginsView {
    let cards = snapshot
        .plugins
        .iter()
        .map(|info| PluginCardCache {
            display_name: author::format_plugin_display_name(&info.name),
            author_ref: author_ref(
                info.author.as_deref(),
                info.author_url.as_deref(),
                info.author_avatar.as_deref(),
                &info.url,
            ),
            desc: info.description.as_deref().map(strip_html),
            compat: crate::luna::compat_note(&info.url, Some(&info.name)),
            repo_link: repo_link(&info.url),
        })
        .collect();
    PluginsView { key, cards }
}

#[allow(clippy::too_many_arguments)]
fn plugins_tab(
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
    if snapshot.plugins.is_empty() {
        ui.add_space(24.0);
        widgets::empty_state(
            ui,
            palette,
            Icon::LayoutGrid,
            &gettext(locale, "You have no plugins installed!"),
            &store::find_hint(locale),
        );
        return;
    }

    let total_count = snapshot.plugins.len();
    let enabled_count = snapshot.plugins.iter().filter(|p| p.enabled).count();
    let disabled_count = total_count.saturating_sub(enabled_count);
    let error_count = snapshot
        .plugins
        .iter()
        .filter(|p| load_error(p).is_some())
        .count();

    let mut filter_items: Vec<(PluginFilter, String, Option<usize>)> = vec![
        (PluginFilter::All, "All".into(), Some(total_count)),
        (PluginFilter::Enabled, "Active".into(), Some(enabled_count)),
        (PluginFilter::Disabled, "Off".into(), Some(disabled_count)),
    ];
    if error_count > 0 || page.plugin_filter == PluginFilter::Errors {
        filter_items.push((PluginFilter::Errors, "Errors".into(), Some(error_count)));
    }

    // Filter bar directly under nav + right-aligned `Update all (N)` when updates exist.
    // Where the button has no room at the end of the line it gets its own.
    let beside = store::segmented_bar_width(ui, &filter_items)
        + 10.0
        + store::update_all_width(ui, locale, snapshot)
        <= ui.available_width();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.spacing_mut().item_spacing.y = 8.0;
        store::segmented_bar(ui, palette, &filter_items, &mut page.plugin_filter);
        if beside {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                store::update_all_button(ui, palette, locale, snapshot, out);
            });
        }
    });
    if !beside {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                store::update_all_button(ui, palette, locale, snapshot, out);
            });
        });
    }
    ui.add_space(16.0);

    let key = plugins_view_key(snapshot, index, locale, now);
    if page.plugins_view.as_ref().is_none_or(|v| v.key != key) {
        page.plugins_view = Some(build_plugins_view(snapshot, key));
    }
    let Some(pview) = page.plugins_view.take() else {
        return;
    };

    let query = page.search.trim().to_lowercase();
    let indices: Vec<usize> = snapshot
        .plugins
        .iter()
        .enumerate()
        .filter(|(i, info)| {
            let filter_ok = match page.plugin_filter {
                PluginFilter::All => true,
                PluginFilter::Enabled => info.enabled,
                PluginFilter::Disabled => !info.enabled,
                PluginFilter::Errors => load_error(info).is_some(),
            };
            if !filter_ok {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            let cached = &pview.cards[*i];
            [
                Some(info.name.as_str()),
                Some(cached.display_name.as_str()),
                info.author.as_deref(),
                cached.desc.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|s| s.to_lowercase().contains(&query))
                || info.tags.iter().any(|t| t.to_lowercase().contains(&query))
        })
        .map(|(i, _)| i)
        .collect();

    if indices.is_empty() {
        caption(ui, "No plugins match.", palette.secondary);
        page.plugins_view = Some(pview);
        return;
    }

    let active_downloads = crate::luna::downloads::active();
    let mut open_drawer: Option<(String, DrawerView, bool)> = None;
    let mut open_creator_id: Option<AuthorId> = None;
    let mut confirm_reset: Option<String> = None;
    let scroll_target = page.scroll_to_plugin.clone();
    let mut scrolled_found = false;

    store::grid_cols(
        ui,
        indices.len(),
        PLUGIN_GRID_MIN_W,
        2,
        PLUGIN_GRID_ROW_H,
        |ui, grid_i, rect| {
            let idx = indices[grid_i];
            let info = &snapshot.plugins[idx];
            let cached = &pview.cards[idx];
            let is_open = page.drawer_plugin.as_deref() == Some(info.name.as_str());
            let dl = active_downloads
                .iter()
                .find(|d| d.plugin == info.name)
                .map(|d| drawer::download_line(locale, d));
            if dl.is_some() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
            let card_done = out.len();
            let resp = plugin_compact_card(
                ui,
                palette,
                locale,
                info,
                cached,
                creators_idx,
                art,
                dl.as_deref(),
                is_open,
                rect,
                &mut open_drawer,
                &mut open_creator_id,
                &mut confirm_reset,
                out,
            );
            anchors.block(
                ("plugin-card", &info.url),
                rect.top(),
                rect.bottom(),
                out.len() > card_done,
            );
            if scroll_target.as_deref() == Some(info.name.as_str()) {
                resp.scroll_to_me(Some(Align::Center));
                scrolled_found = true;
            }
        },
    );
    if scrolled_found {
        page.scroll_to_plugin = None;
    }
    if let Some(cid) = open_creator_id {
        creators::open_creator(page, creators_idx, cid, None);
        ui.ctx().request_repaint();
    } else if let Some((name, view, toggle_close)) = open_drawer {
        if toggle_close
            && page.drawer_plugin.as_deref() == Some(name.as_str())
            && page.drawer_view == view
        {
            page.drawer_plugin = None;
        } else {
            page.drawer_creator = None;
            page.creator_return = None;
            page.drawer_store_plugin = None;
            page.drawer_plugin = Some(name);
            page.drawer_view = view;
        }
        ui.ctx().request_repaint();
    }
    if let Some(name) = confirm_reset {
        page.drawer_creator = None;
        page.creator_return = None;
        page.drawer_store_plugin = None;
        page.drawer_plugin = Some(name.clone());
        page.drawer_view = DrawerView::Settings;
        page.confirm = Some(Confirm::ResetPlugin(name));
        ui.ctx().request_repaint();
    }
    page.plugins_view = Some(pview);
}

fn is_dev(info: &PluginInfo) -> bool {
    info.dev.is_some() || info.url.starts_with("http://127.0.0.1")
}

/// The load error message, or the plugin's own error signal.
pub(super) fn load_error(info: &PluginInfo) -> Option<&str> {
    match &info.status {
        PluginStatus::Failed(e) => Some(e.as_str()),
        _ => info.message.as_deref(),
    }
}

/// Compact 2-column plugin card matching the tonal design:
/// Top row: name + `@author` + optional compat warning dot + right-aligned toggle.
/// Middle: 1-line clipped summary (or compact error/loading/download notice).
/// Footer: status dot + short label left; `Settings`/`Manage` pill + `•••` menu right.
#[allow(clippy::too_many_arguments)]
fn plugin_compact_card(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    info: &PluginInfo,
    cached: &PluginCardCache,
    creators_idx: &creators::CreatorIndex,
    art: Option<&crate::images::ArtLoader>,
    download_msg: Option<&str>,
    drawer_open: bool,
    rect: Rect,
    open_drawer: &mut Option<(String, DrawerView, bool)>,
    open_creator_id: &mut Option<AuthorId>,
    confirm_reset: &mut Option<String>,
    out: &mut Vec<Do>,
) -> egui::Response {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let loading = matches!(
        info.status,
        PluginStatus::Loading | PluginStatus::Installing
    );
    let error = load_error(info);
    let hover = ui.interact(
        rect,
        egui::Id::new(("luna-plugin-card", &info.url)),
        Sense::hover(),
    );
    store::paint_card_box(
        ui,
        palette,
        rect,
        hover.hovered() || ui.rect_contains_pointer(rect),
        drawer_open,
        error.is_some(),
    );

    let pad = 14.0;
    let x = rect.left() + pad;
    let right = rect.right() - pad;
    let inner_w = (right - x).max(60.0);

    // Top row: right-aligned toggle switch, left bold title + @author + optional compat dot.
    let switch_rect = Rect::from_min_max(
        pos2(right - 46.0, rect.top() + pad - 2.0),
        pos2(right, rect.top() + pad + 26.0),
    );
    let mut sw = ui.new_child(
        UiBuilder::new()
            .max_rect(switch_rect)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("luna-plugin-sw", &info.url)),
    );
    let mut on = info.enabled;
    let tip = if info.enabled {
        t("Disable {name}")
    } else {
        t("Enable {name}")
    }
    .replace("{name}", &info.name);
    if switch_with_tip(&mut sw, palette, &tip, &mut on) {
        out.push(Do::SetEnabled(info.name.clone(), on));
    }

    let compat_w = if cached.compat.is_some() { 20.0 } else { 0.0 };
    let title_room = (inner_w - 56.0 - compat_w).max(40.0);
    let title = store::line(
        ui,
        &cached.display_name,
        theme::semibold(14.5),
        palette.text,
        title_room,
    );
    let title_rect = Rect::from_min_size(pos2(x, rect.top() + pad), title.size());
    if title.elided || cached.display_name != info.name {
        ui.interact(
            title_rect,
            egui::Id::new(("luna-pcard-name", &info.url)),
            Sense::hover(),
        )
        .on_hover_text(&info.name);
    }
    ui.painter().galley(title_rect.min, title, palette.text);
    if let Some(note) = cached.compat {
        store::paint_compat_dot(
            ui,
            palette,
            locale,
            pos2(title_rect.right() + 10.0, title_rect.center().y),
            note,
            egui::Id::new(("luna-pcard-compat", &info.url)),
        );
    }

    // Sub-line: `[16px round avatar] @author` (clickable -> Creator Profile).
    let author_y = title_rect.bottom() + 3.0;
    let creator_id = creators_idx.creator_for_plugin(&info.url, &info.name);
    let author_handle = creator_id
        .and_then(|cid| creators_idx.display_handle_for(cid))
        .or_else(|| info.author.as_deref().and_then(author::format_handle));
    if let Some(handle) = author_handle {
        let av_sz = 16.0;
        let av_rect = Rect::from_min_size(pos2(x, author_y), vec2(av_sz, av_sz));
        let av_url = creator_id
            .and_then(|cid| creators_idx.avatar_for(cid))
            .or(cached.author_ref.avatar.as_deref());
        creators::paint_author_avatar(
            ui,
            palette,
            av_rect,
            av_url,
            &handle,
            creator_id.is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
            art,
        );
        let text_x = av_rect.right() + 6.0;
        let ag = store::line(
            ui,
            &handle,
            theme::regular(11.5),
            palette.dim,
            (inner_w - 56.0 - av_sz - 6.0).max(40.0),
        );
        let ar = Rect::from_min_size(
            pos2(text_x, av_rect.center().y - ag.size().y * 0.5),
            ag.size(),
        );
        ui.painter().galley(ar.min, ag, palette.dim);
        if let Some(cid) = creator_id {
            let hit = Rect::from_min_max(
                pos2(av_rect.left(), av_rect.top().min(ar.top())),
                pos2(ar.right(), av_rect.bottom().max(ar.bottom())),
            );
            let lr = ui
                .interact(
                    hit,
                    egui::Id::new(("luna-pcard-author", &info.url)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("View creator profile");
            let clean_lbl = handle.trim_start_matches('@');
            lr.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, clean_lbl));
            if lr.hovered() {
                ui.painter().line_segment(
                    [pos2(ar.left(), ar.bottom()), pos2(ar.right(), ar.bottom())],
                    Stroke::new(1.0, palette.dim),
                );
            }
            if lr.clicked() {
                *open_creator_id = Some(cid.clone());
            }
        }
    }

    // Middle: 1-line summary (full text on hover), or compact error/download notice.
    let mid_y = rect.top() + 58.0;
    if let Some(err) = error {
        let short = err.lines().next().unwrap_or(err);
        let eg = store::line(ui, short, theme::medium(12.0), palette.danger, inner_w);
        let er = Rect::from_min_size(pos2(x, mid_y), eg.size());
        ui.interact(
            er,
            egui::Id::new(("luna-pcard-err", &info.url)),
            Sense::hover(),
        )
        .on_hover_text(err);
        ui.painter().galley(er.min, eg, palette.danger);
    } else if let Some(dl) = download_msg {
        let dg = store::line(ui, dl, theme::regular(12.0), palette.secondary, inner_w);
        ui.painter().galley(pos2(x, mid_y), dg, palette.secondary);
    } else if let Some(desc) = cached.desc.as_deref().filter(|d| !d.is_empty()) {
        let dg = store::line(ui, desc, theme::regular(12.5), palette.secondary, inner_w);
        let dr = Rect::from_min_size(pos2(x, mid_y), dg.size());
        if dg.elided {
            ui.interact(
                dr,
                egui::Id::new(("luna-pcard-desc", &info.url)),
                Sense::hover(),
            )
            .on_hover_text(desc);
        }
        ui.painter().galley(dr.min, dg, palette.secondary);
    }

    // Footer: left status dot + short label; right `Settings`/`Manage` pill + `•••` menu.
    let footer = Rect::from_min_max(
        pos2(x, rect.bottom() - pad - 28.0),
        pos2(right, rect.bottom() - pad),
    );
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                footer.min,
                pos2(
                    (footer.right() - 120.0).max(footer.left() + 60.0),
                    footer.bottom(),
                ),
            ))
            .layout(Layout::left_to_right(Align::Center))
            .id_salt(("luna-pcard-st", &info.url)),
    );
    left.spacing_mut().item_spacing.x = 8.0;
    let (st_text, st_col) = if error.is_some() {
        ("Error", palette.danger)
    } else if loading {
        ("Loading", ui_accent(palette))
    } else if info.enabled {
        ("Active", success_color(palette))
    } else {
        ("Off", palette.dim)
    };
    status_dot_label(&mut left, palette, st_text, st_col);
    if info.update_available && info.dev.is_none() {
        let upd_label = t("Update {name}").replace("{name}", &info.name);
        if store::card_action_btn(&mut left, palette, &t("Update"), &upd_label, true).clicked() {
            out.push(Do::Update(info.url.clone()));
        }
    }

    let mut right_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(footer)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("luna-pcard-act", &info.url)),
    );
    right_ui.spacing_mut().item_spacing.x = 6.0;

    // `•••` overflow menu.
    let more = store::overflow_btn(
        &mut right_ui,
        palette,
        &format!("More actions for {}", info.name),
    );
    widgets::menu_popup(&more)
        .frame(widgets::menu_frame(palette))
        .show(|ui| {
            let can_reload =
                (info.enabled || matches!(info.status, PluginStatus::Failed(_))) && !loading;
            if widgets::menu_item_enabled(
                ui,
                palette,
                Some(Icon::Refresh),
                &t("Reload plugin"),
                can_reload,
            ) {
                out.push(Do::Reload(info.name.clone()));
            }
            if widgets::menu_item(ui, palette, Some(Icon::Lock), &t("Permissions")) {
                *open_drawer = Some((info.name.clone(), DrawerView::Permissions, false));
            }
            if widgets::menu_item(ui, palette, Some(Icon::Code), "Logs") {
                *open_drawer = Some((info.name.clone(), DrawerView::Logs, false));
            }
            if info.live_reload || is_dev(info) {
                let lr_label = if info.live_reload {
                    t("Disable live reloading")
                } else {
                    t("Enable live reloading (for development)")
                };
                if widgets::menu_item_enabled(
                    ui,
                    palette,
                    Some(Icon::Radio),
                    &lr_label,
                    info.enabled && !loading,
                ) {
                    out.push(Do::SetLiveReload(info.name.clone(), !info.live_reload));
                }
            }
            if let Some(link) = &cached.repo_link
                && widgets::menu_item(ui, palette, Some(Icon::ExternalLink), "Open repository")
            {
                out.push(Do::OpenUrl(link.clone()));
            }
            if info.has_stored
                && widgets::menu_item(ui, palette, Some(Icon::Refresh), &t("Reset to defaults"))
            {
                *confirm_reset = Some(info.name.clone());
            }
            if widgets::menu_item(ui, palette, Some(Icon::Trash), &t("Uninstall plugin")) {
                out.push(Do::Uninstall(info.name.clone()));
            }
        });

    // `Settings` (or `Manage` when plugin has no settings schema) button.
    let btn_label = if info.has_settings {
        t("Settings")
    } else {
        "Manage".to_string()
    };
    let acc_label = format!("{btn_label} {}", info.name);
    let btn = drawer::compact_btn(&mut right_ui, palette, &btn_label, drawer_open);
    btn.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, acc_label.as_str())
    });
    if btn.clicked() {
        *open_drawer = Some((info.name.clone(), DrawerView::Settings, true));
    }

    let mut acc_parts = vec![info.name.clone()];
    if cached.display_name != info.name {
        acc_parts.push(cached.display_name.clone());
    }
    if let Some(a) = info.author.as_deref().and_then(author::format_handle) {
        acc_parts.push(a);
    }
    if let Some(err) = error {
        acc_parts.push(err.to_string());
    } else if let Some(desc) = cached.desc.as_deref().filter(|d| !d.is_empty()) {
        acc_parts.push(desc.to_string());
    }
    acc_parts.push(st_text.to_string());
    let card_acc = acc_parts.join(", ");
    hover.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, card_acc.as_str())
    });
    hover
}

// ------------------------------------------------------------ plugin settings

/// The words of React's text: `Bearer <token>` is not HTML there.
fn meta_text(meta: &SettingsMeta) -> (String, String) {
    (
        meta.title.clone().unwrap_or_default(),
        meta.desc.clone().unwrap_or_default(),
    )
}

/// The key combination of a key press, as a browser's `KeyboardEvent`
/// reports it: `{key, code, ctrlKey, shiftKey, altKey, metaKey}`.
pub(crate) fn key_combo(key: egui::Key, modifiers: egui::Modifiers) -> serde_json::Value {
    let (k, code) = super::plugin_dom::dom_key(key, modifiers.shift);
    serde_json::json!({
        "key": k,
        "code": code,
        "ctrlKey": modifiers.ctrl || (modifiers.command && !modifiers.mac_cmd),
        "shiftKey": modifiers.shift,
        "altKey": modifiers.alt,
        "metaKey": modifiers.mac_cmd,
    })
}

/// Draws a Luna plugin's settings natively. What the user changes is
/// pushed to `changes` (for [`crate::luna::Luna::settings_input`]); links
/// clicked go to `links`.
pub(crate) fn settings_tree(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    plugin: &str,
    node: &SettingsNode,
    changes: &mut Vec<(String, SettingValue)>,
    links: &mut Vec<String>,
) {
    if luna_look(ui, palette, locale, plugin, node, changes, links) {
        return;
    }
    match node {
        SettingsNode::Group { meta, children } if meta.overlay == Some(true) => {
            let id = egui::Id::new(("luna-settings-overlay", plugin, children.len()));
            let area = egui::Area::new(id)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ui.ctx(), |ui| {
                    Frame::new()
                        .fill(palette.panel)
                        .stroke(Stroke::new(1.0, palette.outline))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_max_width(360.0);
                            let room = (ui.ctx().content_rect().height() - 96.0).max(120.0);
                            egui::ScrollArea::vertical()
                                .max_height(room)
                                .show(ui, |ui| {
                                    for child in children {
                                        settings_tree(
                                            ui, palette, locale, plugin, child, changes, links,
                                        );
                                    }
                                });
                        });
                });
            ui.ctx().move_to_top(area.response.layer_id);
        }
        SettingsNode::Button { id, meta, .. } if meta.scrim == Some(true) => {
            let screen = ui.ctx().content_rect();
            let area = egui::Area::new(egui::Id::new(("luna-settings-scrim", plugin, id.as_str())))
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .show(ui.ctx(), |ui| {
                    let r = ui.allocate_rect(screen, Sense::click());
                    ui.painter()
                        .rect_filled(screen, 0.0, Color32::from_black_alpha(150));
                    if r.clicked() {
                        changes.push((id.clone(), SettingValue::Click));
                    }
                });
            ui.ctx().move_to_top(area.response.layer_id);
        }
        SettingsNode::Divider => {
            ui.add_space(6.0);
            let y = ui.cursor().top();
            ui.painter().hline(
                ui.max_rect().x_range(),
                y,
                Stroke::new(1.0, palette.hairline()),
            );
            ui.add_space(6.0);
        }
        SettingsNode::Group { meta, children }
            if meta.severity.is_some() || meta.mui.as_deref() == Some("Alert") =>
        {
            let mui = super::luna_settings::Mui::new(palette);
            let sev = meta.severity.as_deref().unwrap_or("info");
            let (title, desc) = meta_text(meta);
            super::luna_settings::alert_box(ui, &mui, sev, |ui| {
                if !title.is_empty() {
                    theme::text(ui, &title, theme::semibold(13.5), palette.text);
                }
                if !desc.is_empty() {
                    caption(ui, &desc, palette.secondary);
                }
                if let Some(ls) = &meta.links {
                    super::luna_settings::inline_links(ui, &mui, ls, links);
                }
                for child in children {
                    settings_tree(ui, palette, locale, plugin, child, changes, links);
                }
            });
        }
        SettingsNode::Group { meta, children } => {
            let (title, desc) = meta_text(meta);
            if !title.is_empty() {
                ui.add_space(4.0);
                theme::text(ui, &title, theme::semibold(14.0), palette.text);
            }
            if !desc.is_empty() {
                ui.label(
                    RichText::new(desc)
                        .font(theme::regular(12.0))
                        .color(palette.secondary),
                );
            }
            if let Some(ls) = &meta.links {
                let mui = super::luna_settings::Mui::new(palette);
                super::luna_settings::inline_links(ui, &mui, ls, links);
            }
            for child in children {
                settings_tree(ui, palette, locale, plugin, child, changes, links);
            }
        }
        SettingsNode::Switch { id, meta, checked } => {
            let (title, desc) = meta_text(meta);
            let mut on = *checked;
            let loading = meta.loading == Some(true);
            ui.add_enabled_ui(meta.disabled != Some(true) && !loading, |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    ui.horizontal(|ui| {
                        if loading {
                            theme::spinner(ui, 16.0, palette.secondary);
                        }
                        if widgets::switch(ui, palette, &title, &mut on).changed() {
                            changes.push((id.clone(), SettingValue::Bool(on)));
                        }
                    });
                });
            });
            if let Some(ls) = &meta.links {
                let mui = super::luna_settings::Mui::new(palette);
                super::luna_settings::inline_links(ui, &mui, ls, links);
            }
        }
        SettingsNode::Number {
            id,
            meta,
            value,
            min,
            max,
            step,
            slider,
        } => {
            let (title, desc) = meta_text(meta);
            let mut v = *value;
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    if let (Some(true), Some(lo), Some(hi)) = (slider, min, max) {
                        let mut s = egui::Slider::new(&mut v, *lo..=*hi);
                        if let Some(step) = step {
                            s = s.step_by(*step);
                        }
                        let r = ui.add_enabled(meta.disabled != Some(true), s);
                        if r.changed() {
                            changes.push((id.clone(), SettingValue::Number(v)));
                        }
                        return;
                    }
                    let mut drag = egui::DragValue::new(&mut v)
                        .range(min.unwrap_or(f64::MIN)..=max.unwrap_or(f64::MAX));
                    if let Some(step) = step {
                        drag = drag.speed(*step);
                    }
                    let r = ui.add(drag);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::DragValue, true, &title)
                    });
                    if r.changed() {
                        changes.push((id.clone(), SettingValue::Number(v)));
                    }
                });
            });
        }
        SettingsNode::Text {
            id,
            meta,
            value,
            secure,
            multiline,
            placeholder,
            heard,
        } => {
            let (title, desc) = meta_text(meta);
            let field = egui::Id::new(("luna-text", plugin, id));
            let mut text = typing::shown(ui, field, value, *heard);
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    let hint =
                        RichText::new(placeholder.as_deref().unwrap_or("")).color(palette.dim);
                    let r = Frame::new()
                        .fill(palette.window)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            let edit = if *multiline == Some(true) {
                                egui::TextEdit::multiline(&mut text)
                                    .desired_rows(3)
                                    .hint_text(hint)
                                    .font(theme::regular(13.0))
                                    .frame(egui::Frame::NONE)
                                    .desired_width(220.0)
                            } else {
                                egui::TextEdit::singleline(&mut text)
                                    .return_key(None)
                                    .password(*secure)
                                    .hint_text(hint)
                                    .font(theme::regular(13.0))
                                    .frame(egui::Frame::NONE)
                                    .desired_width(180.0)
                            };
                            widgets::text_edit(ui, locale, edit.id(field))
                        })
                        .inner;
                    ui.ctx()
                        .accesskit_node_builder(r.id, |node| node.set_label(title.as_str()));
                    for did in typing::inputs(ui, &r, &text, *multiline == Some(true)) {
                        changes.push((id.clone(), SettingValue::Field(did)));
                    }
                });
            });
        }
        SettingsNode::KeyCapture { id, meta, value } => {
            let (title, desc) = meta_text(meta);
            let state = egui::Id::new(("luna-key-capture", plugin, id));
            let mut capturing: bool = ui.data(|d| d.get_temp(state)).unwrap_or(false);
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    let label = if capturing {
                        gettext(locale, "Press keys…").into_owned()
                    } else if value.trim().is_empty() {
                        gettext(locale, "Click, then press keys").into_owned()
                    } else {
                        value.clone()
                    };
                    let r = theme::soft_button(ui, palette, None, &label, capturing);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title)
                    });
                    if r.clicked() {
                        capturing = !capturing;
                    }
                    if capturing {
                        let pressed = ui.input_mut(|i| {
                            let mut found = None;
                            i.events.retain(|e| match e {
                                egui::Event::Key {
                                    key,
                                    pressed: true,
                                    modifiers,
                                    ..
                                } if found.is_none() => {
                                    found = Some((*key, *modifiers));
                                    false
                                }
                                egui::Event::Key { .. } | egui::Event::Text(_) => false,
                                _ => true,
                            });
                            found
                        });
                        match pressed {
                            Some((egui::Key::Escape, m)) if m.is_none() => capturing = false,
                            Some((key, modifiers)) => {
                                changes.push((
                                    id.clone(),
                                    SettingValue::Json(key_combo(key, modifiers)),
                                ));
                                capturing = false;
                            }
                            None => {}
                        }
                    }
                });
            });
            let pass_nr = ui.ctx().cumulative_pass_nr();
            ui.data_mut(|d| {
                d.insert_temp(state, capturing);
                if capturing {
                    d.insert_temp(egui::Id::new("luna-key-capture-pass"), pass_nr);
                }
            });
        }
        SettingsNode::Crashed { error } => {
            ui.label(
                RichText::new(
                    gettext(locale, "Settings crashed: {error}").replace("{error}", error),
                )
                .font(theme::regular(13.0))
                .color(palette.danger),
            );
            if theme::soft_button(ui, palette, None, &gettext(locale, "Retry"), false).clicked() {
                changes.push((SETTINGS_RETRY.to_string(), SettingValue::Click));
            }
        }
        SettingsNode::Select {
            id,
            meta,
            value,
            options,
            multiple,
            ..
        } => {
            let (title, desc) = meta_text(meta);
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    if *multiple == Some(true) {
                        multi_select_ui(
                            ui,
                            egui::Id::new(("luna-select", plugin, id)),
                            None,
                            id,
                            value,
                            options,
                            changes,
                        );
                        return;
                    }
                    let shown = options
                        .iter()
                        .find(|o| o.value == *value)
                        .map(|o| o.label.clone())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt(("luna-select", plugin, id))
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for option in options {
                                let label =
                                    egui::Button::selectable(option.value == *value, &option.label);
                                if ui
                                    .add_enabled(option.disabled != Some(true), label)
                                    .clicked()
                                {
                                    changes.push((
                                        id.clone(),
                                        SettingValue::Json(option.value.clone()),
                                    ));
                                }
                            }
                        });
                });
            });
        }
        SettingsNode::Button { id, meta, label } => {
            let (title, desc) = meta_text(meta);
            let loading = meta.loading == Some(true);
            let swatch = label
                .trim()
                .is_empty()
                .then_some(meta.bg_color.as_deref())
                .flatten()
                .and_then(super::luna_settings::parse_swatch_color);
            ui.add_enabled_ui(meta.disabled != Some(true) && !loading, |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    if let Some(col) = swatch {
                        let mui = super::luna_settings::Mui::new(palette);
                        if super::luna_settings::swatch_button(ui, &mui, col, &title).clicked() {
                            changes.push((id.clone(), SettingValue::Click));
                        }
                    } else if loading {
                        ui.horizontal(|ui| {
                            theme::spinner(ui, 14.0, palette.secondary);
                            let _ = theme::soft_button(ui, palette, None, label, false);
                        });
                    } else if theme::soft_button(ui, palette, None, label, false).clicked() {
                        changes.push((id.clone(), SettingValue::Click));
                    }
                });
            });
            if let Some(ls) = &meta.links {
                let mui = super::luna_settings::Mui::new(palette);
                super::luna_settings::inline_links(ui, &mui, ls, links);
            }
        }
        SettingsNode::File {
            id,
            meta,
            value,
            multiple,
            ..
        } => {
            let (title, desc) = meta_text(meta);
            let label = if !value.trim().is_empty() {
                value.trim()
            } else if *multiple == Some(true) {
                "Choose files..."
            } else {
                "Choose file..."
            };
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    if theme::soft_button(ui, palette, None, label, false).clicked() {
                        changes.push((id.clone(), SettingValue::Click));
                    }
                });
            });
        }
        SettingsNode::Color { id, meta, value } => {
            let (title, desc) = meta_text(meta);
            let mut rgb = parse_hex_rgb(value);
            let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let r = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
                        ui.label(
                            RichText::new(&hex)
                                .font(theme::regular(12.0))
                                .color(palette.secondary),
                        );
                        if r.changed() {
                            let next = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                            changes.push((id.clone(), SettingValue::Text(next)));
                        }
                    });
                });
            });
        }
        SettingsNode::Range {
            id,
            meta,
            values,
            min,
            max,
            step,
        } => {
            let (title, desc) = meta_text(meta);
            ui.add_enabled_ui(meta.disabled != Some(true), |ui| {
                widgets::setting_row(ui, palette, &title, &desc, |ui| {
                    range_slider_ui(
                        ui, palette, plugin, id, &title, *values, *min, *max, *step, changes,
                    );
                });
            });
        }
        SettingsNode::Link { text, href } => {
            if theme::link(ui, text, theme::regular(13.0), ui_accent(palette)).clicked()
                && (href.starts_with("https://") || href.starts_with("http://"))
            {
                links.push(href.clone());
            }
        }
        SettingsNode::Label { text, title, desc } => {
            let font = if *title == Some(true) {
                theme::semibold(14.0)
            } else {
                theme::regular(13.0)
            };
            ui.label(RichText::new(text).font(font).color(palette.text));
            if let Some(desc) = desc {
                ui.label(
                    RichText::new(desc)
                        .font(theme::regular(12.0))
                        .color(palette.secondary),
                );
            }
        }
    }
}

fn parse_hex_rgb(raw: &str) -> [u8; 3] {
    let s = raw.trim().trim_start_matches('#');
    let bytes = s.as_bytes();
    let hex_byte = |hi: u8, lo: u8| -> Option<u8> {
        let nibble = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        };
        Some((nibble(hi)? << 4) | nibble(lo)?)
    };
    if bytes.len() == 3
        && let (Some(r), Some(g), Some(b)) = (
            hex_byte(bytes[0], bytes[0]),
            hex_byte(bytes[1], bytes[1]),
            hex_byte(bytes[2], bytes[2]),
        )
    {
        return [r, g, b];
    }
    if bytes.len() >= 6
        && let (Some(r), Some(g), Some(b)) = (
            hex_byte(bytes[0], bytes[1]),
            hex_byte(bytes[2], bytes[3]),
            hex_byte(bytes[4], bytes[5]),
        )
    {
        return [r, g, b];
    }
    [0, 0, 0]
}

fn multi_select_ui(
    ui: &mut Ui,
    id_salt: egui::Id,
    width: Option<f32>,
    id: &str,
    value: &serde_json::Value,
    options: &[crate::luna::SelectOption],
    changes: &mut Vec<(String, SettingValue)>,
) {
    let selected: Vec<serde_json::Value> = value.as_array().cloned().unwrap_or_else(|| {
        if value.is_null() {
            Vec::new()
        } else {
            vec![value.clone()]
        }
    });
    let shown = options
        .iter()
        .filter(|o| selected.iter().any(|v| v == &o.value))
        .map(|o| o.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut combo = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(shown)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    if let Some(w) = width {
        combo = combo.width(w);
    }
    combo.show_ui(ui, |ui| {
        for option in options {
            let mut checked = selected.iter().any(|v| v == &option.value);
            let r = ui.add_enabled(
                option.disabled != Some(true),
                egui::Checkbox::new(&mut checked, &option.label),
            );
            if r.changed() {
                let mut next = selected.clone();
                if checked {
                    if !next.iter().any(|v| v == &option.value) {
                        next.push(option.value.clone());
                    }
                } else {
                    next.retain(|v| v != &option.value);
                }
                changes.push((
                    id.to_string(),
                    SettingValue::Json(serde_json::Value::Array(next)),
                ));
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn range_slider_ui(
    ui: &mut Ui,
    palette: &Palette,
    plugin: &str,
    id: &str,
    title: &str,
    values: [f64; 2],
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    changes: &mut Vec<(String, SettingValue)>,
) {
    let lo = min.unwrap_or(0.0);
    let hi = max.unwrap_or(100.0).max(lo + 1e-6);
    let span = hi - lo;
    let step_v = step.filter(|s| s.is_finite() && *s > 0.0);
    let state_id = egui::Id::new(("luna-range", plugin, id));
    let drag_id = egui::Id::new(("luna-range-drag", plugin, id));
    let mut cur: [f64; 2] = ui.data(|d| d.get_temp(state_id)).unwrap_or(values);
    cur[0] = cur[0].clamp(lo, hi);
    cur[1] = cur[1].clamp(cur[0], hi);
    let snap = |v: f64| -> f64 {
        let v = match step_v {
            Some(s) => lo + ((v - lo) / s).round() * s,
            None => v,
        };
        v.clamp(lo, hi)
    };
    let fmt = |v: f64| -> String {
        if (v - v.round()).abs() < 1e-6 {
            format!("{}", v.round() as i64)
        } else {
            format!("{v:.2}")
        }
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, response) = ui.allocate_exact_size(vec2(160.0, 24.0), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Slider,
                ui.is_enabled(),
                format!("{title}: {} - {}", fmt(cur[0]), fmt(cur[1])),
            )
        });
        let pad = 7.0;
        let track_min = rect.left() + pad;
        let track_max = (rect.right() - pad).max(track_min + 1.0);
        let track_w = track_max - track_min;
        let val_to_x = |v: f64| track_min + (((v - lo) / span) as f32).clamp(0.0, 1.0) * track_w;
        let x_to_val =
            |x: f32| snap(lo + (((x - track_min) / track_w).clamp(0.0, 1.0) as f64) * span);
        let mut active: Option<usize> = ui.data(|d| d.get_temp(drag_id));
        let mut changed = false;
        if (response.drag_started() || response.clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let x0 = val_to_x(cur[0]);
            let x1 = val_to_x(cur[1]);
            let pick = if (pos.x - x0).abs() <= (pos.x - x1).abs() {
                if (x1 - x0).abs() < 1.0 && pos.x > x1 {
                    1
                } else {
                    0
                }
            } else {
                1
            };
            active = Some(pick);
            ui.data_mut(|d| d.insert_temp(drag_id, active));
        }
        if (response.dragged() || response.clicked())
            && let (Some(idx), Some(pos)) = (active, response.interact_pointer_pos())
        {
            let v = x_to_val(pos.x);
            let next = if idx == 0 {
                [v.min(cur[1]), cur[1]]
            } else {
                [cur[0], v.max(cur[0])]
            };
            if (next[0] - cur[0]).abs() > 1e-9 || (next[1] - cur[1]).abs() > 1e-9 {
                cur = next;
                changed = true;
            }
        }
        if response.dragged() {
            ui.data_mut(|d| d.insert_temp(state_id, cur));
        } else {
            ui.data_mut(|d| {
                d.remove_temp::<[f64; 2]>(state_id);
                d.remove_temp::<Option<usize>>(drag_id);
            });
        }
        if changed {
            changes.push((
                id.to_string(),
                SettingValue::Json(serde_json::json!([cur[0], cur[1]])),
            ));
        }
        let cy = rect.center().y;
        let x0 = val_to_x(cur[0]);
        let x1 = val_to_x(cur[1]);
        let painter = ui.painter();
        let acc = ui_accent(palette);
        painter.rect_filled(
            Rect::from_min_max(pos2(track_min, cy - 2.0), pos2(track_max, cy + 2.0)),
            CornerRadius::same(2),
            palette.surface,
        );
        painter.rect_filled(
            Rect::from_min_max(pos2(x0, cy - 2.0), pos2(x1, cy + 2.0)),
            CornerRadius::same(2),
            acc,
        );
        for (i, x) in [(0, x0), (1, x1)] {
            let r = if active == Some(i) && response.dragged() {
                7.0
            } else if response.hovered() {
                6.5
            } else {
                6.0
            };
            let center = pos2(x, cy);
            painter.circle_filled(center, r, palette.text);
            painter.circle_stroke(center, r, Stroke::new(1.5, acc));
        }
        ui.label(
            RichText::new(format!("{} - {}", fmt(cur[0]), fmt(cur[1])))
                .font(theme::regular(12.0))
                .color(palette.secondary),
        );
    });
}

pub(crate) fn shown_option<'a>(
    value: &serde_json::Value,
    options: &'a [crate::luna::SelectOption],
    display_empty: bool,
) -> (Option<usize>, &'a str) {
    let chosen = options.iter().position(|o| o.value == *value);
    let empty = value.is_null() || value.as_str() == Some("");
    let shown = match chosen {
        Some(i) if !empty || display_empty => options[i].label.as_str(),
        _ => "",
    };
    (chosen, shown)
}

fn luna_look(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    plugin: &str,
    node: &SettingsNode,
    changes: &mut Vec<(String, SettingValue)>,
    links: &mut Vec<String>,
) -> bool {
    use super::luna_settings::{self as look, FieldLabel, Place};
    let mui = look::Mui::new(palette);
    let named = |meta: &SettingsMeta, names: &[&str]| {
        meta.mui.as_deref().is_some_and(|n| names.contains(&n))
    };
    let enabled = |meta: &SettingsMeta| meta.disabled != Some(true);
    fn meta_links(meta: &SettingsMeta) -> &[crate::luna::settings::SettingsLink] {
        meta.links.as_deref().unwrap_or(&[])
    }
    match node {
        SettingsNode::Group { meta, children }
            if meta.severity.is_some() || meta.mui.as_deref() == Some("Alert") =>
        {
            let sev = meta.severity.as_deref().unwrap_or("info");
            let (title, desc) = meta_text(meta);
            look::alert_box(ui, &mui, sev, |ui| {
                if !title.is_empty() {
                    theme::text(ui, &title, theme::semibold(13.5), palette.text);
                }
                if !desc.is_empty() {
                    caption(ui, &desc, palette.secondary);
                }
                if !meta_links(meta).is_empty() {
                    look::inline_links(ui, &mui, meta_links(meta), links);
                }
                for child in children {
                    settings_tree(ui, palette, locale, plugin, child, changes, links);
                }
            });
            true
        }
        SettingsNode::Select {
            id,
            meta,
            value,
            options,
            multiple,
            ..
        } if *multiple != Some(true)
            && options.len() <= 5
            && !options.is_empty()
            && named(meta, &["Tabs", "ToggleButtonGroup"]) =>
        {
            let (title, desc) = meta_text(meta);
            let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
            let disabled: Vec<bool> = options.iter().map(|o| o.disabled == Some(true)).collect();
            let (chosen, _) = shown_option(value, options, true);
            ui.add_enabled_ui(enabled(meta), |ui| {
                if !title.is_empty() || !desc.is_empty() {
                    look::title_block(ui, &mui, &title, &desc, ui.available_width());
                }
                if let Some(i) = look::segmented_tabs(ui, palette, &mui, &labels, &disabled, chosen)
                {
                    changes.push((id.clone(), SettingValue::Json(options[i].value.clone())));
                }
            });
            true
        }
        SettingsNode::Group { meta, children } if look::is_settings_box(meta) => {
            let (title, desc) = meta_text(meta);
            if !title.is_empty() || !desc.is_empty() {
                look::title_block(ui, &mui, &title, &desc, ui.available_width());
            }
            if !meta_links(meta).is_empty() {
                look::inline_links(ui, &mui, meta_links(meta), links);
            }
            look::settings_box(ui, &mui, |ui| {
                for child in children {
                    settings_tree(ui, palette, locale, plugin, child, changes, links);
                }
            });
            true
        }
        SettingsNode::Switch { id, meta, checked }
            if named(meta, &["LunaSwitchSetting", "LunaSwitch", "Switch"]) =>
        {
            let (title, desc) = meta_text(meta);
            let mut on = *checked;
            let loading = meta.loading == Some(true);
            ui.add_enabled_ui(enabled(meta) && !loading, |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::After {
                        width: if loading { 82.0 } else { 58.0 },
                    },
                    |ui, _| {
                        if look::switch(ui, &mui, &title, &mut on).changed() {
                            changes.push((id.clone(), SettingValue::Bool(on)));
                        }
                        if loading {
                            ui.add_space(6.0);
                            theme::spinner(ui, 16.0, mui.secondary);
                        }
                    },
                );
            });
            true
        }
        SettingsNode::Number {
            id,
            meta,
            value,
            min,
            max,
            step,
            slider,
        } if slider != &Some(true) && named(meta, &["LunaNumberSetting", "LunaNumber"]) => {
            let (title, desc) = meta_text(meta);
            let key = egui::Id::new(("luna-number", plugin, id));
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::After { width: 136.0 },
                    |ui, _| {
                        if let Some(v) =
                            look::number(ui, &mui, key, &title, *value, *min, *max, *step)
                        {
                            changes.push((id.clone(), SettingValue::Number(v)));
                        }
                    },
                );
            });
            true
        }
        SettingsNode::Number {
            id,
            meta,
            value,
            min: Some(lo),
            max: Some(hi),
            step,
            slider: Some(true),
        } if meta.mui.is_some() => {
            let (title, desc) = meta_text(meta);
            let mut v = *value;
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::After { width: 220.0 },
                    |ui, w| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().slider_width = (w - 56.0).max(80.0);
                            let mut s = egui::Slider::new(&mut v, *lo..=*hi);
                            if let Some(step) = step {
                                s = s.step_by(*step);
                            }
                            if ui.add(s).changed() {
                                changes.push((id.clone(), SettingValue::Number(v)));
                            }
                        });
                    },
                );
            });
            true
        }
        SettingsNode::Range {
            id,
            meta,
            values,
            min,
            max,
            step,
        } if meta.mui.is_some() => {
            let (title, desc) = meta_text(meta);
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::After { width: 230.0 },
                    |ui, _| {
                        range_slider_ui(
                            ui, palette, plugin, id, &title, *values, *min, *max, *step, changes,
                        );
                    },
                );
            });
            true
        }
        SettingsNode::Color { id, meta, value } if meta.mui.is_some() => {
            let (title, desc) = meta_text(meta);
            let mut rgb = parse_hex_rgb(value);
            let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::After { width: 120.0 },
                    |ui, _| {
                        ui.label(
                            RichText::new(&hex)
                                .font(egui::FontId::monospace(12.0))
                                .color(mui.secondary),
                        );
                        ui.add_space(6.0);
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                            let next = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                            changes.push((id.clone(), SettingValue::Text(next)));
                        }
                    },
                );
            });
            true
        }
        SettingsNode::File {
            id,
            meta,
            value,
            multiple,
            ..
        } if meta.mui.is_some() => {
            let (title, desc) = meta_text(meta);
            let label = if !value.trim().is_empty() {
                value.trim()
            } else if *multiple == Some(true) {
                "Choose files"
            } else {
                "Choose file"
            };
            let w = look::button_width(ui, label, "outlined", false).clamp(110.0, 240.0);
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::Right { width: w },
                    |ui, _| {
                        if look::button(ui, &mui, label, "outlined", Some(36.0), false).clicked() {
                            changes.push((id.clone(), SettingValue::Click));
                        }
                    },
                );
            });
            true
        }
        SettingsNode::KeyCapture { id, meta, value } if meta.mui.is_some() => {
            let (title, desc) = meta_text(meta);
            let state = egui::Id::new(("luna-key-capture", plugin, id));
            let mut capturing: bool = ui.data(|d| d.get_temp(state)).unwrap_or(false);
            let label = if capturing {
                gettext(locale, "Press keys…").into_owned()
            } else if value.trim().is_empty() {
                gettext(locale, "Click, then press keys").into_owned()
            } else {
                value.clone()
            };
            let w = look::button_width(ui, &label, "outlined", false).clamp(140.0, 240.0);
            ui.add_enabled_ui(enabled(meta), |ui| {
                look::row(
                    ui,
                    &mui,
                    &title,
                    &desc,
                    meta_links(meta),
                    links,
                    Place::Right { width: w },
                    |ui, _| {
                        let variant = if capturing { "contained" } else { "outlined" };
                        let r = look::button(ui, &mui, &label, variant, Some(36.0), false);
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title)
                        });
                        if r.clicked() {
                            capturing = !capturing;
                        }
                        if capturing {
                            let pressed = ui.input_mut(|i| {
                                let mut found = None;
                                i.events.retain(|e| match e {
                                    egui::Event::Key {
                                        key,
                                        pressed: true,
                                        modifiers,
                                        ..
                                    } if found.is_none() => {
                                        found = Some((*key, *modifiers));
                                        false
                                    }
                                    egui::Event::Key { .. } | egui::Event::Text(_) => false,
                                    _ => true,
                                });
                                found
                            });
                            match pressed {
                                Some((egui::Key::Escape, m)) if m.is_none() => capturing = false,
                                Some((key, modifiers)) => {
                                    changes.push((
                                        id.clone(),
                                        SettingValue::Json(key_combo(key, modifiers)),
                                    ));
                                    capturing = false;
                                }
                                None => {}
                            }
                        }
                    },
                );
            });
            let pass_nr = ui.ctx().cumulative_pass_nr();
            ui.data_mut(|d| {
                d.insert_temp(state, capturing);
                if capturing {
                    d.insert_temp(egui::Id::new("luna-key-capture-pass"), pass_nr);
                }
            });
            true
        }
        SettingsNode::Text {
            id,
            meta,
            value,
            secure,
            multiline,
            placeholder,
            heard,
        } if named(
            meta,
            &[
                "LunaTextSetting",
                "LunaSecureTextSetting",
                "LunaSecureText",
                "TextField",
                "OutlinedInput",
            ],
        ) =>
        {
            let (title, desc) = meta_text(meta);
            let name = meta.mui.as_deref().unwrap_or_default();
            let key = egui::Id::new(("luna-text", plugin, id));
            let mut text = typing::shown(ui, key, value, *heard);
            let hint = placeholder.clone().unwrap_or_default();
            let is_multiline = *multiline == Some(true);
            let in_setting_row = name.ends_with("Setting");
            ui.add_enabled_ui(enabled(meta), |ui| {
                let mut field = |ui: &mut Ui, width: f32| {
                    let r = if is_multiline {
                        let hint_text = if !hint.is_empty() {
                            hint.as_str()
                        } else if in_setting_row || name == "TextField" {
                            ""
                        } else {
                            title.as_str()
                        };
                        Frame::new()
                            .fill(mui.select_fill)
                            .stroke(Stroke::new(1.0, mui.border))
                            .corner_radius(CornerRadius::same(mui.radius.round() as u8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                widgets::text_edit(
                                    ui,
                                    locale,
                                    egui::TextEdit::multiline(&mut text)
                                        .id(key)
                                        .desired_rows(3)
                                        .hint_text(RichText::new(hint_text).color(palette.dim))
                                        .font(theme::regular(13.0))
                                        .frame(egui::Frame::NONE)
                                        .desired_width((width - 20.0).max(120.0)),
                                )
                            })
                            .inner
                    } else {
                        let label = if name == "TextField" {
                            FieldLabel::Floating(&title, &hint)
                        } else if !hint.is_empty() {
                            FieldLabel::Placeholder(&hint)
                        } else if in_setting_row {
                            FieldLabel::Placeholder("")
                        } else {
                            FieldLabel::Placeholder(&title)
                        };
                        look::text_field(ui, &mui, key, &mut text, label, *secure, width)
                    };
                    ui.ctx()
                        .accesskit_node_builder(r.id, |node| node.set_label(title.as_str()));
                    for did in typing::inputs(ui, &r, &text, is_multiline) {
                        changes.push((id.clone(), SettingValue::Field(did)));
                    }
                };
                if in_setting_row {
                    look::row(
                        ui,
                        &mui,
                        &title,
                        &desc,
                        meta_links(meta),
                        links,
                        Place::Fill {
                            basis: 240.0,
                            height: if is_multiline { 84.0 } else { 37.0 },
                        },
                        |ui, w| field(ui, w),
                    );
                } else {
                    let width = ui.available_width();
                    if is_multiline && name == "TextField" && !title.is_empty() {
                        look::title_block(ui, &mui, &title, "", width);
                    }
                    field(ui, width);
                    if !desc.is_empty() {
                        look::title_block(ui, &mui, "", &desc, width);
                    }
                    look::inline_links(ui, &mui, meta_links(meta), links);
                }
            });
            true
        }
        SettingsNode::Select {
            id,
            meta,
            value,
            options,
            multiple,
            display_empty,
        } if named(meta, &["LunaSelectSetting", "Select", "TextField"]) => {
            let (title, desc) = meta_text(meta);
            let key = egui::Id::new(("luna-select", plugin, id));
            let is_multiple = *multiple == Some(true);
            let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
            let disabled: Vec<bool> = options.iter().map(|o| o.disabled == Some(true)).collect();
            let (chosen, shown) = shown_option(value, options, *display_empty == Some(true));
            ui.add_enabled_ui(enabled(meta), |ui| {
                let mut field = |ui: &mut Ui, width: f32| {
                    if is_multiple {
                        multi_select_ui(ui, key, Some(width), id, value, options, changes);
                        return;
                    }
                    if let Some(i) = look::select(
                        ui,
                        &mui,
                        key,
                        &title,
                        look::Choices {
                            options: &labels,
                            disabled: &disabled,
                            chosen,
                            shown,
                        },
                        width,
                    ) {
                        changes.push((id.clone(), SettingValue::Json(options[i].value.clone())));
                    }
                };
                if named(meta, &["LunaSelectSetting", "TextField"]) {
                    let basis = look::select_width(ui, &labels);
                    look::row(
                        ui,
                        &mui,
                        &title,
                        &desc,
                        meta_links(meta),
                        links,
                        Place::Fill {
                            basis,
                            height: 44.0,
                        },
                        |ui, w| field(ui, w),
                    );
                } else {
                    field(ui, ui.available_width());
                }
            });
            true
        }
        SettingsNode::Button { id, meta, label }
            if named(meta, &["LunaButtonSetting", "LunaButton", "Button"]) =>
        {
            let (title, desc) = meta_text(meta);
            let loading = meta.loading == Some(true);
            let swatch = label
                .trim()
                .is_empty()
                .then_some(meta.bg_color.as_deref())
                .flatten()
                .and_then(look::parse_swatch_color);
            let variant = meta.variant.clone().unwrap_or_else(|| {
                if named(meta, &["Button"]) {
                    "text".into()
                } else {
                    "contained".into()
                }
            });
            ui.add_enabled_ui(enabled(meta) && !loading, |ui| {
                if let Some(col) = swatch {
                    if named(meta, &["LunaButtonSetting"]) {
                        look::row(
                            ui,
                            &mui,
                            &title,
                            &desc,
                            meta_links(meta),
                            links,
                            Place::Right { width: 32.0 },
                            |ui, _| {
                                if look::swatch_button(ui, &mui, col, &title).clicked() {
                                    changes.push((id.clone(), SettingValue::Click));
                                }
                            },
                        );
                    } else if look::swatch_button(ui, &mui, col, &title).clicked() {
                        changes.push((id.clone(), SettingValue::Click));
                    }
                } else if named(meta, &["LunaButtonSetting"]) {
                    let width = look::button_width(ui, label, &variant, loading);
                    look::row(
                        ui,
                        &mui,
                        &title,
                        &desc,
                        meta_links(meta),
                        links,
                        Place::Right { width },
                        |ui, _| {
                            if look::button(ui, &mui, label, &variant, Some(40.0), loading)
                                .clicked()
                            {
                                changes.push((id.clone(), SettingValue::Click));
                            }
                        },
                    );
                } else if look::button(ui, &mui, label, &variant, None, loading).clicked() {
                    changes.push((id.clone(), SettingValue::Click));
                }
            });
            true
        }
        _ => false,
    }
}

#[cfg(test)]
use crate::luna::LogLevel;
#[cfg(test)]
use drawer::download_line;

#[cfg(test)]
fn extras(ui: &mut Ui, palette: &Palette, locale: Locale, info: &PluginInfo, out: &mut Vec<Do>) {
    let snapshot = LunaSnapshot::default();
    drawer::draw_permissions_view(ui, palette, locale, info, &snapshot, out);
}

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;

/// A code editor a Luna plugin opened in a window of its own (Themer's
/// Monaco CSS editor), drawn as a window inside the app. Every edit goes
/// back to the plugin, so a theme changes as it is typed.
pub fn editor_window(app: &mut App, ctx: &egui::Context) {
    let plugins = &mut app.plugins;
    let Some(editor) = plugins.editor.as_mut() else {
        return;
    };
    let mut open = true;
    let mut changed = false;
    egui::Window::new(editor.title.clone())
        .id(egui::Id::new(("luna-editor", editor.window)))
        .open(&mut open)
        .default_size([640.0, 480.0])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                let response = ui.add(
                    egui::TextEdit::multiline(&mut editor.text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(24)
                        .lock_focus(true),
                );
                changed = response.changed();
            });
        });
    let window = editor.window;
    let text = editor.text.clone();
    if let Some(luna) = &plugins.luna {
        if changed {
            luna.editor_input(window, Some(text));
        }
        if !open {
            luna.editor_input(window, None);
        }
    }
    if !open {
        plugins.editor = None;
    }
}

#[cfg(test)]
mod update_and_denied_tests {
    use super::*;

    fn sample_plugin(name: &str, url: &str) -> PluginInfo {
        PluginInfo {
            name: name.into(),
            url: url.into(),
            version: Some("1.0.0".into()),
            description: None,
            author: None,
            author_url: None,
            author_avatar: None,
            homepage: None,
            hash: None,
            dev: None,
            update_available: true,
            latest_hash: None,
            tags: vec![],
            enabled: false,
            status: PluginStatus::Disabled,
            message: None,
            uses_dom: false,
            permissions: vec![],
            programs: vec![],
            account_writes: false,
            grants: vec![],
            has_settings: false,
            settings: None,
            logs: vec![],
            live_reload: false,
            hide_settings: false,
            has_stored: false,
            dependencies: vec![],
        }
    }

    #[test]
    fn plugins_view_key_invalidates_on_index_metadata_changes() {
        let snap = LunaSnapshot::default();
        let now = 1_700_000_000_i64;
        let base = Arc::new(Index::default());
        let k0 = plugins_view_key(&snap, &base, Locale::English, now);
        assert_eq!(plugins_view_key(&snap, &base, Locale::English, now), k0);

        let fetched = Arc::new(Index {
            fetched_at: Some(now),
            ..Index::default()
        });
        assert_ne!(plugins_view_key(&snap, &fetched, Locale::English, now), k0);

        let loading = Arc::new(Index {
            loading: true,
            ..Index::default()
        });
        assert_ne!(plugins_view_key(&snap, &loading, Locale::English, now), k0);

        let mut plugins = HashMap::new();
        plugins.insert(
            "https://example.test/p".into(),
            crate::plugins::store_index::PluginDates::default(),
        );
        let with_plugin = Arc::new(Index {
            plugins,
            ..Index::default()
        });
        assert_ne!(
            plugins_view_key(&snap, &with_plugin, Locale::English, now),
            k0
        );
    }

    #[test]
    fn submit_install_auto_probes_standard_store_base_urls() {
        let snap = LunaSnapshot::default();
        let mut field = InstallField::default();
        let mut out = Vec::new();
        submit_install(
            "https://example.github.io/luna-plugins/",
            &snap,
            &mut field,
            &mut out,
            Locale::English,
            0.0,
        );
        assert_eq!(
            out.first(),
            Some(&Do::AddStore(
                "https://example.github.io/luna-plugins".into()
            ))
        );
        out.clear();
        submit_install(
            "https://store.example.test",
            &snap,
            &mut field,
            &mut out,
            Locale::English,
            0.0,
        );
        assert_eq!(
            out.first(),
            Some(&Do::AddStore("https://store.example.test".into()))
        );
    }

    #[test]
    fn installed_store_update_routes_to_update_preserving_disabled_state() {
        let snap = LunaSnapshot {
            plugins: vec![sample_plugin("DiscordRPC", "https://store-a/DiscordRPC")],
            ..LunaSnapshot::default()
        };
        assert!(should_update_instead_of_install(
            &snap,
            None,
            "https://store-a/DiscordRPC"
        ));
        assert!(!should_update_instead_of_install(
            &snap,
            Some("https://store-a/DiscordRPC"),
            "https://store-a/DiscordRPC.mjs"
        ));
        assert!(!should_update_instead_of_install(
            &snap,
            None,
            "https://store-a/BrandNew"
        ));
    }
}
