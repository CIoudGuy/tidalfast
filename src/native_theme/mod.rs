//! Native Tidalfast Theme Engine: pure-Rust `egui` theme data model, WCAG
//! contrast resolver, built-in presets, cached GPU canvas/glass painter,
//! disk persistence, and smart TidaLuna CSS importer.

pub mod importer;
pub mod paint;
pub mod presets;
pub mod resolve;
pub mod schema;
pub mod store;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use resolve::{
    RegionKind, ResolvedBorder, ResolvedCorners, ResolvedRegion, ResolvedRegions, ResolvedTheme,
    contrast_ratio, ensure_contrast, relative_luminance, resolve, resolve_variant,
};
pub use schema::{
    BackgroundLayer, BackgroundSpec, BorderStyle, CompatBadge, CornerStyle, FontStyle,
    ImportReport, MAX_BAR_MARGIN_BOTTOM, MAX_BAR_MARGIN_X, MAX_BG_LAYERS, MAX_BLUR_PX,
    MAX_BORDER_WIDTH, MAX_DOTS_SPACING, MAX_FLOAT_RADIUS, MAX_GRADIENT_STOPS, MAX_SIDEBAR_MARGIN,
    MAX_WALLPAPER_BYTES, NativeTheme, PaletteSpec, PlayerBarStyle, RegionGlassSpec, RegionsSpec,
    SCHEMA_VERSION, ScrollbarSpec, SidebarStyle, ThemeMode, ThemeVariant, WallpaperSource,
};
pub use store::NativeThemeStore;

static THEME_GEN: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ACTIVE: RefCell<Option<Arc<ResolvedTheme>>> = const { RefCell::new(None) };
}

/// Returns the active resolved native theme for the current UI thread, if any.
#[inline]
pub fn active() -> Option<Arc<ResolvedTheme>> {
    ACTIVE.with(|cell| cell.borrow().clone())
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
    }
}

/// Clears any active native theme and invalidates cached GPU theme textures.
pub fn clear() {
    set(None);
    crate::theme::set_monospace_override(false);
    paint::invalidate_caches();
    crate::ui::backdrop::invalidate_blur_cache();
}
