//! Minimal, zero-bloat Settings tab for TidaLuna: 3 clean tonal grouped cards
//! (`Backup & Migration`, `Plugin Shortcuts`, `Developer`).

use std::path::PathBuf;
use std::sync::mpsc::{self, TryRecvError};

use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::luna::{LogLevel, import};

/// Developer log filter level segmented selector on the Settings tab.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum DevLogFilter {
    #[default]
    Off,
    Errors,
    Warnings,
    Info,
}

impl DevLogFilter {
    fn allows(self, level: LogLevel, show_debug: bool) -> bool {
        if level == LogLevel::Debug {
            return show_debug && self != DevLogFilter::Off;
        }
        match self {
            DevLogFilter::Off => false,
            DevLogFilter::Errors => matches!(level, LogLevel::Error),
            DevLogFilter::Warnings => matches!(level, LogLevel::Error | LogLevel::Warn),
            DevLogFilter::Info => {
                matches!(level, LogLevel::Error | LogLevel::Warn | LogLevel::Info)
            }
        }
    }
}

/// Draws the 3-card minimal Settings tab.
pub(super) fn draw(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    if let Some(tr) = &snapshot.transfer
        && tr.seq > page.transfer_seen
    {
        page.transfer_seen = tr.seq;
        page.transfer = Some(tr.result.clone());
        if let Ok(msg) = &tr.result {
            out.push(Do::Toast(msg.clone()));
        }
    }

    // Poll async dev-plugin folder picker if active.
    if let Some(rx) = &page.dev_pick_rx {
        match rx.try_recv() {
            Ok(Some(path)) => {
                page.dev_plugin_path = path.to_string_lossy().into_owned();
                page.dev_pick_rx = None;
            }
            Ok(None) | Err(TryRecvError::Disconnected) => {
                page.dev_pick_rx = None;
            }
            Err(TryRecvError::Empty) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
            }
        }
    }

    // Settings backup .json dropped onto the window.
    let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            })
            .collect()
    });
    if let Some(p) = dropped.into_iter().next() {
        page.import_path = p.to_string_lossy().into_owned();
        page.confirm = Some(Confirm::Import(p));
    }

    // 1. Backup & Migration
    group_card(ui, palette, "Backup & Migration", |ui| {
        // Export row
        setting_row(
            ui,
            12.0,
            |ui| {
                theme::text(ui, "Export", theme::medium(13.5), palette.text);
            },
            |ui| {
                if theme::soft_button(
                    ui,
                    palette,
                    Some(Icon::Download),
                    &t("Export Settings"),
                    false,
                )
                .clicked()
                {
                    out.push(Do::Export(page.include_code));
                }
                side_by_side(ui, |ui| {
                    let mut include = page.include_code;
                    if widgets::switch(ui, palette, &t("Include plugin source code"), &mut include)
                        .changed()
                    {
                        page.include_code = include;
                    }
                    caption(ui, "Include plugin code", palette.secondary);
                });
            },
        );
        match &page.transfer {
            Some(Ok(msg)) => {
                ui.add_space(4.0);
                caption(ui, msg, super::success_color(palette));
            }
            Some(Err(e)) => {
                ui.add_space(4.0);
                caption(ui, e, palette.danger);
            }
            None => {}
        }

        row_divider(ui, palette);

        // Import backup row
        setting_row(
            ui,
            8.0,
            |ui| {
                theme::text(ui, "Import backup", theme::medium(13.5), palette.text);
            },
            |ui| {
                let path = page.import_path.trim().trim_matches('"').to_string();
                if ui
                    .add_enabled_ui(!path.is_empty(), |ui| {
                        theme::soft_button(
                            ui,
                            palette,
                            Some(Icon::Upload),
                            &t("Import Settings"),
                            false,
                        )
                    })
                    .inner
                    .clicked()
                {
                    page.confirm = Some(Confirm::Import(PathBuf::from(path)));
                }
                let r = Frame::new()
                    .fill(super::input_fill(palette))
                    .stroke(Stroke::new(1.0, palette.hairline()))
                    .corner_radius(super::button_corner_radius())
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        widgets::text_edit(
                            ui,
                            locale,
                            egui::TextEdit::singleline(&mut page.import_path)
                                .hint_text(
                                    RichText::new("Backup .json path (or drop file)")
                                        .color(palette.dim),
                                )
                                .font(theme::regular(13.0))
                                .frame(egui::Frame::NONE)
                                .desired_width((ui.available_width() - 28.0).clamp(160.0, 340.0)),
                        )
                    })
                    .inner;
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::TextEdit,
                        true,
                        t("Settings file to import"),
                    )
                });
            },
        );
        if let Some(Confirm::Import(path)) = page.confirm.clone() {
            ui.add_space(8.0);
            let file = path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            caption(
                ui,
                &t("Import settings from {file}? Existing settings will be cleared and replaced.")
                    .replace("{file}", &file),
                palette.text,
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if theme::pill_button(ui, palette, &t("Import"), true).clicked() {
                    out.push(Do::Import(path.clone()));
                    page.confirm = None;
                }
                if theme::soft_button(ui, palette, None, &t("Cancel"), false).clicked() {
                    page.confirm = None;
                }
            });
        }

        row_divider(ui, palette);

        // Import from TidaLuna row
        import_row(ui, palette, locale, snapshot, page, out);

        row_divider(ui, palette);

        // Reset all row
        ui.horizontal(|ui| {
            theme::text(ui, "Reset all", theme::medium(13.5), palette.text);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if page.confirm == Some(Confirm::Reset) {
                    if theme::soft_button(ui, palette, None, &t("Cancel"), false).clicked() {
                        page.confirm = None;
                    }
                    if theme::pill_button(ui, palette, &t("Reset"), true).clicked() {
                        out.push(Do::ResetAll);
                        page.confirm = None;
                    }
                } else if theme::soft_button(ui, palette, Some(Icon::Trash), &t("Reset"), false)
                    .clicked()
                {
                    page.confirm = Some(Confirm::Reset);
                }
            });
        });
        if page.confirm == Some(Confirm::Reset) {
            ui.add_space(4.0);
            caption(
                ui,
                &t(
                    "Remove every Luna plugin, plugin setting and theme? Store URLs go back to TidaLuna's list.",
                ),
                palette.secondary,
            );
        }
    });

    ui.add_space(16.0);

    // 2. Plugin Shortcuts
    group_card(ui, palette, "Plugin Shortcuts", |ui| {
        if snapshot.shortcuts.is_empty() {
            caption(ui, "None registered", palette.dim);
        } else {
            for (idx, sc) in snapshot.shortcuts.iter().enumerate() {
                if idx > 0 {
                    row_divider(ui, palette);
                }
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        theme::text(ui, &sc.label, theme::medium(13.5), palette.text);
                        if !sc.plugin.is_empty() {
                            let label = crate::luna::author::format_handle(&sc.plugin)
                                .unwrap_or_else(|| sc.plugin.clone());
                            caption(ui, &label, palette.secondary);
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        super::status_dot_label(
                            ui,
                            palette,
                            if sc.enabled { "Active" } else { "Off" },
                            if sc.enabled {
                                super::success_color(palette)
                            } else {
                                palette.dim
                            },
                        );
                        if !sc.keys.trim().is_empty() {
                            Frame::new()
                                .fill(super::input_fill(palette))
                                .stroke(Stroke::new(1.0, palette.hairline()))
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&sc.keys)
                                            .font(egui::FontId::monospace(12.0))
                                            .color(palette.text),
                                    );
                                });
                        }
                    });
                });
            }
        }
    });

    ui.add_space(16.0);

    // 3. Developer
    group_card(ui, palette, "Developer", |ui| {
        // Developer log level segmented control
        setting_row(
            ui,
            8.0,
            |ui| {
                theme::text(ui, "Developer log", theme::medium(13.5), palette.text);
            },
            |ui| {
                let levels = [
                    (DevLogFilter::Off, "Off"),
                    (DevLogFilter::Errors, "Errors"),
                    (DevLogFilter::Warnings, "Warnings"),
                    (DevLogFilter::Info, "Info"),
                ];
                segmented_choice(ui, palette, &levels, &mut page.dev_log_filter);
            },
        );

        row_divider(ui, palette);

        // Install dev plugin local path/folder picker row
        setting_row(
            ui,
            8.0,
            |ui| {
                theme::text(ui, "Install dev plugin", theme::medium(13.5), palette.text);
            },
            |ui| {
                let path = page.dev_plugin_path.trim().to_string();
                let mut submit = false;
                side_by_side(ui, |ui| {
                    if ui
                        .add_enabled_ui(!path.is_empty(), |ui| {
                            theme::soft_button(ui, palette, None, &t("Install"), false)
                        })
                        .inner
                        .clicked()
                    {
                        submit = true;
                    }
                    let picking = page.dev_pick_rx.is_some();
                    if ui
                        .add_enabled_ui(!picking, |ui| {
                            theme::soft_button(
                                ui,
                                palette,
                                Some(Icon::Folder),
                                if picking { "Choosing..." } else { "Browse" },
                                false,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        let (tx, rx) = mpsc::channel();
                        let wake = ui.ctx().clone();
                        if std::thread::Builder::new()
                            .name("luna-dev-pick".into())
                            .spawn(move || {
                                let picked = rfd::FileDialog::new().pick_folder();
                                let _ = tx.send(picked);
                                wake.request_repaint();
                            })
                            .is_ok()
                        {
                            page.dev_pick_rx = Some(rx);
                        }
                    }
                });
                let edit = Frame::new()
                    .fill(super::input_fill(palette))
                    .stroke(Stroke::new(1.0, palette.hairline()))
                    .corner_radius(super::button_corner_radius())
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        widgets::text_edit(
                            ui,
                            locale,
                            egui::TextEdit::singleline(&mut page.dev_plugin_path)
                                .hint_text(
                                    RichText::new("Local folder or http://127.0.0.1:3000")
                                        .color(palette.dim),
                                )
                                .font(theme::regular(13.0))
                                .frame(egui::Frame::NONE)
                                .desired_width((ui.available_width() - 28.0).clamp(150.0, 280.0)),
                        )
                    })
                    .inner;
                if edit.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !path.is_empty()
                {
                    submit = true;
                }
                if submit {
                    out.push(Do::InstallDev(path));
                    page.dev_plugin_path.clear();
                }
            },
        );

        row_divider(ui, palette);

        // Compact Redux & IPC logging switches (@luna/dev)
        let log = &snapshot.dev_log;
        let mut next = log.clone();
        setting_row(
            ui,
            10.0,
            |ui| {
                theme::text(
                    ui,
                    t("Render redux events"),
                    theme::medium(13.0),
                    palette.text,
                );
            },
            |ui| {
                let mut on = log.redux;
                if widgets::switch(ui, palette, &t("Render redux events"), &mut on).changed() {
                    next.redux = on;
                }
                let draft = page
                    .filter_draft
                    .get_or_insert_with(|| log.redux_filter.clone());
                let r = Frame::new()
                    .fill(super::input_fill(palette))
                    .stroke(Stroke::new(1.0, palette.hairline()))
                    .corner_radius(super::button_corner_radius())
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(draft)
                                .hint_text(".*")
                                .font(egui::FontId::monospace(12.0))
                                .frame(egui::Frame::NONE)
                                .desired_width(130.0),
                        )
                    })
                    .inner;
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::TextEdit,
                        true,
                        t("Event regex filter"),
                    )
                });
                if r.lost_focus() && *draft != log.redux_filter {
                    next.redux_filter = draft.clone();
                }
                if !r.has_focus() && !r.lost_focus() {
                    page.filter_draft = None;
                }
            },
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut native = log.ipc_native;
                if widgets::switch(ui, palette, &t("Native IPC"), &mut native).changed() {
                    next.ipc_native = native;
                }
                caption(ui, &t("Native IPC"), palette.secondary);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut render = log.ipc_render;
                if widgets::switch(ui, palette, &t("Render IPC"), &mut render).changed() {
                    next.ipc_render = render;
                }
                caption(ui, &t("Render IPC"), palette.secondary);
            });
            let mut guide = |ui: &mut Ui| {
                if theme::link(
                    ui,
                    t("Making plugins for Tidalfast"),
                    theme::regular(12.5),
                    palette.secondary,
                )
                .clicked()
                {
                    out.push(Do::OpenUrl(MAKING_PLUGINS_URL.to_string()));
                }
            };
            if ui.max_rect().width() < STACKED_ROW_W {
                guide(ui);
            } else {
                ui.with_layout(Layout::right_to_left(Align::Center), guide);
            }
        });
        if next != *log {
            out.push(Do::SetDevLog(next));
        }

        // Collapsible live log console: hidden cleanly when Developer log is Off.
        if page.dev_log_filter != DevLogFilter::Off {
            row_divider(ui, palette);
            developer_console(ui, palette, locale, snapshot, page, out);
        }
    });
}

/// Narrower than this, a row's controls go on their own lines under its name:
/// at its end they would run over the name and off the page.
const STACKED_ROW_W: f32 = 400.0;

/// A setting's name with its controls at the end of the line, `spacing`
/// apart.
fn setting_row(
    ui: &mut Ui,
    spacing: f32,
    name: impl FnOnce(&mut Ui),
    controls: impl FnOnce(&mut Ui),
) {
    if ui.available_width() < STACKED_ROW_W {
        name(ui);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            controls(ui);
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            name(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                controls(ui);
            });
        });
    }
}

/// Controls of a [`setting_row`] that stay on one line when it is stacked. At
/// the end of a line they already are, and a row of their own there would sit
/// lower than the button before it.
fn side_by_side(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    if ui.layout().prefer_right_to_left() {
        add(ui);
    } else {
        ui.horizontal(add);
    }
}

fn group_card(ui: &mut Ui, palette: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    super::card(ui, palette, false, |ui| {
        ui.add_space(4.0);
        theme::text(ui, title, theme::semibold(15.0), palette.text);
        ui.add_space(12.0);
        add(ui);
        ui.add_space(2.0);
    });
}

fn row_divider(ui: &mut Ui, palette: &Palette) {
    ui.add_space(10.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, palette.hairline());
    ui.add_space(10.0);
}

fn segmented_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    palette: &Palette,
    opts: &[(T, &str)],
    active: &mut T,
) {
    let track_r = super::pill_track_radius();
    let tile_r = super::pill_tile_radius();
    let track_fill = super::pill_track_fill(palette);
    let tile_fill = super::pill_active_fill(palette);
    let hover_fill = super::pill_hover_fill(palette);
    let track_stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, palette.hairline()));
    let measured: Vec<_> = opts
        .iter()
        .map(|&(val, label)| {
            let selected = *active == val;
            let col = if selected {
                palette.text
            } else {
                palette.secondary
            };
            let font = if selected {
                theme::semibold(12.0)
            } else {
                theme::medium(12.0)
            };
            let galley = ui.painter().layout_no_wrap(label.to_string(), font, col);
            let w = galley.size().x + 18.0;
            (val, label, selected, col, galley, w)
        })
        .collect();
    let inner_w: f32 =
        measured.iter().map(|m| m.5).sum::<f32>() + 2.0 * (measured.len().saturating_sub(1) as f32);
    Frame::new()
        .fill(track_fill)
        .stroke(track_stroke)
        .corner_radius(track_r)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w, 26.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (val, label, selected, col, galley, w) in measured {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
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
                        ui.painter().galley(
                            egui::pos2(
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
                                label,
                            )
                        });
                        if resp.clicked() {
                            *active = val;
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                },
            );
        });
}

fn import_row(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    if let ImportState::Scanning(rx) = &page.import {
        match rx.try_recv() {
            Ok(Ok(scan)) => {
                let picked = scan
                    .plugins
                    .iter()
                    .map(|p| !p.dev && !snapshot.plugins.iter().any(|i| i.name == p.name))
                    .collect();
                page.import = ImportState::Ready {
                    scan,
                    picked,
                    add_stores: true,
                };
            }
            Ok(Err(e)) => page.import = ImportState::Failed(e),
            Err(TryRecvError::Empty) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
            }
            Err(TryRecvError::Disconnected) => {
                page.import = ImportState::Failed(t("The scan stopped unexpectedly."))
            }
        }
    }
    let scanning = matches!(page.import, ImportState::Scanning(_));
    setting_row(
        ui,
        8.0,
        |ui| {
            theme::text(
                ui,
                "Import from TidaLuna",
                theme::medium(13.5),
                palette.text,
            );
        },
        |ui| {
            if scanning {
                caption(ui, &t("Reading…"), palette.dim);
            }
            if ui
                .add_enabled_ui(!scanning, |ui| {
                    theme::soft_button(
                        ui,
                        palette,
                        Some(Icon::Search),
                        &t("Scan TIDAL install"),
                        false,
                    )
                })
                .inner
                .clicked()
            {
                let (tx, rx) = mpsc::channel();
                let ctx = ui.ctx().clone();
                let spawned = std::thread::Builder::new()
                    .name("luna-import-scan".into())
                    .spawn(move || {
                        let _ = tx.send(import::scan_default());
                        ctx.request_repaint();
                    });
                page.import = match spawned {
                    Ok(_) => ImportState::Scanning(rx),
                    Err(e) => ImportState::Failed(e.to_string()),
                };
            }
        },
    );

    let mut finished = None;
    match &mut page.import {
        ImportState::Failed(e) => {
            ui.add_space(6.0);
            caption(ui, e, palette.danger);
        }
        ImportState::Done(msg) => {
            ui.add_space(6.0);
            caption(ui, msg, super::success_color(palette));
        }
        ImportState::Ready {
            scan,
            picked,
            add_stores,
        } => {
            ui.add_space(8.0);
            if scan.plugins.is_empty() {
                caption(ui, &t("No installed plugins found."), palette.secondary);
            }
            for (plugin, pick) in scan.plugins.iter().zip(picked.iter_mut()) {
                let already = snapshot.plugins.iter().any(|i| i.name == plugin.name);
                let mut desc = vec![if plugin.enabled {
                    t("Enabled")
                } else {
                    t("Off")
                }];
                if let Some(v) = &plugin.version {
                    desc.insert(0, v.clone());
                }
                if plugin.dev {
                    desc.push(t("Dev install (loads from a local dev server)"));
                }
                if plugin.storage.is_some() {
                    desc.push(t("Has saved settings"));
                }
                if already {
                    desc.push(t("Already installed"));
                }
                widgets::setting_row(ui, palette, &plugin.name, &desc.join("  ·  "), |ui| {
                    ui.add_enabled_ui(!already, |ui| {
                        widgets::switch(ui, palette, &plugin.name, pick);
                    });
                });
            }
            let missing: Vec<&String> = scan
                .stores
                .iter()
                .filter(|u| !snapshot.stores.iter().any(|s| s.url == norm_store(u)))
                .collect();
            let new_themes: Vec<&import::ImportTheme> = scan
                .themes
                .iter()
                .filter(|th| !snapshot.themes.iter().any(|x| x.url == th.url))
                .collect();
            if !missing.is_empty() || !new_themes.is_empty() {
                widgets::setting_row(
                    ui,
                    palette,
                    &format!(
                        "{} ({}, {})",
                        t("Add the store URLs and themes"),
                        missing.len(),
                        new_themes.len()
                    ),
                    "",
                    |ui| {
                        widgets::switch(ui, palette, "stores", add_stores);
                    },
                );
            }
            let n = picked.iter().filter(|p| **p).count();
            ui.add_space(6.0);
            if ui
                .add_enabled_ui(
                    n > 0 || (*add_stores && (!missing.is_empty() || !new_themes.is_empty())),
                    |ui| {
                        theme::pill_button(
                            ui,
                            palette,
                            &format!("{} ({n})", t("Import selected")),
                            true,
                        )
                    },
                )
                .inner
                .clicked()
            {
                if *add_stores {
                    out.extend(missing.iter().map(|u| Do::AddStore((*u).clone())));
                    for th in &new_themes {
                        out.push(Do::InstallTheme(th.url.clone()));
                        if !th.enabled {
                            out.push(Do::SetThemeEnabled(th.url.clone(), false));
                        }
                    }
                }
                for (plugin, pick) in scan.plugins.iter().zip(picked.iter()) {
                    if *pick {
                        out.push(Do::ImportPlugin(
                            plugin.url.clone(),
                            plugin.enabled,
                            plugin.storage.clone(),
                        ));
                    }
                }
                finished = Some(format!("{} {n}", t("Importing plugins:")));
            }
        }
        ImportState::Idle | ImportState::Scanning(_) => {}
    }
    if let Some(msg) = finished {
        page.import = ImportState::Done(msg);
    }
}

fn developer_console(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    page: &mut PageState,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let effective_filter = page.dev_log_filter;
    let cleared_at = page.dev_log_cleared_at;
    let log_count: usize =
        snapshot.plugins.iter().map(|p| p.logs.len()).sum::<usize>() + snapshot.runtime_log.len();
    let key = (
        snapshot.version,
        page.show_debug,
        effective_filter as usize,
        log_count
            ^ cleared_at.map_or(0, |t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as usize)
            }),
    );
    if page.dev_log_view.as_ref().is_none_or(|v| v.key != key) {
        let mut rows: Vec<(std::time::SystemTime, Option<usize>, usize)> = snapshot
            .plugins
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.logs
                    .iter()
                    .enumerate()
                    .map(move |(li, l)| (l, Some(pi), li))
            })
            .chain(
                snapshot
                    .runtime_log
                    .iter()
                    .enumerate()
                    .map(|(li, l)| (l, None, li)),
            )
            .filter(|(l, _, _)| {
                cleared_at.is_none_or(|cut| l.at > cut)
                    && effective_filter.allows(l.level, page.show_debug)
            })
            .map(|(l, pi, li)| (l.at, pi, li))
            .collect();
        let total = rows.len();
        rows.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
        rows.truncate(200);
        page.dev_log_view = Some(DevLogView {
            key,
            total,
            entries: rows.into_iter().map(|(_, pi, li)| (pi, li)).collect(),
        });
    }
    let Some(view) = page.dev_log_view.as_ref() else {
        return;
    };
    let header_text = format!("{} ({})", t("Plugin logs"), view.total);
    let mut copy_clicked = false;
    let mut clear_clicked = false;
    egui::CollapsingHeader::new(
        RichText::new(header_text)
            .font(theme::medium(13.0))
            .color(palette.text),
    )
    .id_salt("luna-developer-log")
    .default_open(true)
    .show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut on = page.show_debug;
            if widgets::switch(ui, palette, &t("Show debug lines"), &mut on).changed() {
                page.show_debug = on;
            }
            caption(ui, "Show debug", palette.secondary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if super::drawer::compact_btn(ui, palette, &t("Copy"), false).clicked() {
                    copy_clicked = true;
                }
                if super::drawer::compact_btn(ui, palette, &t("Clear"), false).clicked() {
                    clear_clicked = true;
                }
            });
        });
        ui.add_space(6.0);
        if view.total == 0 {
            caption(ui, &t("Nothing logged yet."), palette.dim);
        } else {
            Frame::new()
                .fill(super::input_fill(palette))
                .stroke(Stroke::new(1.0, palette.hairline()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("luna-dev-console-scroll")
                        .max_height(220.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for &(pi, li) in &view.entries {
                                match pi {
                                    Some(pi) => {
                                        if let Some(p) = snapshot.plugins.get(pi)
                                            && let Some(line) = p.logs.get(li)
                                        {
                                            super::drawer::log_row(
                                                ui,
                                                palette,
                                                line,
                                                Some(p.name.as_str()),
                                            );
                                        }
                                    }
                                    None => {
                                        if let Some(line) = snapshot.runtime_log.get(li) {
                                            super::drawer::log_row(
                                                ui,
                                                palette,
                                                line,
                                                Some("Tidalfast"),
                                            );
                                        }
                                    }
                                }
                            }
                        });
                });
        }
    });
    if copy_clicked {
        let mut text = String::new();
        if let Some(view) = page.dev_log_view.as_ref() {
            for &(pi, li) in &view.entries {
                let pair = match pi {
                    Some(pi) => snapshot
                        .plugins
                        .get(pi)
                        .and_then(|p| p.logs.get(li).map(|l| (l, p.name.as_str()))),
                    None => snapshot.runtime_log.get(li).map(|l| (l, "Tidalfast")),
                };
                if let Some((line, who)) = pair {
                    text.push_str(&format!(
                        "{}  {}  {}  {}\n",
                        super::drawer::log_time(line.at),
                        super::drawer::level_name(line.level),
                        who,
                        line.message
                    ));
                }
            }
        }
        ui.ctx().copy_text(text);
        out.push(Do::Toast("Copied logs".into()));
    }
    if clear_clicked {
        page.dev_log_cleared_at = Some(std::time::SystemTime::now());
        page.dev_log_view = None;
    }
}
