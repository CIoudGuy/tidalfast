//! TIDAL's desktop title bar on Windows: a 28-point strip across the whole
//! window with the menu button and the app's name at the left, the window
//! buttons at the right, and the rest dragging the window. Everything else
//! (sidebar, top bar, now-playing view) starts under it. macOS keeps its
//! traffic lights and Linux its own caption buttons in the top bar.

use egui::{Align, Layout, Sense, Stroke, pos2, vec2};

use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Dialog, Page};
use crate::theme::{self, Palette};

use super::widgets;

/// The strip's height, as in TIDAL's desktop app.
pub(crate) const HEIGHT: f32 = 28.0;

/// The menu button's square.
const MENU_BUTTON: f32 = 28.0;

/// Whether the title bar shows: Windows with the custom title bar, outside
/// full screen.
pub(crate) fn visible(ctx: &egui::Context) -> bool {
    !cfg!(target_os = "linux") && super::windows_chrome_visible_here(ctx)
}

/// The room the title bar takes at the top of the window.
pub(crate) fn height(ctx: &egui::Context) -> f32 {
    if visible(ctx) { HEIGHT } else { 0.0 }
}

/// Keeps the title bar's room at the top of `ui` when the content row is
/// pulled up under it (`row_shift < 0`), so the page paints beneath the bar
/// and [`show_over_page`] composites the bar on top of it afterward.
pub fn keep_room(ui: &mut egui::Ui) {
    egui::Panel::top("title-bar-room")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |_| {});
}

/// Paints the title bar over the content that reached beneath it at the top of
/// `window`.
pub fn show_over_page(app: &mut App, ui: &mut egui::Ui, window: egui::Rect) {
    let strip = egui::Rect::from_min_size(window.min, vec2(window.width(), HEIGHT));
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(strip));
    show(app, &mut bar);
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    // NativeFullscreen hides TIDAL's top bar (`[class^=_bar]`).
    if !visible(ui.ctx()) || super::plugin_dom::hidden(crate::luna::dom_anchors::keys::BAR) {
        return;
    }
    let native = crate::native_theme::active();
    let bar_open = !super::now_playing::open(app);
    // Now Playing paints over a dark backdrop even in Light mode (unless a
    // theme explicitly lightens it), so keep the title bar text and menu icon
    // on the dark palette while it is open.
    let native_light_np = native
        .as_deref()
        .is_some_and(|nt| nt.override_now_playing_bg && !nt.dark);
    let bar_palette = if !bar_open
        && !native_light_np
        && (app.palette.dark || !super::plugin_dom::now_playing_is_light_themed(ui.ctx()))
    {
        Palette::dark()
    } else {
        app.palette
    };
    let menu_palette = app.palette;
    let backdrop = (native.is_none() && bar_open)
        .then(|| super::plugin_dom::backdrop_fill(crate::luna::dom_anchors::keys::BAR))
        .flatten()
        .and_then(|(backdrop, own)| {
            let own = own.unwrap_or(egui::Color32::TRANSPARENT);
            (own.a() < 255).then_some((backdrop, own))
        });
    let native_titlebar_region = native.as_deref().is_some_and(|nt| {
        let reg = nt.region(crate::native_theme::RegionKind::Titlebar);
        reg.has_fill || reg.has_glass()
    });
    let bar_fill = if backdrop.is_some() || !bar_open {
        egui::Color32::TRANSPARENT
    } else if let Some(nt) = native.as_deref() {
        if native_titlebar_region || nt.has_canvas_bg() {
            egui::Color32::TRANSPARENT
        } else {
            bar_palette.window
        }
    } else {
        super::plugin_dom::surface(crate::luna::dom_anchors::keys::BAR, bar_palette.window)
    };
    egui::Panel::top("title-bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        // Over the now-playing view's backdrop, as in TIDAL.
        .frame(egui::Frame::new().fill(bar_fill))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            super::plugin_dom::note(|f| f.shell.bar = super::plugin_dom::rect(rect));
            if bar_open {
                if let Some(nt) = native.as_deref() {
                    if native_titlebar_region {
                        crate::native_theme::paint::paint_region_bg(
                            ui,
                            rect,
                            egui::CornerRadius::ZERO,
                            crate::native_theme::RegionKind::Titlebar,
                            nt,
                        );
                    }
                } else if let Some((backdrop, own)) = &backdrop {
                    super::backdrop::paint(ui.painter(), rect, egui::CornerRadius::ZERO, backdrop);
                    if own.a() > 0 {
                        ui.painter()
                            .rect_filled(rect, egui::CornerRadius::ZERO, *own);
                    }
                    super::plugin_dom::paint_layers_over_backdrop(
                        ui,
                        crate::luna::dom_anchors::keys::BAR,
                        rect,
                        None,
                    );
                } else {
                    if bar_fill.a() > 0 {
                        super::plugin_dom::claim_fill_of(crate::luna::dom_anchors::keys::BAR);
                    }
                    super::plugin_dom::paint_host_layers(
                        ui,
                        crate::luna::dom_anchors::keys::BAR,
                        rect,
                    );
                }
            }
            // Registered first so the menu button keeps its clicks.
            super::titlebar_drag(ui, rect);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_space(6.0);
                    menu_button(app, ui, &bar_palette, &menu_palette);
                    // The app's name is TIDAL's `._title_a453dad`: custom-fonts
                    // rewrites it ("TIDALuna") and appends its Comic Sans tag.
                    let key = crate::luna::dom_anchors::keys::BAR_TITLE;
                    let shown = super::plugin_dom::text(key, "Tidalfast");
                    let title_look = super::plugin_dom::anchor_look(key);
                    let color = super::plugin_dom::look_text(
                        key,
                        title_look.as_deref(),
                        bar_palette.secondary,
                    );
                    let name = theme::text(ui, shown.as_ref(), theme::semibold(12.0), color);
                    super::plugin_dom::note(|f| {
                        f.shell.bar_title = super::plugin_dom::rect(name.rect)
                    });
                    // What a plugin writes into the name runs on from it.
                    let spacing = ui.spacing().item_spacing.x;
                    ui.add_space(-spacing);
                    super::plugin_slots::inline_sized(
                        ui,
                        key,
                        crate::luna::dom::Position::Append,
                        12.0,
                    );
                    ui.add_space(spacing);
                    // discord-utils and the like append to the top bar.
                    super::plugin_slots::inline(
                        ui,
                        crate::luna::dom_anchors::keys::BAR,
                        crate::luna::dom::Position::Append,
                    );
                },
            );
        });
}

fn menu_button(app: &mut App, ui: &mut egui::Ui, bar_palette: &Palette, menu_palette: &Palette) {
    let locale = app.locale;
    let label = gettext(locale, "Menu");
    let (rect, response) = ui.allocate_exact_size(vec2(MENU_BUTTON, MENU_BUTTON), Sense::click());
    let open = crate::ui::widgets::menu_popup(&response).is_open();
    // TIDAL's menu button, its three lines the button's `svg`.
    super::plugin_dom::note(|f| {
        let icon = egui::Rect::from_center_size(rect.center(), vec2(14.0, 12.0));
        f.shell.bar_menu = super::plugin_dom::rect(rect)
            .zip(super::plugin_dom::rect(icon))
            .map(|(b, i)| [b, i]);
    });
    if ui.is_rect_visible(rect) {
        if response.hovered() || open {
            ui.painter()
                .rect_filled(rect.shrink(2.0), 4.0, bar_palette.surface_hover);
        }
        let menu_key = crate::luna::dom_anchors::keys::BAR_MENU;
        let menu_look = super::plugin_dom::anchor_look(menu_key);
        let base_color = if response.hovered() || open {
            bar_palette.text
        } else {
            bar_palette.secondary
        };
        let color = super::plugin_dom::look_text(menu_key, menu_look.as_deref(), base_color);
        let center = rect.center();
        for dy in [-4.0, 0.0, 4.0] {
            ui.painter().line_segment(
                [
                    pos2(center.x - 6.0, center.y + dy),
                    pos2(center.x + 6.0, center.y + dy),
                ],
                Stroke::new(1.2, color),
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    let response = response.on_hover_text(label.as_ref());
    crate::ui::widgets::menu_popup(&response)
        .frame(widgets::menu_frame(menu_palette))
        .align(egui::RectAlign::BOTTOM_START)
        .show(|ui| {
            ui.set_width(232.0);
            menu_contents(app, ui, menu_palette);
        });
}

/// TIDAL's menu (File, View, Playback, Help) and Tidalfast's own windows
/// and pages after it. Signed-in commands stay hidden until signed in.
fn menu_contents(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let locale = app.locale;
    let signed_in = app.user.is_some();
    let mut pick = |ui: &mut egui::Ui, label: &str, action: Action| {
        if widgets::menu_item(ui, palette, None, label) {
            app.actions.push(action);
        }
    };
    widgets::menu_submenu(ui, palette, None, &gettext(locale, "File"), |ui| {
        ui.set_width(220.0);
        if signed_in {
            pick(
                ui,
                &gettext(locale, "New playlist"),
                Action::ShowDialog(Dialog::CreatePlaylist {
                    name: String::new(),
                    public: false,
                    add_uris: Vec::new(),
                    description: String::new(),
                }),
            );
            pick(
                ui,
                &gettext(locale, "Settings"),
                Action::Open(Page::Settings),
            );
            pick(
                ui,
                &gettext(locale, "Sign out"),
                Action::ShowDialog(Dialog::ConfirmSignOut),
            );
        }
        pick(ui, &gettext(locale, "Quit"), Action::Quit);
    });
    widgets::menu_submenu(ui, palette, None, &gettext(locale, "View"), |ui| {
        ui.set_width(220.0);
        if signed_in {
            pick(ui, &gettext(locale, "Home"), Action::Open(Page::Home));
            pick(ui, &gettext(locale, "Search"), Action::FocusSearch);
            pick(ui, &gettext(locale, "Play queue"), Action::ToggleQueuePanel);
            pick(
                ui,
                &gettext(locale, "Toggle sidebar"),
                Action::ToggleSidebar,
            );
        }
        pick(
            ui,
            &gettext(locale, "Full screen"),
            Action::ToggleWindowFullscreen,
        );
    });
    if signed_in {
        widgets::menu_submenu(ui, palette, None, &gettext(locale, "Playback"), |ui| {
            ui.set_width(220.0);
            pick(ui, &gettext(locale, "Play/Pause"), Action::TogglePlay);
            pick(ui, &gettext(locale, "Next"), Action::Next);
            pick(ui, &gettext(locale, "Previous"), Action::Previous);
            pick(ui, &gettext(locale, "Shuffle"), Action::ToggleShuffle);
            pick(ui, &gettext(locale, "Repeat"), Action::CycleRepeat);
        });
    }
    widgets::menu_submenu(ui, palette, None, &gettext(locale, "Help"), |ui| {
        ui.set_width(220.0);
        if signed_in {
            pick(
                ui,
                &gettext(locale, "Keyboard shortcuts"),
                Action::ShowDialog(Dialog::Shortcuts),
            );
        }
        pick(
            ui,
            &gettext(locale, "Check for updates"),
            Action::CheckForUpdates,
        );
    });
    if signed_in && app.settings.plugins.luna_enabled {
        widgets::menu_separator(ui, palette);
        pick(ui, &gettext(locale, "Plugins"), Action::Open(Page::Plugins));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(name: &str) -> App {
        let root = crate::paths::unique_test_dir(&format!("titlebar-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.backend.set_offline(true);
        app
    }

    #[test]
    fn signed_out_titlebar_menu_hides_playback_and_signed_in_items() {
        let mut app = test_app("signed-out");
        app.user = None;
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    pos2(0.0, 0.0),
                    vec2(400.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| menu_contents(&mut app, ui, &palette),
        );
        out.textures_delta.clear();
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(!texts.iter().any(|t| t == "Playback"), "got {texts:?}");
        assert!(texts.iter().any(|t| t == "File"), "got {texts:?}");
        app.backend.shutdown();
    }
}
