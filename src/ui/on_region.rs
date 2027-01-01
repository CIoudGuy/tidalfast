//! Parts of the window in the colours of what lies on them.
//!
//! A native theme gives the sidebar, the bars, the queue, menus and dialogs
//! fills of their own, and may write other words there than on the page.

use egui::Ui;

use crate::app::App;
use crate::native_theme::RegionKind;
use crate::theme::{self, Palette};

/// `page`, the page's palette, as it is on region `kind`.
pub(crate) fn palette(page: &Palette, kind: RegionKind) -> Palette {
    super::plugin_dom::palette_on(kind).unwrap_or(*page)
}

/// The palette of the panels beside the page, the lyrics and the drawers,
/// which a theme paints like its play queue where it gives that a fill.
pub(crate) fn beside_page(page: &Palette) -> Palette {
    let queue = RegionKind::Queue;
    crate::native_theme::active()
        .filter(|theme| theme.region(queue).has_fill)
        .and_then(|_| crate::native_theme::palette_on(queue))
        .unwrap_or(*page)
}

/// The palette of a popup that is no menu (the search results, a toast), and
/// in its `overlay` what fills it: a theme's fill for menus, where it has one.
pub(crate) fn popup(page: &Palette) -> Palette {
    let menu = RegionKind::Menu;
    // The search results are drawn from the top bar, which has its own.
    let page = crate::native_theme::page_palette().unwrap_or(*page);
    let filled = crate::native_theme::active().is_some_and(|t| t.region(menu).has_fill);
    match super::plugin_dom::shown_on(menu).filter(|_| filled) {
        Some(overlay) => Palette {
            overlay,
            ..palette(&page, menu)
        },
        None => page,
    }
}

/// Draws region `kind`: for `add`, the app's palette and egui's own colours
/// are those of the region.
pub(crate) fn show<R>(
    app: &mut App,
    ui: &mut Ui,
    kind: RegionKind,
    add: impl FnOnce(&mut App, &mut Ui) -> R,
) -> R {
    let on = palette(&app.palette, kind);
    with(app, ui, on, add)
}

/// Draws `add` with `on` for the app's palette and egui's own colours.
pub(crate) fn with<R>(
    app: &mut App,
    ui: &mut Ui,
    on: Palette,
    add: impl FnOnce(&mut App, &mut Ui) -> R,
) -> R {
    let page = app.palette;
    if on == page {
        return add(app, ui);
    }
    let style = std::sync::Arc::clone(ui.style());
    app.palette = on;
    theme::apply_colors(ui, &on);
    let shown = add(app, ui);
    ui.set_style(style);
    app.palette = page;
    shown
}
