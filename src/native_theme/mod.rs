//! Native Tidalfast Theme Engine: pure-Rust `egui` theme data model, WCAG
//! contrast resolver, built-in presets, cached GPU canvas/glass painter,
//! disk persistence, and smart TidaLuna CSS importer.

pub mod boxes;
mod edge;
pub mod fonts;
pub mod importer;
pub mod paint;
pub mod presets;
pub mod ramp;
mod recolour;
pub mod resolve;
pub mod schema;
pub mod store;
mod words;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::theme::Palette;

pub use fonts::WebFont;
pub use resolve::{
    RegionKind, ResolvedBorder, ResolvedCorners, ResolvedRegion, ResolvedRegions, ResolvedTheme,
    contrast_ratio, ensure_contrast, over_view, relative_luminance, resolve, resolve_variant,
};
pub use schema::{
    BackgroundLayer, BackgroundSpec, BorderStyle, CompatBadge, CornerStyle, DataUriPayload,
    FontStyle, HeaderArtSpec, ImportReport, MAX_BAR_MARGIN_BOTTOM, MAX_BAR_MARGIN_X, MAX_BG_LAYERS,
    MAX_BLUR_PX, MAX_BORDER_WIDTH, MAX_DOTS_SPACING, MAX_FLOAT_RADIUS, MAX_GRADIENT_STOPS,
    MAX_SIDEBAR_MARGIN, MAX_WALLPAPER_BYTES, NativeTheme, PaletteSpec, PlayerBarStyle,
    RegionGlassSpec, RegionsSpec, SCHEMA_VERSION, ScrollbarSpec, SidebarStyle, ThemeMode,
    ThemeVariant, TitlesSpec, WallpaperSource,
};
pub use store::NativeThemeStore;
pub use words::{RegionInk, RegionWords, WordsSpec};

/// The id of a Theme Studio draft that has not been saved yet.
pub(crate) const DRAFT_ID: &str = "user:theme-studio-draft";

static THEME_GEN: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ACTIVE: RefCell<Option<Arc<ResolvedTheme>>> = const { RefCell::new(None) };
    /// The page's palette and what becomes of it on each region.
    static ON_REGIONS: RefCell<Option<(Palette, [Palette; RegionKind::ALL.len()])>> =
        const { RefCell::new(None) };
}

/// Returns the active resolved native theme for the current UI thread, if any.
#[inline]
pub fn active() -> Option<Arc<ResolvedTheme>> {
    ACTIVE.with(|cell| cell.borrow().clone())
}

/// The colours of the words and the parts on one region of the active theme,
/// which may write other words there than on the page or need others.
pub fn palette_on(kind: RegionKind) -> Option<Palette> {
    ON_REGIONS.with(|cell| {
        let on = cell.borrow();
        let at = RegionKind::ALL.iter().position(|k| *k == kind)?;
        Some(on.as_ref()?.1[at])
    })
}

/// The page's palette under the active theme.
pub fn page_palette() -> Option<Palette> {
    ON_REGIONS.with(|cell| cell.borrow().as_ref().map(|(page, _)| *page))
}

/// The palette the page is drawn in, a plugin's changes to the active theme's
/// included.
pub fn set_page_palette(page: Palette) {
    let theme = active();
    ON_REGIONS.with(|cell| {
        let mut on = cell.borrow_mut();
        match &theme {
            None => *on = None,
            Some(_) if on.as_ref().is_some_and(|(p, _)| *p == page) => {}
            Some(theme) => {
                let regions = RegionKind::ALL.map(|kind| theme.palette_on(kind, &page, None));
                *on = Some((page, regions));
            }
        }
    });
}

/// Whether a non-default native theme is currently active.
#[inline]
pub fn is_active() -> bool {
    ACTIVE.with(|cell| cell.borrow().is_some())
}

/// Monotonic generation bumped on every theme change or reset.
#[inline]
pub fn version() -> u64 {
    THEME_GEN.load(Ordering::Relaxed)
}

/// Installs or clears the active native theme snapshot on the UI thread.
pub fn set(theme: Option<Arc<ResolvedTheme>>) {
    let page = theme.as_ref().map(|t| t.palette);
    let changed = ACTIVE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let same = match (slot.as_ref(), theme.as_ref()) {
            (None, None) => true,
            (Some(a), Some(b)) => a.id == b.id && a.revision == b.revision && a.dark == b.dark,
            _ => false,
        };
        if !same {
            *slot = theme;
        }
        !same
    });
    if changed {
        THEME_GEN.fetch_add(1, Ordering::Relaxed);
        ON_REGIONS.with(|cell| cell.take());
        if let Some(page) = page {
            set_page_palette(page);
        }
    }
}

/// Clears any active native theme and invalidates cached GPU theme textures.
pub fn clear() {
    set(None);
    crate::theme::set_monospace_override(false);
    paint::invalidate_caches();
    crate::ui::backdrop::invalidate_blur_cache();
}
