//! Modal dialogs: playlist details, confirmations, shortcuts.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Stroke};

use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext};
use crate::model::{Action, Dialog};
use crate::theme;

pub(crate) fn overlay_palette(palette: &theme::Palette, fill: egui::Color32) -> theme::Palette {
    if super::plugin_dom::readable_text(palette.text, egui::Color32::TRANSPARENT, fill).is_some() {
        return *palette;
    }
    let dark =
        super::plugin_dom::readable_text(egui::Color32::WHITE, egui::Color32::TRANSPARENT, fill)
            .is_some();
    let fallback = if dark {
        theme::Palette::dark()
    } else {
        theme::Palette::light()
    };
    theme::Palette {
        dark,
        window: fill,
        overlay: fill,
        text: fallback.text,
        secondary: fallback.secondary,
        dim: fallback.dim,
        surface: fallback.surface,
        surface_hover: fallback.surface_hover,
        surface_active: fallback.surface_active,
        outline: fallback.outline,
        ..*palette
    }
}

/// The palette of a dialog, which its `overlay` fills.
pub(crate) fn dialog_palette(page: &theme::Palette) -> theme::Palette {
    let own = super::on_region::palette(page, crate::native_theme::RegionKind::Dialog);
    overlay_palette(&own, own.overlay)
}

#[derive(Clone, Copy)]
struct DialogOpenGuard {
    tag: std::mem::Discriminant<Dialog>,
    upload_tag: Option<std::mem::Discriminant<crate::uploads::UploadDialog>>,
    opened_frame: u64,
    last_frame: u64,
    opened_at: f64,
    opened_pos: Option<egui::Pos2>,
}

const POPUP_OPEN_BEFORE_UI_KEY: &str = "dialog-popup-open-before-ui";
const INITIAL_FOCUS_PENDING_KEY: &str = "dialog-initial-focus-pending";
const DIALOG_CLOSE_BUTTON_KEY: &str = "dialog-close-button-id";

/// Returns true once when a newly opened dialog should claim keyboard focus on
/// its first interactive control, even if a background widget held focus.
pub(super) fn take_initial_focus(ui: &egui::Ui) -> bool {
    let id = egui::Id::new(INITIAL_FOCUS_PENDING_KEY);
    ui.ctx().data_mut(|d| {
        if d.get_temp::<bool>(id).unwrap_or(false) {
            d.insert_temp(id, false);
            true
        } else {
            false
        }
    })
}

fn is_tidal_card(dialog: &Dialog) -> bool {
    matches!(
        dialog,
        Dialog::CreatePlaylist { .. }
            | Dialog::EditPlaylist { .. }
            | Dialog::FolderName { .. }
            | Dialog::ConfirmDeletePlaylist { .. }
            | Dialog::ConfirmSignOut
            | Dialog::ConfirmClearActivityStats
            | Dialog::ConfirmDeleteTheme { .. }
            | Dialog::TrackCredits { .. }
            | Dialog::Collaborators { .. }
            | Dialog::Upload(_)
            | Dialog::UploadArtistOnboarding { .. }
            | Dialog::EditProfile
            | Dialog::ReportProfile
    )
}

fn modal_width(dialog: &Dialog, viewport_width: f32) -> f32 {
    let max_width = (viewport_width - 80.0).max(280.0);
    let target = if let Dialog::Upload(upload) = dialog {
        super::uploads::dialog_width(upload, viewport_width)
    } else if matches!(dialog, Dialog::EditProfile) {
        480.0
    } else if matches!(dialog, Dialog::ReportProfile) {
        440.0
    } else if matches!(dialog, Dialog::ArtistBio { .. } | Dialog::Blocked) || is_tidal_card(dialog)
    {
        570.0
    } else if matches!(dialog, Dialog::WhatsNew { .. }) {
        820.0
    } else if matches!(dialog, Dialog::Shortcuts) {
        // TIDAL's card is 1020 wide, 24 inside.
        972.0_f32.min((viewport_width - 128.0).max(280.0))
    } else {
        420.0
    };
    target.min(max_width)
}

fn modal_media_item_ids(items: &[crate::api::models::PlayableItem]) -> Vec<serde_json::Value> {
    items
        .iter()
        .map(|item| {
            let id = super::plugin_dom::uri_id(item.uri());
            id.parse::<u64>()
                .map_or_else(|_| serde_json::json!(id), |n| serde_json::json!(n))
        })
        .collect()
}

pub(crate) fn note_popup_open_before_ui(ctx: &egui::Context) {
    let frame_nr = ctx.cumulative_frame_nr();
    let open = egui::Popup::is_any_open(ctx);
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::new(POPUP_OPEN_BEFORE_UI_KEY), (frame_nr, open));
    });
}

fn popup_open_before_ui(ctx: &egui::Context) -> bool {
    let frame_nr = ctx.cumulative_frame_nr();
    ctx.data(|d| {
        d.get_temp::<(u64, bool)>(egui::Id::new(POPUP_OPEN_BEFORE_UI_KEY))
            .is_some_and(|(recorded_frame, open)| recorded_frame == frame_nr && open)
    })
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let palette = app.palette;
    // TIDAL desktop darkens the window to black 80 % (`.35s
    // cubic-bezier(.65, 0, .35, 1)`), in and out.
    let dim = crate::motion::progress(
        ctx,
        egui::Id::new("dialog-backdrop"),
        app.dialog.is_some(),
        crate::motion::tidal::BACKDROP,
    );
    let backdrop_id = egui::Id::new("dialog-backdrop");
    let backdrop_foreground_id = egui::Id::new("dialog-backdrop-foreground");
    let uses_foreground = if let Some(dialog) = &app.dialog {
        let fg = matches!(dialog, Dialog::Upload(_));
        ctx.data_mut(|d| d.insert_temp(backdrop_foreground_id, fg));
        fg
    } else {
        ctx.data(|d| d.get_temp::<bool>(backdrop_foreground_id))
            .unwrap_or(false)
    };
    let modal_order = if uses_foreground {
        egui::Order::Foreground
    } else {
        egui::Order::Tooltip
    };
    let backdrop_layer = egui::LayerId::new(modal_order, backdrop_id);
    if dim > 0.0 {
        let area = egui::Area::new(backdrop_id)
            .order(modal_order)
            .fixed_pos(ctx.content_rect().min)
            .fade_in(false)
            .interactable(false);
        area.show(ctx, |ui| {
            let alpha = if palette.dark { 204.0 } else { 80.0 };
            ui.painter().rect_filled(
                ctx.content_rect(),
                0.0,
                egui::Color32::from_black_alpha((alpha * dim).round() as u8),
            );
        });
    }
    let guard_id = egui::Id::new("dialog-open-guard");
    let Some(dialog) = app.dialog.clone() else {
        if dim > 0.0 && uses_foreground && !egui::Popup::is_any_open(ctx) {
            ctx.move_to_top(backdrop_layer);
        }
        ctx.data_mut(|d| {
            d.remove::<DialogOpenGuard>(guard_id);
            d.remove::<bool>(egui::Id::new(INITIAL_FOCUS_PENDING_KEY));
            d.remove::<egui::Id>(egui::Id::new(DIALOG_CLOSE_BUTTON_KEY));
        });
        return;
    };
    let popup_open = popup_open_before_ui(ctx) || egui::Popup::is_any_open(ctx);
    let frame_nr = ctx.cumulative_frame_nr();
    let (now, latest_pos) = ctx.input(|i| (i.time, i.pointer.latest_pos()));
    let tag = std::mem::discriminant(&dialog);
    let upload_tag = match &dialog {
        Dialog::Upload(upload) => Some(std::mem::discriminant(upload.as_ref())),
        _ => None,
    };
    let (guard, newly_opened) = ctx.data_mut(|d| {
        let (next, fresh) = match d.get_temp::<DialogOpenGuard>(guard_id) {
            Some(mut prev)
                if prev.tag == tag
                    && prev.upload_tag == upload_tag
                    && frame_nr <= prev.last_frame.saturating_add(1) =>
            {
                prev.last_frame = frame_nr;
                (prev, false)
            }
            _ => (
                DialogOpenGuard {
                    tag,
                    upload_tag,
                    opened_frame: frame_nr,
                    last_frame: frame_nr,
                    opened_at: now,
                    opened_pos: latest_pos,
                },
                true,
            ),
        };
        d.insert_temp(guard_id, next);
        if fresh {
            d.insert_temp(egui::Id::new(INITIAL_FOCUS_PENDING_KEY), true);
        }
        d.remove::<egui::Id>(egui::Id::new(DIALOG_CLOSE_BUTTON_KEY));
        (next, fresh)
    });
    let _ = newly_opened;
    // The dialog fades in and grows from .95 (`.2s cubic-bezier(.65, 0,
    // .35, 1)`).
    let shown = crate::motion::appear(
        ctx,
        egui::Id::new("dialog-open"),
        crate::motion::tidal::DIALOG,
    );
    let area = egui::Modal::default_area(egui::Id::new("dialog"))
        .order(modal_order)
        .fade_in(false);
    let scale = egui::lerp(crate::motion::tidal::DIALOG_SCALE..=1.0, shown);
    let centre = ctx.content_rect().center().to_vec2();
    ctx.set_transform_layer(
        area.layer(),
        egui::emath::TSTransform::new(centre * (1.0 - scale), scale),
    );
    let locale = app.locale;
    // TIDAL's playlist and folder dialogs: 620 wide, 25 inside, 12 round,
    // no outline.
    let tidal_card = is_tidal_card(&dialog);
    // TIDAL desktop's keyboard shortcuts card: #18181b, 16 round, no outline.
    let shortcuts = matches!(dialog, Dialog::Shortcuts);
    let native = crate::native_theme::active();
    let own = super::on_region::palette(&palette, crate::native_theme::RegionKind::Dialog);
    let fill = if native.is_none() && shortcuts && palette.tidal_dark() {
        palette.surface
    } else {
        own.overlay
    };
    let modal_key = crate::luna::dom_anchors::keys::MODAL;
    let effective_fill = if native.is_some() {
        fill
    } else {
        super::plugin_dom::card_surface_fill(modal_key, fill, palette.window)
    };
    let dlg_palette = overlay_palette(&own, effective_fill);
    let native_stroke = if (tidal_card || shortcuts) && dlg_palette.tidal_dark() {
        Stroke::NONE
    } else {
        Stroke::new(1.0, dlg_palette.outline)
    };
    let native_corners = native.as_deref().map_or_else(
        || {
            CornerRadius::same(if shortcuts {
                16
            } else if tidal_card {
                12
            } else {
                theme::RADIUS + 4
            })
        },
        |nt| CornerRadius::same(nt.corners.panel.clamp(0.0, 255.0).round() as u8),
    );
    let native_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 40,
        spread: 0,
        color: dlg_palette.shadow,
    };
    let pad = if tidal_card { 25 } else { 24 };
    let saved_palette = app.palette;
    app.palette = dlg_palette;
    let palette = dlg_palette;
    let response = egui::Modal::new(egui::Id::new("dialog"))
        .area(area)
        .frame(Frame::NONE)
        .backdrop_color(egui::Color32::TRANSPARENT)
        .show(ctx, |ui| {
            if shown < 1.0 {
                ui.multiply_opacity(shown);
            }
            let bg_slot = ui.painter().add(egui::Shape::Noop);
            let card = Frame::new().inner_margin(Margin::same(pad)).show(ui, |ui| {
            theme::apply_colors(ui, &palette);
            super::cursor::keep_arrow_around(ui);
            // The Biography dialog is TIDAL's 620 wide card, 570 inside,
            // clamped so narrow viewports never clip any modal.
            ui.set_width(modal_width(&dialog, ctx.content_rect().width()));
            if tidal_card {
                // The cards place their parts by TIDAL's own gaps.
                ui.spacing_mut().item_spacing.y = 0.0;
            }
            match dialog {
                Dialog::ArtistBio { id } => super::artist::bio_dialog(app, ui, &id),
                Dialog::Blocked => super::blocked::dialog(app, ui),
                Dialog::Embed { .. } => embed_dialog(app, ui),
                Dialog::CreatePlaylist { .. } => create_playlist(app, ui),
                Dialog::EditPlaylist { .. } => edit_playlist(app, ui),
                Dialog::FolderName { .. } => folder_name(app, ui),
                Dialog::Collaborators { playlist_id } => collaborators(app, ui, &playlist_id),
                Dialog::Upload(_) => super::uploads::dialog(app, ui),
                Dialog::UploadArtistOnboarding { .. } => {
                    super::uploads::artist_onboarding_dialog(app, ui);
                }
                Dialog::EditProfile => super::profile_edit::dialog(app, ui),
                Dialog::ReportProfile => super::profile_edit::report_dialog(app, ui),
                Dialog::ConfirmDeletePlaylist { id, name, owned } => {
                    // TIDAL's confirmation: a 25-point title with its close
                    // button, the question, and Cancel beside a red Delete.
                    let title = if owned {
                        gettext(locale, "Delete playlist")
                    } else {
                        gettext(locale, "Remove from My Collection")
                    };
                    if card_header(ui, &palette, locale, &title, true, true) {
                        app.actions.push(Action::CloseDialog);
                    }
                    let body = if owned {
                        gettext(
                            locale,
                            "Are you sure you want to delete this playlist? This action can't be undone.",
                        )
                        .into_owned()
                    } else {
                        // Translators: {name} is a playlist name.
                        gettext(locale, "“{name}” will no longer appear in My Collection.")
                            .replace("{name}", &name)
                    };
                    let line = ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .font(theme::regular(14.0))
                                .color(palette.text.gamma_multiply(0.55)),
                        )
                        .wrap(),
                    );
                    // TIDAL's line is 22 high.
                    ui.add_space((22.0 - line.rect.height()).max(0.0) + 24.0);
                    buttons(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        let (label, danger) = if owned {
                            (gettext(locale, "Delete"), true)
                        } else {
                            (gettext(locale, "Remove"), true)
                        };
                        if confirm_pill(ui, &palette, &label, danger).clicked() {
                            app.actions.push(Action::DeletePlaylist(id.clone()));
                        }
                        let cancel =
                            confirm_pill(ui, &palette, &gettext(locale, "Cancel"), false);
                        if take_initial_focus(ui) || ui.ctx().memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            app.actions.push(Action::CloseDialog);
                        }
                    });
                }
                Dialog::ConfirmSignOut => {
                    if card_header(ui, &palette, locale, &gettext(locale, "Log out?"), true, true) {
                        app.actions.push(Action::CloseDialog);
                    }
                    let body = gettext(
                        locale,
                        "Are you sure you want to log out of your TIDAL account?",
                    );
                    let line = ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .font(theme::regular(14.0))
                                .color(palette.text.gamma_multiply(0.55)),
                        )
                        .wrap(),
                    );
                    ui.add_space((22.0 - line.rect.height()).max(0.0) + 24.0);
                    buttons(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        if confirm_pill(ui, &palette, &gettext(locale, "Log out"), true).clicked() {
                            app.actions.push(Action::SignOut);
                        }
                        let cancel =
                            confirm_pill(ui, &palette, &gettext(locale, "Cancel"), false);
                        if take_initial_focus(ui) || ui.ctx().memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            app.actions.push(Action::CloseDialog);
                        }
                    });
                }
                Dialog::ConfirmClearActivityStats => {
                    if card_header(
                        ui,
                        &palette,
                        locale,
                        &gettext(locale, "Clear listening history?"),
                        true,
                        true,
                    ) {
                        app.actions.push(Action::CloseDialog);
                    }
                    let body = gettext(
                        locale,
                        "This removes all locally tracked plays in Tidalfast on this device. Your TIDAL My Activity is not affected.",
                    );
                    let line = ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .font(theme::regular(14.0))
                                .color(palette.text.gamma_multiply(0.55)),
                        )
                        .wrap(),
                    );
                    ui.add_space((22.0 - line.rect.height()).max(0.0) + 24.0);
                    buttons(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        if confirm_pill(ui, &palette, &gettext(locale, "Clear"), true).clicked() {
                            app.actions.push(Action::ClearActivityStats);
                        }
                        let cancel =
                            confirm_pill(ui, &palette, &gettext(locale, "Cancel"), false);
                        if take_initial_focus(ui) || ui.ctx().memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            app.actions.push(Action::CloseDialog);
                        }
                    });
                }
                Dialog::ConfirmDeleteTheme { id, name, luna_url } => {
                    let title = if name.trim().is_empty() {
                        "Delete theme?".to_string()
                    } else {
                        format!("Delete \"{}\"?", name.trim())
                    };
                    if card_header(ui, &palette, locale, &title, true, true) {
                        app.actions.push(Action::CloseDialog);
                    }
                    let body = if luna_url.is_some() && id.as_deref().is_none_or(|s| s.starts_with("luna:")) {
                        "This removes the installed theme from this device. You can reinstall it anytime from Community."
                    } else {
                        "This permanently deletes your custom theme from this device."
                    };
                    let line = ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .font(theme::regular(14.0))
                                .color(palette.text.gamma_multiply(0.55)),
                        )
                        .wrap(),
                    );
                    ui.add_space((22.0 - line.rect.height()).max(0.0) + 24.0);
                    buttons(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        if confirm_pill(ui, &palette, &gettext(locale, "Delete"), true).clicked() {
                            app.actions.push(Action::ConfirmDeleteTheme { id, luna_url });
                        }
                        let cancel =
                            confirm_pill(ui, &palette, &gettext(locale, "Cancel"), false);
                        if take_initial_focus(ui) || ui.ctx().memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            app.actions.push(Action::CloseDialog);
                        }
                    });
                }
                Dialog::TrackCredits { track } => track_credits_dialog(app, ui, &track),
                Dialog::ConfirmPlaylistDuplicates {
                    playlist_id,
                    playlist_name,
                    items,
                    position,
                    duplicate_uris,
                } => {
                    let multiple = items.len() > 1;
                    theme::text(
                        ui,
                        if multiple {
                            gettext(locale, "Tracks already in this playlist")
                        } else {
                            gettext(locale, "Track already in this playlist")
                        },
                        theme::bold(20.0),
                        palette.text,
                    );
                    ui.add_space(8.0);
                    let body = duplicate_message(locale, &playlist_name, &items, &duplicate_uris);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(body.clone())
                                .font(theme::regular(14.0))
                                .color(palette.secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(20.0);
                    let mut button_rects = [egui::Rect::NOTHING; 2];
                    buttons(ui, |ui| {
                        // Luna: plugin buttons appended to the modal's row.
                        super::plugin_slots::inline(
                            ui,
                            crate::luna::dom_anchors::keys::MODAL_BUTTONS,
                            crate::luna::dom::Position::Append,
                        );
                        let add =
                            theme::pill_button(ui, &palette, &gettext(locale, "Add anyway"), true);
                        super::plugin_dom::host_clicks(
                            ui,
                            &crate::luna::dom_anchors::keys::modal_button(1),
                            &add,
                        );
                        button_rects[1] = add.rect;
                        if add.clicked() {
                            app.actions.push(Action::ConfirmAddToPlaylist {
                                playlist_id: playlist_id.clone(),
                                playlist_name: playlist_name.clone(),
                                items: items.clone(),
                                position,
                            });
                        }
                        let cancel =
                            theme::pill_button(ui, &palette, &gettext(locale, "Cancel"), false);
                        if take_initial_focus(ui) || ui.ctx().memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        super::plugin_dom::host_clicks(
                            ui,
                            &crate::luna::dom_anchors::keys::modal_button(0),
                            &cancel,
                        );
                        button_rects[0] = cancel.rect;
                        if cancel.clicked() {
                            app.actions.push(Action::CloseDialog);
                        }
                    });
                    if super::plugin_dom::on() {
                        let ids = modal_media_item_ids(&items);
                        super::plugin_dom::confirm_modal(
                            ui.min_rect().expand(24.0),
                            &gettext(locale, "Track already in this playlist"),
                            &body,
                            serde_json::json!({
                                "mode": "addMediaItemsToPlaylist",
                                "value": playlist_id,
                                "additionalValues": { "mediaItemIdsToAdd": ids },
                            }),
                            &[
                                (&gettext(locale, "Cancel"), button_rects[0]),
                                (&gettext(locale, "Add anyway"), button_rects[1]),
                            ],
                        );
                    }
                }
                Dialog::WhatsNew { since } => {
                    whats_new_dialog(app, ui, &palette, locale, since.as_deref());
                }
                Dialog::Shortcuts => shortcuts_card(app, ui),
            }
            if take_initial_focus(ui)
                && let Some(close_id) =
                    ui.ctx().data(|d| d.get_temp::<egui::Id>(egui::Id::new(DIALOG_CLOSE_BUTTON_KEY)))
            {
                ui.ctx().memory_mut(|m| m.request_focus(close_id));
            }
            });
            if let Some(nt) = native.as_deref() {
                super::widgets::paint_native_region_into(
                    ui,
                    bg_slot,
                    card.response.rect,
                    native_corners,
                    crate::native_theme::RegionKind::Dialog,
                    nt,
                    fill,
                    native_stroke,
                    native_shadow,
                );
            } else {
                super::plugin_dom::paint_card_into(
                    ui,
                    bg_slot,
                    modal_key,
                    card.response.rect,
                    native_corners,
                    fill,
                    native_stroke,
                    native_shadow,
                );
            }
        });
    app.palette = saved_palette;
    let dialog_layer = response.response.layer_id;
    if uses_foreground {
        let open_popups: Vec<egui::LayerId> = if egui::Popup::is_any_open(ctx) {
            ctx.memory(|mem| {
                mem.layer_ids()
                    .filter(|layer| {
                        layer.order == egui::Order::Foreground
                            && egui::Popup::is_id_open(ctx, layer.id)
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        let (top_new_foreign, backdrop_before_dialog) = ctx.memory(|mem| {
            let mut backdrop_pos = None;
            let mut dialog_pos = None;
            let mut top_new = None;
            for (idx, layer) in mem.layer_ids().enumerate() {
                if layer == backdrop_layer {
                    backdrop_pos = Some(idx);
                } else if layer == dialog_layer {
                    dialog_pos = Some(idx);
                } else if layer.order == egui::Order::Foreground
                    && !open_popups.contains(&layer)
                    && !mem.areas().visible_last_frame(&layer)
                {
                    top_new = Some(layer);
                }
            }
            let ordered = match (backdrop_pos, dialog_pos) {
                (Some(b), Some(d)) => b < d,
                _ => true,
            };
            (top_new, ordered)
        });
        if let Some(parent) = top_new_foreign {
            if dim > 0.0 {
                ctx.set_sublayer(parent, backdrop_layer);
                if !backdrop_before_dialog {
                    ctx.move_to_top(dialog_layer);
                }
            }
            ctx.set_sublayer(parent, dialog_layer);
            for popup_layer in open_popups {
                ctx.move_to_top(popup_layer);
                ctx.set_sublayer(parent, popup_layer);
            }
        } else if open_popups.is_empty() {
            if dim > 0.0 {
                ctx.move_to_top(backdrop_layer);
                ctx.set_sublayer(backdrop_layer, dialog_layer);
            } else {
                ctx.move_to_top(dialog_layer);
            }
        } else {
            if dim > 0.0 {
                ctx.move_to_top(backdrop_layer);
            }
            ctx.move_to_top(dialog_layer);
            for popup_layer in open_popups {
                ctx.move_to_top(popup_layer);
            }
        }
    } else if dim > 0.0 {
        ctx.set_sublayer(backdrop_layer, dialog_layer);
    }
    app.dialog_rect = Some(response.response.rect);
    super::plugin_dom::dialog_modal(response.response.rect);
    if response.should_close() && !popup_open {
        let escape_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let first_frame = frame_nr == guard.opened_frame;
        let rapid_reclick = !escape_pressed
            && (now - guard.opened_at) < 0.6
            && ctx.input(|i| {
                i.pointer
                    .button_double_clicked(egui::PointerButton::Primary)
                    || guard.opened_pos.is_some_and(|op| {
                        i.pointer
                            .latest_pos()
                            .is_some_and(|p| p.distance(op) <= 12.0)
                    })
            });
        if escape_pressed || (!first_frame && !rapid_reclick) {
            app.actions.push(Action::CloseDialog);
        }
    }
}

/// The modal for a question about a Luna plugin, on a layer above every
/// plugin element. Plugin boxes with a positive `z-index` are drawn in the
/// foreground, where egui puts the newest area on top: one shown after the
/// question would cover it (words of its own over the buttons, clicks
/// passing through to them).
fn above_plugins(id: egui::Id) -> egui::Modal {
    egui::Modal::new(id).area(egui::Modal::default_area(id).order(egui::Order::Tooltip))
}

#[derive(Clone, Copy)]
struct PromptOpenGuard {
    request_id: u64,
    opened_frame: u64,
    last_frame: u64,
}

fn prompt_open_guard(ctx: &egui::Context, key: &'static str, request_id: u64) -> PromptOpenGuard {
    let guard_id = egui::Id::new(key);
    let frame_nr = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let next = match d.get_temp::<PromptOpenGuard>(guard_id) {
            Some(mut prev)
                if prev.request_id == request_id
                    && frame_nr <= prev.last_frame.saturating_add(1) =>
            {
                prev.last_frame = frame_nr;
                prev
            }
            _ => PromptOpenGuard {
                request_id,
                opened_frame: frame_nr,
                last_frame: frame_nr,
            },
        };
        d.insert_temp(guard_id, next);
        next
    })
}

fn prompt_may_dismiss(ctx: &egui::Context, guard: PromptOpenGuard) -> bool {
    let escape_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let frame_nr = ctx.cumulative_frame_nr();
    escape_pressed && frame_nr != guard.opened_frame && !egui::Popup::is_any_open(ctx)
}

/// "<plugin> wants to run <program> on your computer": a Luna plugin asks to
/// start a program (`child_process`). Nothing runs until Allow once or Always
/// is clicked; Esc and Deny refuse. It is drawn over everything, whichever
/// page or dialog is open, because a plugin can ask at any moment.
pub fn program_prompt(app: &mut App, ctx: &egui::Context) {
    let Some(request) = app.plugins.pending_program() else {
        ctx.data_mut(|d| d.remove::<PromptOpenGuard>(egui::Id::new("luna-program-prompt-guard")));
        return;
    };
    let guard = prompt_open_guard(ctx, "luna-program-prompt-guard", request.id);
    let palette = dialog_palette(&app.palette);
    let locale = app.locale;
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(24))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: palette.shadow,
        });
    let alpha = if palette.dark { 102 } else { 80 };
    let mut choice = None;
    let response = above_plugins(egui::Id::new(("luna-program-prompt", request.id)))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(alpha))
        .show(ctx, |ui| {
            theme::apply_colors(ui, &palette);
            super::cursor::keep_arrow_around(ui);
            ui.set_width(440.0_f32.min((ctx.content_rect().width() - 80.0).max(280.0)));
            let title = t("{plugin} wants to run {program} on your computer")
                .replace("{plugin}", &request.plugin)
                .replace("{program}", &request.name);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(title)
                        .font(theme::bold(20.0))
                        .color(palette.text),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&request.program)
                        .font(egui::FontId::monospace(12.0))
                        .color(palette.dim),
                )
                .wrap(),
            );
            if request.command != request.name {
                ui.add_space(10.0);
                Frame::new()
                    .fill(palette.surface)
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&request.command)
                                    .font(egui::FontId::monospace(12.0))
                                    .color(palette.secondary),
                            )
                            .wrap(),
                        );
                    });
            }
            ui.add_space(12.0);
            let note = if request.shell {
                t("This command needs a shell, so you are asked every time.")
            } else if request.remember {
                t("Always allow can be taken back later in the plugin's Permissions.")
            } else {
                t("It is inside the plugin's own folder, so you are asked every time.")
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(note)
                        .font(theme::regular(13.0))
                        .color(palette.secondary),
                )
                .wrap(),
            );
            ui.add_space(20.0);
            buttons(ui, |ui| {
                let fresh_id = egui::Id::new("luna-program-prompt-focused");
                let needs_focus = ui
                    .ctx()
                    .data(|d| d.get_temp::<u64>(fresh_id) != Some(request.id));
                if theme::pill_button(ui, &palette, &t("Allow once"), true).clicked() {
                    choice = Some(crate::luna::ProgramChoice::Once);
                }
                if request.remember
                    && theme::pill_button(ui, &palette, &t("Always allow"), false).clicked()
                {
                    choice = Some(crate::luna::ProgramChoice::Always);
                }
                let deny = theme::pill_button(ui, &palette, &t("Deny"), false);
                if needs_focus {
                    deny.request_focus();
                    ui.ctx().data_mut(|d| d.insert_temp(fresh_id, request.id));
                }
                if deny.clicked() {
                    choice = Some(crate::luna::ProgramChoice::Deny);
                }
            });
        });
    let _ = response;
    if prompt_may_dismiss(ctx, guard) {
        choice = Some(crate::luna::ProgramChoice::Deny);
    }
    if let Some(choice) = choice {
        app.plugins.answer_program(request.id, choice);
    }
}

/// The title and explanation of a permission question, in the app's
/// language. Each says plainly what the plugin gets.
pub(crate) fn permission_text(
    locale: Locale,
    request: &crate::luna::PermissionRequest,
) -> (String, String) {
    use crate::luna::Access;
    let t = |s: &'static str| gettext(locale, s).replace("{plugin}", &request.plugin);
    match &request.access {
        Access::Credentials => (
            t("{plugin} wants your TIDAL sign-in"),
            t(
                "The plugin gets your TIDAL sign-in. It can then act as you on TIDAL and send your sign-in anywhere, including to its author's server. Allow it only if you trust this plugin.",
            ),
        ),
        Access::GlobalShortcuts => (
            t("{plugin} wants keyboard shortcuts across your whole computer"),
            t(
                "Its shortcuts would work while you use other apps, and those keys would no longer reach other apps. Media keys stay shared with Tidalfast's own media controls, and each press counts once.",
            ),
        ),
        Access::Pipe { .. } => (
            t("{plugin} wants to talk to another program on your computer"),
            t(
                "It can send that program commands and read its answers through the pipe or socket below, until the plugin stops.",
            ),
        ),
        Access::SaveAudio => (
            t("{plugin} wants to save TIDAL songs as files"),
            t(
                "The plugin will save TIDAL streams as audio files on your computer. This may break TIDAL's terms of use. Protected streams, such as Dolby Atmos, are never saved.",
            ),
        ),
        Access::ExclusiveOutput => (
            t("{plugin} wants to switch the output to exclusive mode"),
            t(
                "It turns on Bit-perfect output: Tidalfast takes the audio device for itself, so other apps go silent while it plays. You can turn it off again in Settings.",
            ),
        ),
        Access::OpenApi => (
            t("{plugin} wants to use TIDAL's official API as you"),
            t(
                "It can read your account, your email address included, and change your playlists, collection and profile. It never gets your sign-in, and this ends as soon as you take the permission back. Allow it only if you trust this plugin.",
            ),
        ),
        Access::LocalPlayback => (
            t("{plugin} wants to play local audio files through Tidalfast"),
            t(
                "The plugin can supply audio from its local loopback server to Tidalfast's player. Protected TIDAL streams are never accessed, and you can take this permission back at any time.",
            ),
        ),
    }
}

/// "<plugin> wants your TIDAL sign-in" and the other permissions a plugin
/// asks for at first use ([`crate::luna::PermissionRequest`]): it says what
/// the plugin gets, and Deny is the filled button with the keyboard focus.
/// Only explicit clicks or Esc (after the opening frame) answer; backdrop
/// clicks never auto-deny. Drawn over everything, like the program prompt
/// (which goes first when both are waiting).
pub fn permission_prompt(app: &mut App, ctx: &egui::Context) {
    if app.plugins.pending_program().is_some() {
        ctx.data_mut(|d| {
            d.remove::<PromptOpenGuard>(egui::Id::new("luna-permission-prompt-guard"));
        });
        return;
    }
    let Some(request) = app.plugins.pending_permission() else {
        ctx.data_mut(|d| {
            d.remove::<PromptOpenGuard>(egui::Id::new("luna-permission-prompt-guard"));
        });
        return;
    };
    let guard = prompt_open_guard(ctx, "luna-permission-prompt-guard", request.id);
    let palette = dialog_palette(&app.palette);
    let locale = app.locale;
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(24))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: palette.shadow,
        });
    let alpha = if palette.dark { 102 } else { 80 };
    let (title, body) = permission_text(locale, &request);
    let mut choice = None;
    let response = above_plugins(egui::Id::new(("luna-permission-prompt", request.id)))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(alpha))
        .show(ctx, |ui| {
            theme::apply_colors(ui, &palette);
            super::cursor::keep_arrow_around(ui);
            ui.set_width(440.0_f32.min((ctx.content_rect().width() - 80.0).max(280.0)));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&title)
                        .font(theme::bold(20.0))
                        .color(palette.text),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&body)
                        .font(theme::regular(14.0))
                        .color(palette.text),
                )
                .wrap(),
            );
            // What exactly: the pipe's path, the shortcuts.
            let detail = match &request.access {
                crate::luna::Access::Pipe { path } => Some(path.clone()),
                _ if !request.detail.is_empty() => Some(request.detail.join(", ")),
                _ => None,
            };
            if let Some(detail) = detail {
                ui.add_space(10.0);
                Frame::new()
                    .fill(palette.surface)
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(detail)
                                    .font(egui::FontId::monospace(12.0))
                                    .color(palette.secondary),
                            )
                            .wrap(),
                        );
                    });
            }
            ui.add_space(12.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(t("Allow once lasts until the plugin stops. Always allow can be taken back later in the plugin's Permissions."))
                        .font(theme::regular(13.0))
                        .color(palette.secondary),
                )
                .wrap(),
            );
            ui.add_space(20.0);
            buttons(ui, |ui| {
                let fresh_id = egui::Id::new("luna-permission-prompt-focused");
                let needs_focus = ui
                    .ctx()
                    .data(|d| d.get_temp::<u64>(fresh_id) != Some(request.id));
                let deny = theme::pill_button(ui, &palette, &t("Deny"), true);
                // Deny has the focus: Enter or Space refuses.
                if needs_focus || ui.ctx().memory(|m| m.focused().is_none()) {
                    deny.request_focus();
                    ui.ctx().data_mut(|d| d.insert_temp(fresh_id, request.id));
                }
                if deny.clicked() {
                    choice = Some(crate::luna::ProgramChoice::Deny);
                }
                if theme::pill_button(ui, &palette, &t("Always allow"), false).clicked() {
                    choice = Some(crate::luna::ProgramChoice::Always);
                }
                if theme::pill_button(ui, &palette, &t("Allow once"), false).clicked() {
                    choice = Some(crate::luna::ProgramChoice::Once);
                }
            });
        });
    let _ = response;
    if prompt_may_dismiss(ctx, guard) {
        choice = Some(crate::luna::ProgramChoice::Deny);
    }
    if let Some(choice) = choice {
        app.plugins.answer_permission(request.id, choice);
    }
}

/// A plugin's question with buttons (`confirm`, `showMessageBox`): its title,
/// text, and one pill per button, the default one filled. Esc (after the
/// opening frame) answers "none", which the plugin reads as its cancel button;
/// backdrop clicks never auto-dismiss. Like the program prompt, it is drawn
/// over everything, and waits while a program or permission prompt is active.
pub fn plugin_message_box(app: &mut App, ctx: &egui::Context) {
    if app.plugins.pending_program().is_some() || app.plugins.pending_permission().is_some() {
        ctx.data_mut(|d| {
            d.remove::<PromptOpenGuard>(egui::Id::new("luna-message-box-guard"));
        });
        return;
    }
    let Some(request) = app.plugins.pending_message_box() else {
        ctx.data_mut(|d| {
            d.remove::<PromptOpenGuard>(egui::Id::new("luna-message-box-guard"));
        });
        return;
    };
    let guard = prompt_open_guard(ctx, "luna-message-box-guard", request.id);
    let palette = dialog_palette(&app.palette);
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(24))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: palette.shadow,
        });
    let alpha = if palette.dark { 102 } else { 80 };
    let mut answer: Option<Option<usize>> = None;
    let response = above_plugins(egui::Id::new(("luna-message-box", request.id)))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(alpha))
        .show(ctx, |ui| {
            theme::apply_colors(ui, &palette);
            super::cursor::keep_arrow_around(ui);
            ui.set_width(440.0_f32.min((ctx.content_rect().width() - 80.0).max(280.0)));
            let title = if request.title.is_empty() {
                &request.plugin
            } else {
                &request.title
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(title)
                        .font(theme::bold(20.0))
                        .color(palette.text),
                )
                .wrap(),
            );
            for (text, color) in [
                (&request.message, palette.text),
                (&request.detail, palette.secondary),
            ] {
                if !text.is_empty() {
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(theme::regular(14.0))
                                .color(color),
                        )
                        .wrap(),
                    );
                }
            }
            if !request.title.is_empty() {
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&request.plugin)
                            .font(theme::regular(12.0))
                            .color(palette.dim),
                    )
                    .wrap(),
                );
            }
            ui.add_space(20.0);
            buttons(ui, |ui| {
                // Right to left, so the first button ends up leftmost.
                for (index, label) in request.buttons.iter().enumerate().rev() {
                    if theme::pill_button(ui, &palette, label, index == request.default_id)
                        .clicked()
                    {
                        answer = Some(Some(index));
                    }
                }
            });
        });
    let _ = response;
    if prompt_may_dismiss(ctx, guard) {
        answer = Some(None);
    }
    if let Some(button) = answer {
        app.plugins.answer_message_box(request.id, button);
    }
}

// Keep button rows content-sized when the shared modal area last held a taller dialog.
pub(super) fn buttons(ui: &mut egui::Ui, add_buttons: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        Layout::right_to_left(Align::Center),
        add_buttons,
    );
}

fn duplicate_message(
    locale: Locale,
    playlist_name: &str,
    items: &[crate::api::models::PlayableItem],
    duplicate_uris: &[String],
) -> String {
    let mut seen = std::collections::HashSet::new();
    let names: Vec<&str> = items
        .iter()
        .filter(|item| duplicate_uris.iter().any(|uri| uri == item.uri()))
        .map(crate::api::models::PlayableItem::name)
        .filter(|name| seen.insert(*name))
        .collect();
    let one_item = items.len() == 1;
    let message = match names.as_slice() {
        [] if one_item => {
            // Translators: {playlist} is a playlist name.
            gettext(
                locale,
                "This track is already in “{playlist}”. Add it again?",
            )
        }
        [] => {
            // Translators: {playlist} is a playlist name.
            gettext(
                locale,
                "This track is already in “{playlist}”. Add them anyway?",
            )
        }
        [name] if one_item => {
            // Translators: {name} is a song name and {playlist} a playlist name.
            gettext(locale, "“{name}” is already in “{playlist}”. Add it again?")
                .replace("{name}", name)
                .into()
        }
        [name] => {
            // Translators: {name} is a song name and {playlist} a playlist name.
            gettext(
                locale,
                "“{name}” is already in “{playlist}”. Add them anyway?",
            )
            .replace("{name}", name)
            .into()
        }
        [first, second] => {
            // Translators: {first} and {second} are song names, {playlist} a playlist name.
            gettext(
                locale,
                "“{first}” and “{second}” are already in “{playlist}”. Add them anyway?",
            )
            .replace("{first}", first)
            .replace("{second}", second)
            .into()
        }
        [first, second, rest @ ..] => ngettext(
            locale,
            // Translators: {first} and {second} are song names, {count} is how many more songs are already in the playlist, and {playlist} is a playlist name.
            "“{first}”, “{second}”, and {count} more are already in “{playlist}”. Add them anyway?",
            "“{first}”, “{second}”, and {count} more are already in “{playlist}”. Add them anyway?",
            rest.len() as u32,
        )
        .replace("{first}", first)
        .replace("{second}", second)
        .replace("{count}", &rest.len().to_string())
        .into(),
    };
    message.replace("{playlist}", playlist_name)
}

/// `m:ss` for the embed card's clock.
fn embed_clock(ms: u32) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// TIDAL's "Copy embed code": a native picture of the embedded player, the
/// iframe snippet, a Copy button and the terms line.
fn embed_dialog(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(Dialog::Embed {
        uri,
        title,
        subtitle,
        duration_ms,
    }) = &app.dialog
    else {
        return;
    };
    let (uri, title, subtitle, duration_ms) =
        (uri.clone(), title.clone(), subtitle.clone(), *duration_ms);
    let Some(code) = crate::util::embed_code(&uri) else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    let width = ui.available_width();
    ui.horizontal(|ui| {
        theme::text(
            ui,
            gettext(locale, "Copy embed code"),
            theme::bold(20.0),
            palette.text,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                theme::Icon::X,
                16.0,
                palette.text,
                palette.text,
                &gettext(locale, "Close"),
            )
            .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
    ui.add_space(16.0);
    // The preview: the embed player's dark card.
    let card_height = 132.0;
    let (card, _) = ui.allocate_exact_size(egui::vec2(width, card_height), egui::Sense::hover());
    let ink = egui::Color32::WHITE;
    let quiet = egui::Color32::from_white_alpha(153);
    let painter = ui.painter();
    painter.rect_filled(
        card,
        egui::CornerRadius::same(12),
        egui::Color32::from_rgb(0x12, 0x12, 0x12),
    );
    let art = egui::Rect::from_min_size(card.min + egui::vec2(16.0, 16.0), egui::vec2(72.0, 72.0));
    painter.rect_filled(
        art,
        egui::CornerRadius::same(6),
        egui::Color32::from_white_alpha(24),
    );
    theme::paint_icon(ui, theme::Icon::Music, art, 28.0, quiet);
    let text_x = art.right() + 14.0;
    let text_width = (card.right() - 80.0 - text_x).max(0.0);
    let name = super::widgets::ellipsized(ui, &title, theme::bold(15.0), ink, text_width, 1);
    ui.painter()
        .galley(egui::pos2(text_x, card.top() + 28.0), name, ink);
    let by = super::widgets::ellipsized(ui, &subtitle, theme::regular(13.0), quiet, text_width, 1);
    ui.painter()
        .galley(egui::pos2(text_x, card.top() + 52.0), by, quiet);
    // The wordmark, top right.
    let mark = ui
        .painter()
        .layout_no_wrap("TIDAL".into(), theme::bold(13.0), ink);
    ui.painter().galley(
        egui::pos2(card.right() - 16.0 - mark.size().x, card.top() + 14.0),
        mark,
        ink,
    );
    // Progress bar with its clock, and the white play circle.
    let bar_y = card.bottom() - 22.0;
    let bar = egui::Rect::from_min_max(
        egui::pos2(card.left() + 16.0, bar_y - 2.0),
        egui::pos2(card.right() - 64.0, bar_y + 2.0),
    );
    ui.painter().rect_filled(
        bar,
        egui::CornerRadius::same(2),
        egui::Color32::from_white_alpha(51),
    );
    if duration_ms > 0 {
        let clock = format!("0:00 / {}", embed_clock(duration_ms));
        let galley = ui
            .painter()
            .layout_no_wrap(clock, theme::regular(11.0), quiet);
        ui.painter()
            .galley(egui::pos2(bar.left(), bar.top() - 18.0), galley, quiet);
    }
    let play = egui::pos2(card.right() - 32.0, card.bottom() - 36.0);
    ui.painter().circle_filled(play, 18.0, ink);
    theme::paint_icon(
        ui,
        theme::Icon::PlayFilled,
        egui::Rect::from_center_size(play, egui::vec2(20.0, 20.0)),
        14.0,
        egui::Color32::BLACK,
    );
    ui.add_space(12.0);
    // The snippet.
    let code_box = egui::Frame::new()
        .fill(egui::Color32::from_rgb(0x12, 0x12, 0x12))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&code)
                        .font(egui::FontId::monospace(11.0))
                        .color(quiet),
                )
                .wrap(),
            );
        });
    let _ = code_box;
    ui.add_space(16.0);
    ui.vertical_centered(|ui| {
        if theme::pill_button(ui, &palette, &gettext(locale, "Copy embed code"), true).clicked() {
            app.actions.push(Action::CopyEmbed(uri.clone()));
            app.actions.push(Action::CloseDialog);
        }
    });
    ui.add_space(12.0);
    ui.vertical_centered(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            theme::text(
                ui,
                gettext(locale, "By using TIDAL Embeds, you accept the"),
                theme::regular(12.0),
                palette.secondary,
            );
            if ui
                .link(
                    egui::RichText::new(gettext(locale, "TIDAL Developer Terms of Service."))
                        .font(theme::regular(12.0)),
                )
                .clicked()
            {
                app.actions.push(Action::OpenUrl(
                    "https://developer.tidal.com/documentation/guidelines/guidelines-developer-terms"
                        .to_string(),
                ));
            }
        });
    });
}

fn whats_new_dialog(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    since: Option<&str>,
) {
    let entries = crate::whats_new::entries_for_channel(since, app.settings.update_channel);
    let selected_id = egui::Id::new(("whats-new-selected", since, app.settings.update_channel));
    let mut selected_version = ui
        .ctx()
        .data(|d| d.get_temp::<String>(selected_id))
        .unwrap_or_else(|| {
            entries
                .first()
                .map(|e| e.version.clone())
                .unwrap_or_default()
        });
    if !entries.iter().any(|e| e.version == selected_version) {
        selected_version = entries
            .first()
            .map(|e| e.version.clone())
            .unwrap_or_default();
    }
    let active = entries
        .iter()
        .copied()
        .find(|e| e.version == selected_version)
        .or_else(|| entries.first().copied());

    // Header: 36x36 brand tile + title + version/channel/date metadata + close button
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(36.0), egui::Sense::hover());
        let tile_fill = if palette.tidal_dark() {
            egui::Color32::BLACK
        } else {
            super::release_notes::tonal_fill(palette, 0.06)
        };
        ui.painter()
            .rect_filled(tile, CornerRadius::same(10), tile_fill);
        theme::logo(ui, tile.center(), 20.0, palette.text);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            theme::text(
                ui,
                gettext(locale, "What's new"),
                theme::bold(19.0),
                palette.text,
            );
            if let Some(entry) = active {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    super::release_notes::version_pill(
                        ui,
                        palette,
                        &format!("v{}", entry.version),
                        true,
                    );
                    super::release_notes::channel_pill(
                        ui,
                        palette,
                        crate::whats_new::release_channel(&entry.version),
                    );
                    if let Some(date) = entry
                        .date
                        .as_deref()
                        .and_then(crate::whats_new::display_date_long)
                    {
                        theme::text(ui, date, theme::regular(12.0), palette.secondary);
                    }
                });
            }
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (close_rect, close_resp) =
                ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new(DIALOG_CLOSE_BUTTON_KEY), close_resp.id));
            let close_name = gettext(locale, "Close");
            close_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    close_name.as_ref(),
                )
            });
            theme::focus_ring(ui, &close_resp);
            if close_resp.hovered() {
                ui.painter()
                    .rect_filled(close_rect, CornerRadius::same(8), palette.surface);
            }
            theme::paint_icon(
                ui,
                theme::Icon::X,
                close_rect,
                15.0,
                if close_resp.hovered() {
                    palette.text
                } else {
                    palette.secondary
                },
            );
            if close_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });

    ui.add_space(12.0);
    let (sep, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(sep, 0.0, palette.outline.gamma_multiply(0.65));
    ui.add_space(12.0);

    let room = (ui.ctx().content_rect().height() - 180.0).clamp(260.0, 620.0);
    if entries.is_empty() {
        theme::text(
            ui,
            "No release notes available for this range.",
            theme::regular(13.5),
            palette.secondary,
        );
    } else if entries.len() == 1 {
        crate::autoscroll::show(
            ui,
            egui::ScrollArea::vertical()
                .id_salt(("whats-new-single", &entries[0].version))
                .max_height(room)
                .auto_shrink([false, true]),
            egui::Vec2b::new(false, true),
            |ui| {
                super::release_notes::show_blocks(ui, palette, &entries[0].blocks);
            },
        );
    } else {
        super::release_notes::show_version_browser(
            ui,
            palette,
            &entries,
            &mut selected_version,
            room,
        );
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(selected_id, selected_version));

    ui.add_space(12.0);
    let (sep, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(sep, 0.0, palette.outline.gamma_multiply(0.65));
    ui.add_space(14.0);

    // Footer: GitHub link on left, primary close button on right
    ui.horizontal(|ui| {
        if let Some(entry) = active {
            let url = crate::whats_new::github_release_url(&entry.version);
            let link_resp = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let resp = theme::link(
                        ui,
                        "View full release on GitHub",
                        theme::medium(13.0),
                        palette.secondary,
                    );
                    let (icon_rect, icon_resp) =
                        ui.allocate_exact_size(egui::Vec2::splat(13.0), egui::Sense::click());
                    theme::paint_icon(
                        ui,
                        theme::Icon::ExternalLink,
                        icon_rect,
                        12.0,
                        if resp.hovered() || icon_resp.hovered() {
                            palette.text
                        } else {
                            palette.secondary
                        },
                    );
                    resp.union(icon_resp)
                })
                .inner
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(&url);
            if link_resp.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let done = theme::pill_button(ui, palette, &gettext(locale, "Done"), true);
            if take_initial_focus(ui) {
                done.request_focus();
            }
            if done.clicked() {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
}

/// The header of TIDAL's dialog cards: the title at the left, a close button
/// at the right. `big` is the confirmation's 25-point title and 40-point
/// button; the others carry a 16-point title and a 24-point button (a folder's
/// has none). Returns whether Close was pressed.
pub(super) fn card_header(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    title: &str,
    big: bool,
    close: bool,
) -> bool {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::hover());
    let font = if big {
        theme::bold(25.0)
    } else {
        theme::semibold(16.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), font, palette.text);
    let y = if big {
        rect.top() + 4.0 + (32.0 - galley.size().y) / 2.0
    } else {
        rect.top() + (24.0 - galley.size().y) / 2.0
    };
    ui.painter()
        .galley(egui::pos2(rect.left(), y), galley, palette.text);
    if !close {
        return false;
    }
    let side = if big { 40.0 } else { 24.0 };
    let button = egui::Rect::from_min_size(
        egui::pos2(rect.right() - side, rect.top()),
        egui::vec2(side, side),
    );
    let response = ui.interact(button, ui.id().with("card-close"), egui::Sense::click());
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::new(DIALOG_CLOSE_BUTTON_KEY), response.id));
    let name = gettext(locale, "Close");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name.as_ref())
    });
    theme::focus_ring(ui, &response);
    let color = if response.hovered() {
        palette.text
    } else {
        palette.text.gamma_multiply(0.8)
    };
    theme::paint_icon(ui, theme::Icon::X, button, 16.0, color);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Cancel and Delete of TIDAL's confirmation: 40 high pills, 14-point
/// semibold, the red one filled.
pub(super) fn confirm_pill(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    label: &str,
    danger: bool,
) -> egui::Response {
    let ink = if danger {
        egui::Color32::WHITE
    } else {
        palette.text
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(14.0), ink);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 32.0, 40.0),
        egui::Sense::click(),
    );
    let fill = if danger {
        egui::Color32::from_rgb(0xcc, 0x00, 0x23)
    } else if palette.dark {
        egui::Color32::from_white_alpha(20)
    } else {
        palette.surface_active
    };
    let fill = if response.hovered() {
        fill.gamma_multiply(0.85)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, 20.0, fill);
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The Save button of TIDAL's forms: 34 high, radius 12, 12-point semibold,
/// white with black text, grey until the form can be saved.
pub(super) fn save_button(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    label: &str,
    enabled: bool,
) -> bool {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        theme::semibold(12.0),
        palette.on_primary(),
    );
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 32.0, 34.0),
        egui::Sense::click(),
    );
    let (fill, ink) = if enabled {
        let fill = if response.hovered() {
            palette.text.gamma_multiply(0.85)
        } else {
            palette.text
        };
        (fill, palette.on_primary())
    } else if palette.dark {
        (
            egui::Color32::from_rgb(0x78, 0x78, 0x87),
            egui::Color32::from_rgb(0x24, 0x24, 0x29),
        )
    } else {
        (palette.surface_active, palette.dim)
    };
    ui.painter().rect_filled(rect, 12.0, fill);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(12.0), ink);
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &response);
    enabled
        && response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
}

/// The outline of TIDAL's fields.
pub(super) fn field_outline(palette: &theme::Palette) -> Stroke {
    Stroke::new(
        1.0,
        if palette.dark {
            egui::Color32::from_white_alpha(26)
        } else {
            palette.outline
        },
    )
}

/// TIDAL's titled field: a box `width` by 72 with the label 17 in and 17
/// down, the single-line input 24 under it.
#[allow(clippy::too_many_arguments)]
pub(super) fn titled_field(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    width: f32,
    radius: u8,
    id: &str,
    label: &str,
    text: &mut String,
    hint: &str,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 72.0), egui::Sense::hover());
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(radius),
        field_outline(palette),
        egui::StrokeKind::Inside,
    );
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::semibold(14.0), palette.text);
    ui.painter().galley(
        egui::pos2(rect.left() + 17.0, rect.top() + 17.0),
        galley,
        palette.text,
    );
    let input = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 17.0, rect.top() + 39.0),
        egui::vec2(width - 34.0, 21.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(input)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let response = super::widgets::text_edit(
        &mut child,
        locale,
        egui::TextEdit::singleline(text)
            .id(egui::Id::new(id))
            .hint_text(egui::RichText::new(hint).color(palette.secondary))
            .font(theme::regular(12.0))
            .text_color(palette.text)
            .frame(egui::Frame::NONE)
            .desired_width(input.width()),
    );
    if take_initial_focus(ui) {
        response.request_focus();
    }
    response
}

/// TIDAL's "Make it public" box: 76 high, the title and its line, the
/// switch at the right.
fn public_box(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    on: &mut bool,
) -> egui::Response {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 76.0), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        12.0,
        if palette.dark {
            egui::Color32::from_rgba_unmultiplied(48, 48, 54, 51)
        } else {
            palette.surface
        },
    );
    let title = ui.painter().layout_no_wrap(
        gettext(locale, "Make it public").into_owned(),
        theme::semibold(14.0),
        palette.text,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + 17.0, rect.top() + 17.0),
        title,
        palette.text,
    );
    let line_width = rect.width() - 17.0 - 42.0 - 17.0 - 24.0;
    let line = super::widgets::ellipsized(
        ui,
        &gettext(
            locale,
            "Your playlist will be visible on your Profile and accessible by anyone.",
        ),
        theme::medium(12.0),
        palette.second_line(),
        line_width,
        2,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + 17.0, rect.top() + 41.0),
        line,
        palette.secondary,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(
                egui::pos2(rect.right() - 17.0 - 42.0, rect.top() + 25.0),
                egui::vec2(42.0, 26.0),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    super::widgets::switch(&mut child, palette, &gettext(locale, "Make it public"), on)
}

/// The cover of the playlist forms, 150 square. Returns a clickable response
/// when `editable` is true so clicking the cover itself opens the image picker.
fn form_cover(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    url: Option<&str>,
    alt: &str,
    editable: bool,
) -> egui::Response {
    let sense = if editable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(150.0, 150.0), sense);
    match url {
        Some(url) => {
            egui::Image::new(url.to_string())
                .texture_options(crate::images::COVER_UNSCALED)
                .corner_radius(2.0)
                .fit_to_exact_size(rect.size())
                .alt_text(alt.to_string())
                .paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(
                rect,
                2.0,
                if palette.dark {
                    egui::Color32::from_rgb(0x24, 0x24, 0x29)
                } else {
                    palette.surface_active
                },
            );
        }
    }
    if editable {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, 2.0, egui::Color32::from_black_alpha(115));
            theme::paint_icon(ui, theme::Icon::Pencil, rect, 24.0, egui::Color32::WHITE);
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Change image")
        });
        theme::focus_ring(ui, &response);
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Secondary rounded action button under the playlist cover (`Change image`,
/// `Remove image`), matching TIDAL desktop's Edit playlist card.
fn cover_action_button(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    label: &str,
    height: f32,
    destructive: bool,
    busy: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(150.0, height),
        if busy {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled() && !busy, label)
    });
    if ui.is_rect_visible(rect) {
        let fill = if destructive {
            if response.hovered() && !busy {
                palette.danger.gamma_multiply(0.18)
            } else {
                palette.danger.gamma_multiply(0.10)
            }
        } else if palette.dark {
            egui::Color32::from_white_alpha(if response.hovered() && !busy { 34 } else { 22 })
        } else if response.hovered() && !busy {
            palette.surface_active.gamma_multiply(0.85)
        } else {
            palette.surface_active
        };
        ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
        if busy {
            let mut spin_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            theme::spinner(&mut spin_ui, 16.0, palette.text);
        } else {
            let ink = if destructive {
                palette.danger
            } else {
                palette.text
            };
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), theme::semibold(13.0), ink);
            ui.painter()
                .galley(rect.center() - galley.size() / 2.0, galley, ink);
        }
    }
    theme::focus_ring(ui, &response);
    if busy {
        response
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

/// The 400-wide column to the right of the cover: the title field, the
/// description (500 characters) with its counter.
fn details_column(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    name: &mut String,
    description: Option<&mut String>,
    title_id: &str,
) -> egui::Response {
    let width = ui.available_width();
    let title = titled_field(
        ui,
        palette,
        locale,
        width,
        8,
        title_id,
        &gettext(locale, "Title"),
        name,
        "",
    );
    ui.add_space(12.0);
    let Some(description) = description else {
        return title;
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 140.0), egui::Sense::hover());
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        field_outline(palette),
        egui::StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(12.0, 10.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    super::widgets::text_edit(
        &mut child,
        locale,
        egui::TextEdit::multiline(description)
            .id(egui::Id::new("playlist-description"))
            .hint_text(
                egui::RichText::new(gettext(locale, "Write a description"))
                    .font(theme::semibold(16.0))
                    .color(palette.secondary),
            )
            .font(theme::semibold(16.0))
            .text_color(palette.text)
            .char_limit(500)
            .frame(egui::Frame::NONE)
            .desired_rows(5)
            .desired_width(rect.width() - 24.0),
    );
    let count = description.chars().count();
    ui.add_space(4.0);
    let count_color = if palette.tidal_dark() {
        egui::Color32::from_rgb(0x78, 0x78, 0x87)
    } else {
        palette.secondary
    };
    let counter = ui.painter().layout_no_wrap(
        gettext(locale, "{count}/500 characters").replace("{count}", &count.to_string()),
        theme::medium(12.0),
        count_color,
    );
    let (line, _) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    ui.painter().galley(
        egui::pos2(line.left() + 12.0, line.top()),
        counter,
        count_color,
    );
    title
}

/// TIDAL's Collaborators card: "Copy invitation link" and the people the
/// playlist is shared with (its owner, as only they are known here).
fn collaborators(app: &mut App, ui: &mut egui::Ui, playlist_id: &str) {
    let palette = app.palette;
    let locale = app.locale;
    if card_header(
        ui,
        &palette,
        locale,
        &gettext(locale, "Collaborators"),
        true,
        true,
    ) {
        app.actions.push(Action::CloseDialog);
    }
    ui.add_space(16.0);
    // The invitation row: a round copy glyph, the title and its line. Its
    // pointer fill reaches 8 beyond the card's text on either side.
    let width = ui.available_width();
    let (row, response) = ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::click());
    if response.hovered() {
        let hover = if palette.tidal_dark() {
            egui::Color32::from_white_alpha(13)
        } else {
            palette.surface_hover
        };
        ui.painter()
            .rect_filled(row.expand2(egui::vec2(8.0, 0.0)), 12.0, hover);
    }
    let circle = egui::Rect::from_min_size(
        egui::pos2(row.left(), row.center().y - 24.0),
        egui::vec2(48.0, 48.0),
    );
    ui.painter().circle_filled(
        circle.center(),
        24.0,
        if palette.tidal_dark() {
            egui::Color32::from_white_alpha(13)
        } else {
            palette.surface_active
        },
    );
    theme::paint_icon(ui, theme::Icon::Copy, circle, 20.0, palette.text);
    let text_x = circle.right() + 16.0;
    let title = ui.painter().layout_no_wrap(
        gettext(locale, "Copy invitation link").into_owned(),
        theme::medium(16.0),
        palette.text,
    );
    ui.painter()
        .galley(egui::pos2(text_x, row.top() + 9.0), title, palette.text);
    let line = ui.painter().layout_no_wrap(
        gettext(locale, "Invite others by sharing the link").into_owned(),
        theme::regular(14.0),
        palette.text.gamma_multiply(0.55),
    );
    ui.painter()
        .galley(egui::pos2(text_x, row.top() + 33.0), line, palette.text);
    let name = gettext(locale, "Copy invitation link");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name.as_ref())
    });
    theme::focus_ring(ui, &response);
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions
            .push(Action::InviteCollaborator(playlist_id.to_string()));
    }
    // The owner.
    let (owner, _) = ui.allocate_exact_size(egui::vec2(width, 72.0), egui::Sense::hover());
    let avatar = egui::Rect::from_min_size(
        egui::pos2(owner.left(), owner.center().y - 24.0),
        egui::vec2(48.0, 48.0),
    );
    let picture = app
        .user
        .as_ref()
        .and_then(|user| crate::api::models::pick_image(&user.images, 48).map(str::to_string));
    super::widgets::paint_cover(
        ui,
        &palette,
        picture.as_deref(),
        avatar,
        24.0,
        theme::Icon::User,
        Some(app.backend.art()),
    );
    let who =
        ui.painter()
            .layout_no_wrap(app.user_display_name(), theme::medium(16.0), palette.text);
    ui.painter().galley(
        egui::pos2(avatar.right() + 16.0, owner.center().y - who.size().y / 2.0),
        who,
        palette.text,
    );
}

/// Actions triggered from the playlist cover column inside `form_body`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct CoverClicks {
    pick: bool,
    remove: bool,
}

/// The body of the playlist forms: the cover (and optional Change/Remove image
/// controls) at the left, the title and description at the right (570 across,
/// 20 between). Returns the title field's response and any cover action clicks.
#[allow(clippy::too_many_arguments)]
fn form_body(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: Locale,
    cover: Option<&str>,
    alt: &str,
    editable_cover: bool,
    cover_picking: bool,
    can_remove_cover: bool,
    cover_error: Option<&str>,
    name: &mut String,
    description: &mut String,
    title_id: &str,
) -> (egui::Response, CoverClicks) {
    let top = ui.cursor().top();
    let left = ui.cursor().left();
    let width = ui.available_width();
    let cover_col = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(150.0, 246.0));
    let mut cover_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cover_col)
            .layout(Layout::top_down(Align::Min)),
    );
    cover_ui.spacing_mut().item_spacing.y = 0.0;
    let mut clicks = CoverClicks::default();
    if form_cover(&mut cover_ui, palette, cover, alt, editable_cover).clicked() && !cover_picking {
        clicks.pick = true;
    }
    if editable_cover {
        cover_ui.add_space(12.0);
        if cover_action_button(
            &mut cover_ui,
            palette,
            "Change image",
            36.0,
            false,
            cover_picking,
        )
        .clicked()
        {
            clicks.pick = true;
        }
        if let Some(err) = cover_error {
            cover_ui.add_space(6.0);
            cover_ui.add(
                egui::Label::new(
                    egui::RichText::new(err)
                        .font(theme::regular(11.0))
                        .color(palette.danger),
                )
                .wrap()
                .selectable(false),
            );
        } else if can_remove_cover && !cover_picking {
            cover_ui.add_space(8.0);
            if cover_action_button(&mut cover_ui, palette, "Remove image", 30.0, true, false)
                .clicked()
            {
                clicks.remove = true;
            }
        }
    }
    let details = egui::Rect::from_min_max(
        egui::pos2(left + 170.0, top),
        egui::pos2(left + width, top + 246.0),
    );
    let mut details_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(details)
            .layout(Layout::top_down(Align::Min)),
    );
    details_ui.spacing_mut().item_spacing.y = 0.0;
    let response = details_column(
        &mut details_ui,
        palette,
        locale,
        name,
        Some(description),
        title_id,
    );
    ui.allocate_space(egui::vec2(width, 246.0));
    (response, clicks)
}

/// The row at the foot of a form: the Save button at the right, 34 high.
fn save_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 34.0),
        Layout::right_to_left(Align::Center),
        add,
    );
}

fn create_playlist(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let busy = app.playlist_busy;
    let Some(Dialog::CreatePlaylist {
        name,
        public,
        add_uris,
        description,
    }) = &mut app.dialog
    else {
        return;
    };
    let close = card_header(
        ui,
        &palette,
        locale,
        &gettext(locale, "Create playlist"),
        false,
        true,
    );
    let (title, _) = form_body(
        ui,
        &palette,
        locale,
        None,
        &gettext(locale, "Playlist cover"),
        false,
        false,
        false,
        None,
        name,
        description,
        "playlist-name",
    );
    ui.add_space(20.0);
    public_box(ui, &palette, locale, public);
    if !add_uris.is_empty() {
        ui.add_space(12.0);
        let count = add_uris.len();
        theme::text(
            ui,
            ngettext(
                locale,
                // Translators: {count} is the number of songs.
                "{count} track will be added.",
                "{count} tracks will be added.",
                count as u32,
            )
            .replace("{count}", &count.to_string()),
            theme::regular(13.0),
            palette.secondary,
        );
    }
    ui.add_space(20.0);
    let submit = title.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    let name_value = name.trim().to_string();
    let (public_value, uris, description_value) =
        (*public, add_uris.clone(), description.trim().to_string());
    let mut save = false;
    save_row(ui, |ui| {
        if busy {
            theme::spinner(ui, 18.0, palette.accent);
        } else {
            save = save_button(
                ui,
                &palette,
                &gettext(locale, "Save"),
                !name_value.is_empty(),
            );
        }
    });
    if close {
        app.actions.push(Action::CloseDialog);
    }
    if (save || submit) && !name_value.is_empty() && !busy {
        app.actions.push(Action::CreatePlaylist {
            name: name_value,
            public: public_value,
            add_uris: uris,
            description: description_value,
        });
    }
}

/// Names a new playlist folder, or renames one.
fn folder_name(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(Dialog::FolderName {
        id,
        name,
        move_playlist,
    }) = &mut app.dialog
    else {
        return;
    };
    let renaming = id.is_some();
    card_header(
        ui,
        &palette,
        locale,
        &if renaming {
            gettext(locale, "Rename folder")
        } else {
            gettext(locale, "New folder")
        },
        false,
        false,
    );
    ui.add_space(8.0);
    let width = ui.available_width();
    let field = titled_field(
        ui,
        &palette,
        locale,
        width,
        16,
        "folder-name",
        &gettext(locale, "Title"),
        name,
        &gettext(locale, "Give your new folder a name"),
    );
    ui.add_space(32.0);
    let submit = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    let (id, name_value, move_playlist) =
        (id.clone(), name.trim().to_string(), move_playlist.clone());
    let mut save = false;
    save_row(ui, |ui| {
        save = save_button(
            ui,
            &palette,
            &gettext(locale, "Save"),
            !name_value.is_empty(),
        );
    });
    if (save || submit) && !name_value.is_empty() {
        app.actions.push(match &id {
            Some(id) => Action::RenameFolder {
                id: id.clone(),
                name: name_value.clone(),
            },
            None => Action::CreateFolder(name_value.clone()),
        });
        // The folder is shown at once under the next pending id, and the
        // playlist goes into it.
        if id.is_none()
            && let Some(playlist_id) = move_playlist
        {
            app.actions.push(Action::MoveToFolder {
                playlist_id,
                folder_id: Some(format!("pending-{}", app.library.pending_folder_serial + 1)),
            });
        }
    }
}

fn edit_playlist(app: &mut App, ui: &mut egui::Ui) {
    let existing_image = if let Some(Dialog::EditPlaylist { id, .. }) = &app.dialog {
        app.library
            .playlists
            .get()
            .and_then(|playlists| playlists.iter().find(|playlist| &playlist.id == id))
            .and_then(|playlist| crate::api::models::pick_image(&playlist.images, 150))
            .map(str::to_owned)
    } else {
        None
    };
    let palette = app.palette;
    let locale = app.locale;
    let busy = app.playlist_busy;
    let Some(Dialog::EditPlaylist {
        cover,
        id,
        name,
        description,
        public,
    }) = &mut app.dialog
    else {
        return;
    };
    let close = card_header(
        ui,
        &palette,
        locale,
        &gettext(locale, "Edit playlist"),
        false,
        true,
    );
    let (cover_url, alt) = if let Some(selected) = &cover.selection {
        ui.ctx()
            .include_bytes(selected.uri.clone(), selected.jpeg.clone());
        (
            Some(selected.uri.to_string()),
            gettext(locale, "Selected playlist cover"),
        )
    } else if cover.remove {
        (None, gettext(locale, "Playlist cover"))
    } else {
        (
            existing_image.clone(),
            gettext(locale, "Current playlist cover"),
        )
    };
    let cover_picking = cover.request.is_some();
    let can_remove = cover.selection.is_some() || (existing_image.is_some() && !cover.remove);
    let cover_err = cover.error.clone();
    let (title, cover_clicks) = form_body(
        ui,
        &palette,
        locale,
        cover_url.as_deref(),
        &alt,
        true,
        cover_picking,
        can_remove,
        cover_err.as_deref(),
        name,
        description,
        "edit-name",
    );
    if cover_clicks.remove {
        cover.selection = None;
        cover.remove = existing_image.is_some();
        cover.error = None;
    }
    ui.add_space(20.0);
    // Unknown shows as off; only a change of the switch is sent, so a
    // playlist nothing has described keeps whatever it was.
    let mut shown = public.unwrap_or(false);
    if public_box(ui, &palette, locale, &mut shown).changed() {
        *public = Some(shown);
    }
    ui.add_space(20.0);
    let submit = title.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    let id = id.clone();
    let busy = busy || cover.uploading.is_some() || cover.request.is_some();
    let name_value = name.trim().to_string();
    let description_value = description.trim().to_string();
    let public_value = *public;
    let cover_change = if let Some(sel) = &cover.selection {
        Some(Some(sel.jpeg.clone()))
    } else if cover.remove {
        Some(None)
    } else {
        None
    };
    let mut save = false;
    save_row(ui, |ui| {
        if busy {
            theme::spinner(ui, 18.0, palette.accent);
        } else {
            save = save_button(
                ui,
                &palette,
                &gettext(locale, "Save"),
                !name_value.is_empty(),
            );
        }
    });
    if cover_clicks.pick && !busy {
        app.actions.push(Action::PickPlaylistCover);
    }
    if close {
        app.actions.push(Action::CloseDialog);
    }
    if (save || submit) && !name_value.is_empty() && !busy {
        if let Some(jpeg) = cover_change {
            app.actions.push(Action::UpdatePlaylistCover {
                id: id.clone(),
                jpeg,
            });
        }
        app.actions.push(Action::UpdatePlaylist {
            id,
            name: name_value,
            description: description_value,
            public: public_value,
        });
    }
}

/// One piece of a shortcut's keys as the shortcuts card draws it.
#[derive(Debug, PartialEq)]
enum KeyPart {
    /// A key, drawn as a keycap ("CTRL", "A", "←").
    Key(String),
    /// A word or mark between two ways of pressing it ("or", "/").
    Between(String),
}

/// `Ctrl+←  /  Ctrl+→` as keycaps: every key of every combination, with
/// the words and slashes that join the alternatives kept as text. A slash
/// is a key ("Ctrl+F or /") unless it stands between two combinations.
fn key_parts(keys: &str) -> Vec<KeyPart> {
    let tokens: Vec<&str> = keys.split_whitespace().collect();
    let word = |token: &str| {
        token.chars().count() > 1 && token.chars().all(|c| c.is_alphabetic() && c.is_lowercase())
    };
    let mut parts = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let between = word(token)
            || (*token == "/"
                && index > 0
                && !word(tokens[index - 1])
                && tokens.get(index + 1).is_some_and(|next| !word(next)));
        if between {
            parts.push(KeyPart::Between((*token).to_string()));
        } else if token.chars().count() > 1 && token.contains('+') {
            // "Ctrl++" would hold the plus key; no shortcut here does.
            for key in token.split('+').filter(|key| !key.is_empty()) {
                parts.push(KeyPart::Key(key.to_uppercase()));
            }
        } else {
            parts.push(KeyPart::Key(token.to_uppercase()));
        }
    }
    parts
}

/// One of TIDAL's keycaps: 26 high, at least 24 wide, #464648 with a
/// 10-point bold white label.
fn keycap(ui: &mut egui::Ui, palette: &theme::Palette, key: &str) {
    let galley = ui.painter().layout_no_wrap(
        key.to_string(),
        theme::bold(10.0),
        egui::Color32::PLACEHOLDER,
    );
    let width = (galley.size().x + 16.0).max(24.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
    let (fill, ink) = if palette.tidal_dark() {
        (egui::Color32::from_rgb(70, 70, 72), egui::Color32::WHITE)
    } else {
        (palette.surface_active, palette.text)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(2), fill);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, ink);
}

/// TIDAL desktop's keyboard shortcuts card: the title with a "?" keycap and
/// a close cross, then two columns of what a shortcut does (grey) with its
/// keycaps at the column's right, rows 55 apart.
fn shortcuts_card(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let description = if palette.tidal_dark() {
        egui::Color32::from_rgb(176, 176, 178)
    } else {
        palette.secondary
    };
    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        theme::text(
            ui,
            gettext(locale, "Keyboard shortcuts"),
            theme::bold(20.0),
            palette.text,
        );
        ui.add_space(14.0);
        keycap(ui, &palette, "?");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                theme::Icon::X,
                18.0,
                palette.text,
                palette.text,
                &gettext(locale, "Close"),
            )
            .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
    ui.add_space(24.0);
    let rows = super::keys::shortcuts(locale);
    let per_column = rows.len().div_ceil(2);
    let scroll_room = shortcuts_scroll_room(ui.ctx().content_rect().height(), per_column);
    let scrollbar_gutter = if scroll_room.is_some() {
        let scroll = &ui.spacing().scroll;
        (scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin).max(16.0)
    } else {
        0.0
    };
    let gap = 30.0;
    let column = ((ui.available_width() - scrollbar_gutter - gap) / 2.0).max(120.0);
    let body = |ui: &mut egui::Ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for half in rows.chunks(per_column) {
                ui.vertical(|ui| {
                    ui.set_width(column);
                    for (keys, what) in half {
                        ui.horizontal(|ui| {
                            ui.set_width(column);
                            ui.set_height(55.0);
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                // Right to left: the last key first.
                                for part in key_parts(keys).iter().rev() {
                                    match part {
                                        KeyPart::Key(key) => keycap(ui, &palette, key),
                                        KeyPart::Between(text) => {
                                            theme::text(
                                                ui,
                                                text.as_str(),
                                                theme::medium(12.0),
                                                description,
                                            );
                                        }
                                    }
                                }
                                // The words take what the keys leave, and
                                // wrap there instead of running under them.
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(what.as_ref())
                                                .font(theme::semibold(15.0))
                                                .color(description),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                });
                            });
                        });
                    }
                });
            }
        });
    };
    // Taller than a small window: snap the scroll height to whole 55-point
    // rows so keycaps are never sliced in half at the bottom edge.
    match scroll_room {
        None => body(ui),
        Some(room) => {
            crate::autoscroll::show(
                ui,
                egui::ScrollArea::vertical()
                    .max_height(room)
                    .min_scrolled_height(room)
                    .auto_shrink([false, true]),
                egui::Vec2b::new(false, true),
                body,
            );
        }
    }
}

/// Scroll viewport height for the Shortcuts modal when its `rows` per column
/// exceed the available room; `None` when all rows fit cleanly without scroll.
pub(crate) fn shortcuts_scroll_room(window_height: f32, rows: usize) -> Option<f32> {
    const ROW_H: f32 = 55.0;
    let room = (window_height - 156.0).max(ROW_H * 2.0);
    if rows as f32 * ROW_H <= room {
        None
    } else {
        Some((room / ROW_H).floor().max(2.0) * ROW_H)
    }
}

fn track_credits_dialog(app: &mut App, ui: &mut egui::Ui, track: &crate::api::models::Track) {
    let palette = app.palette;
    let locale = app.locale;
    if card_header(
        ui,
        &palette,
        locale,
        &gettext(locale, "Credits"),
        true,
        true,
    ) {
        app.actions.push(Action::CloseDialog);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let (cover_rect, _) = ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::hover());
        let cover_url = track.image(160);
        super::widgets::paint_cover(
            ui,
            &palette,
            cover_url,
            cover_rect,
            8.0,
            theme::Icon::Music,
            Some(app.backend.art()),
        );
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&track.name)
                        .font(theme::bold(16.0))
                        .color(palette.text),
                )
                .wrap(),
            );
            if !track.artists.is_empty() {
                ui.add_space(4.0);
                credit_contributors(app, ui, &palette, &track.artists, theme::medium(14.0));
            }
        });
    });
    ui.add_space(20.0);
    match app.track_credits.clone() {
        crate::model::Loadable::Loading | crate::model::Loadable::NotLoaded => {
            super::skeleton::lines(ui, &palette, 8, 28.0, 14.0, true);
        }
        crate::model::Loadable::Failed(error) => {
            let offline_err = error.contains(crate::http::OFFLINE_MODE_ERROR);
            let can_go_online = offline_err && app.settings.offline_mode;
            let message = if !offline_err && error.contains("404") {
                gettext(locale, "No credits for this track.")
            } else if offline_err && !app.settings.offline_mode {
                gettext(locale, "Network connection error. Check your connection.")
            } else {
                super::widgets::sanitize_error_message(&error, locale)
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(message.as_ref())
                        .font(theme::regular(14.0))
                        .color(palette.secondary),
                )
                .wrap(),
            );
            ui.add_space(16.0);
            buttons(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if can_go_online {
                    if theme::pill_button(ui, &palette, &gettext(locale, "Go online"), true)
                        .clicked()
                    {
                        app.actions.push(Action::SetOfflineMode(false));
                        app.actions.push(Action::RetryTrackCredits);
                    }
                } else if theme::pill_button(ui, &palette, &gettext(locale, "Try again"), false)
                    .clicked()
                {
                    app.actions.push(Action::RetryTrackCredits);
                }
            });
        }
        crate::model::Loadable::Loaded(credits) => {
            let mut groups: Vec<(String, Vec<crate::api::models::ArtistRef>)> = credits
                .roles
                .iter()
                .map(|credit| (credit.role.clone(), credit.contributors.clone()))
                .collect();
            let plain = |name: &str| {
                vec![crate::api::models::ArtistRef {
                    name: name.to_string(),
                    ..Default::default()
                }]
            };
            if let Some(year) = &credits.released {
                groups.push((gettext(locale, "Released").into_owned(), plain(year)));
            }
            if let Some(label) = &credits.label {
                groups.push((gettext(locale, "Label").into_owned(), plain(label)));
            }
            if groups.is_empty() {
                theme::text(
                    ui,
                    gettext(locale, "No credits for this track."),
                    theme::regular(14.0),
                    palette.secondary,
                );
                return;
            }
            let room = (ui.ctx().content_rect().height() - 280.0).max(160.0);
            crate::autoscroll::show(
                ui,
                egui::ScrollArea::vertical()
                    .id_salt(("track-credits-dialog", &track.uri))
                    .max_height(room)
                    .auto_shrink([false, true]),
                egui::Vec2b::new(false, true),
                |ui| {
                    for (index, (role, people)) in groups.iter().enumerate() {
                        if index > 0 {
                            ui.add_space(16.0);
                        }
                        theme::text(ui, role, theme::bold(14.0), palette.text);
                        ui.add_space(4.0);
                        credit_contributors(app, ui, &palette, people, theme::medium(14.0));
                    }
                },
            );
        }
    }
}

fn credit_contributors(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    people: &[crate::api::models::ArtistRef],
    font: egui::FontId,
) {
    ui.horizontal_wrapped(|ui| {
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
        for (index, person) in people.iter().enumerate() {
            if index > 0 {
                theme::text(ui, ", ", font.clone(), palette.secondary);
            }
            match &person.id {
                Some(id) => {
                    let followed = app.is_saved(&format!("tidal:artist:{id}")).unwrap_or(false);
                    let color = if followed {
                        palette.accent
                    } else {
                        palette.secondary
                    };
                    if theme::link(ui, &person.name, font.clone(), color).clicked() {
                        app.actions.push(Action::CloseDialog);
                        app.actions
                            .push(Action::Open(crate::model::Page::Artist(id.clone())));
                    }
                }
                None => {
                    theme::text(ui, &person.name, font.clone(), palette.secondary);
                }
            }
        }
        ui.spacing_mut().item_spacing = prev_spacing;
    });
}

#[cfg(test)]
mod tests {
    use super::duplicate_message;

    #[test]
    fn shortcut_keys_become_keycaps_joined_by_their_words() {
        use super::KeyPart::{Between, Key};
        use super::key_parts;
        let key = |text: &str| Key(text.to_string());
        let between = |text: &str| Between(text.to_string());
        assert_eq!(
            key_parts("Ctrl+←  /  Ctrl+→"),
            vec![key("CTRL"), key("←"), between("/"), key("CTRL"), key("→")]
        );
        assert_eq!(
            key_parts("Ctrl+F  or  /"),
            vec![key("CTRL"), key("F"), between("or"), key("/")]
        );
        assert_eq!(
            key_parts("Cmd+/ or ?"),
            vec![key("CMD"), key("/"), between("or"), key("?")]
        );
        assert_eq!(key_parts("Space"), vec![key("SPACE")]);
        assert_eq!(
            key_parts("Ctrl+Shift+A"),
            vec![key("CTRL"), key("SHIFT"), key("A")]
        );
    }
    use crate::api::models::{PlayableItem, Track};
    use crate::i18n::Locale;

    fn song(uri: &str, name: &str) -> PlayableItem {
        PlayableItem::Track(
            Track {
                uri: uri.into(),
                name: name.into(),
                ..Default::default()
            }
            .into(),
        )
    }

    #[test]
    fn duplicate_dialog_names_the_song() {
        let items = vec![song("tidal:track:honey", "Honey")];
        let message = duplicate_message(
            Locale::English,
            "The best music ever",
            &items,
            &["tidal:track:honey".into()],
        );

        assert_eq!(
            message,
            "“Honey” is already in “The best music ever”. Add it again?"
        );
    }

    #[test]
    fn duplicate_dialog_names_only_the_duplicates_in_a_selection() {
        let items = vec![
            song("tidal:track:honey", "Honey"),
            song("tidal:track:new", "New song"),
        ];
        let message = duplicate_message(
            Locale::English,
            "The best music ever",
            &items,
            &["tidal:track:honey".into()],
        );

        assert_eq!(
            message,
            "“Honey” is already in “The best music ever”. Add them anyway?"
        );
    }

    #[test]
    fn overlay_palette_keeps_light_text_when_dark_overlay_is_unstyled() {
        let mut palette = crate::theme::Palette::light();
        palette.themed = true;
        palette.overlay = crate::theme::Palette::TIDAL_MENU;
        palette.text = egui::Color32::BLACK;
        palette.secondary = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 180);

        let fixed = super::overlay_palette(&palette, palette.overlay);
        assert!(fixed.dark);
        assert!(
            crate::ui::plugin_dom::readable_text(
                fixed.text,
                egui::Color32::TRANSPARENT,
                fixed.overlay
            )
            .is_some(),
            "dialog text must be readable on dark overlay"
        );
        assert!(
            crate::ui::plugin_dom::readable_text(
                fixed.secondary,
                egui::Color32::TRANSPARENT,
                fixed.overlay
            )
            .is_some(),
            "dialog secondary text must be readable on dark overlay"
        );
    }

    #[test]
    fn shortcuts_scroll_room_fits_at_900_and_snaps_to_whole_rows() {
        // 13 rows per column (26 shortcuts) fit completely inside a 900px window.
        assert_eq!(super::shortcuts_scroll_room(900.0, 13), None);
        // On shorter windows where scrolling is required, the scrollport snaps
        // cleanly to an exact multiple of 55px so keycaps are never cut in half.
        let room = super::shortcuts_scroll_room(720.0, 13).expect("must scroll at 720px");
        assert_eq!(
            room % 55.0,
            0.0,
            "scroll room must be a whole row multiple: {room}"
        );
        assert_eq!(room, 550.0);
    }

    fn test_app(name: &str) -> crate::app::App {
        let root = crate::paths::unique_test_dir(&format!("dialogs-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = crate::app::App::new(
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

    /// The shortcuts' words ran under their keycaps in a small window
    /// ("Previous or next page" under Ctrl+[): they end before the keys now.
    #[test]
    fn a_shortcuts_words_end_before_its_keys() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut app = test_app("shortcut-words");
        app.locale = crate::i18n::Locale::from_language_tag("fr").expect("French");
        app.dialog = Some(crate::model::Dialog::Shortcuts);
        let mut texts = Vec::new();
        for frame in 0..6 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(760.0, 520.0),
                    )),
                    time: Some(f64::from(frame)),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    super::show(&mut app, &ctx);
                },
            );
            output.textures_delta.clear();
            texts = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_string(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
        app.backend.shutdown();
        let rows = crate::ui::keys::shortcuts(app.locale);
        let mut checked = 0;
        for (words, rect) in &texts {
            if !rows.iter().any(|(_, what)| what.as_ref() == words) {
                continue;
            }
            checked += 1;
            for (other, taken) in &texts {
                let both = rect.intersect(*taken);
                assert!(
                    other == words || both.width() <= 0.5 || both.height() <= 0.5,
                    "{words} runs under {other}: {rect:?} and {taken:?}"
                );
            }
        }
        assert!(checked >= 8, "{checked} rows drawn");
    }

    #[test]
    fn confirm_pill_danger_paints_white_text_in_light_mode() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let light = crate::theme::Palette::light();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = super::confirm_pill(ui, &light, "Delete", true);
        });
        out.textures_delta.clear();
        let ink = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Delete" => {
                    Some(t.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .expect("Delete button text");
        assert_eq!(
            ink,
            egui::Color32::WHITE,
            "danger confirm_pill in Light mode must lay out white ink on crimson"
        );
    }

    #[test]
    fn modal_width_clamps_every_dialog_on_narrow_viewport() {
        let narrow: f32 = 420.0;
        let cap = (narrow - 80.0).max(280.0);
        for dialog in [
            crate::model::Dialog::ConfirmSignOut,
            crate::model::Dialog::ArtistBio { id: "1".into() },
            crate::model::Dialog::Blocked,
            crate::model::Dialog::WhatsNew { since: None },
            crate::model::Dialog::Shortcuts,
            crate::model::Dialog::FolderName {
                id: None,
                name: String::new(),
                move_playlist: None,
            },
        ] {
            let w = super::modal_width(&dialog, narrow);
            assert!(
                w <= cap,
                "dialog {dialog:?} width {w} exceeded narrow viewport cap {cap}"
            );
        }
    }

    #[test]
    fn modal_media_item_ids_serializes_numeric_ids_as_json_numbers() {
        let items = vec![
            song("tidal:track:123456789", "Numeric"),
            song("tidal:video:987654", "Video"),
            song("tidal:track:abc-uuid", "Opaque"),
        ];
        let ids = super::modal_media_item_ids(&items);
        assert_eq!(
            ids,
            vec![
                serde_json::json!(123456789u64),
                serde_json::json!(987654u64),
                serde_json::json!("abc-uuid"),
            ]
        );
    }

    #[test]
    fn opening_dialog_claims_focus_and_edit_playlist_submits_on_enter() {
        let mut app = test_app("focus-enter");
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let bg_id = egui::Id::new("background-widget");
        ctx.memory_mut(|m| m.request_focus(bg_id));
        app.dialog = Some(crate::model::Dialog::EditPlaylist {
            cover: Default::default(),
            id: "pl-1".into(),
            name: "Renamed Mix".into(),
            description: "Notes".into(),
            public: Some(true),
        });
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 700.0));
        // Frame 1: dialog opens and steals focus from background widget onto edit-name.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                super::show(&mut app, ui.ctx());
            },
        );
        out.textures_delta.clear();
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new("edit-name"))),
            "newly opened EditPlaylist must unconditionally focus its title field"
        );

        // Frame 2: pressing Enter inside the title field submits UpdatePlaylist.
        app.actions.clear();
        let mut out2 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                super::show(&mut app, ui.ctx());
            },
        );
        out2.textures_delta.clear();
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                crate::model::Action::UpdatePlaylist { id, name, .. }
                    if id == "pl-1" && name == "Renamed Mix"
            )),
            "Enter in EditPlaylist title must submit UpdatePlaylist, got {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    #[test]
    fn edit_playlist_exposes_change_image_and_submits_cover_changes() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 700.0));
        let mut app = test_app("edit-playlist-cover");
        app.dialog = Some(crate::model::Dialog::EditPlaylist {
            cover: crate::playlist_cover::Draft {
                selection: Some(crate::playlist_cover::Cover {
                    jpeg: std::sync::Arc::from([0xFFu8, 0xD8, 0xFF, 0xD9]),
                    encoded: std::sync::Arc::from(""),
                    uri: "bytes://playlist-cover-test.jpg".into(),
                }),
                ..Default::default()
            },
            id: "pl-cover".into(),
            name: "My Mix".into(),
            description: String::new(),
            public: Some(false),
        });
        // Frame 1 sizes the centered modal area; Frame 2 lays out real bounds.
        let mut warmup = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| super::show(&mut app, ui.ctx()),
        );
        warmup.textures_delta.clear();

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| super::show(&mut app, ui.ctx()),
        );
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.expect("accesskit");
        let change_btn = tree
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button && n.label() == Some("Change image"))
                    .then(|| n.bounds())
                    .flatten()
                    .filter(|b| b.height() <= 44.0)
            })
            .expect("EditPlaylist must render a Change image pill button");
        assert!(change_btn.width() >= 140.0);
        let save_btn = tree
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::Button && n.label() == Some("Save"))
                    .then(|| n.bounds())
                    .flatten()
            })
            .expect("Save button");

        // Click Save with selected cover -> emits UpdatePlaylistCover(Some(..)).
        let click_at = |x: f64, y: f64| {
            vec![
                egui::Event::PointerMoved(egui::pos2(x as f32, y as f32)),
                egui::Event::PointerButton {
                    pos: egui::pos2(x as f32, y as f32),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: egui::pos2(x as f32, y as f32),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        app.actions.clear();
        let mut click_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: click_at(
                    (change_btn.x0 + change_btn.x1) * 0.5,
                    (change_btn.y0 + change_btn.y1) * 0.5,
                ),
                ..Default::default()
            },
            |ui| super::show(&mut app, ui.ctx()),
        );
        click_out.textures_delta.clear();
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, crate::model::Action::PickPlaylistCover)),
            "clicking Change image must emit PickPlaylistCover, got {:?}",
            app.actions
        );

        app.actions.clear();
        let mut save_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: click_at(
                    (save_btn.x0 + save_btn.x1) * 0.5,
                    (save_btn.y0 + save_btn.y1) * 0.5,
                ),
                ..Default::default()
            },
            |ui| super::show(&mut app, ui.ctx()),
        );
        save_out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                crate::model::Action::UpdatePlaylistCover { id, jpeg: Some(_) }
                    if id == "pl-cover"
            )),
            "Save with selected cover must emit UpdatePlaylistCover, got {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    #[test]
    fn local_playback_permission_text_explains_loopback_audio() {
        let req = crate::luna::PermissionRequest {
            id: 1,
            plugin: "LocalPlayer".into(),
            access: crate::luna::Access::LocalPlayback,
            detail: Vec::new(),
        };
        let (title, body) = super::permission_text(Locale::English, &req);
        assert!(title.contains("LocalPlayer"));
        assert!(body.contains("loopback"));
    }

    #[test]
    fn prompt_open_guard_blocks_backdrop_clicks_and_first_frame_escape_but_allows_later_escape() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 700.0));
        // Frame 1: prompt opens with a backdrop click and Escape -> must NOT dismiss.
        let mut out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(1.0),
                events: vec![
                    egui::Event::PointerMoved(egui::pos2(10.0, 10.0)),
                    egui::Event::PointerButton {
                        pos: egui::pos2(10.0, 10.0),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                let guard = super::prompt_open_guard(ui.ctx(), "test-prompt-guard", 7);
                assert!(
                    !super::prompt_may_dismiss(ui.ctx(), guard),
                    "first-frame click or Escape must not auto-deny prompt"
                );
            },
        );
        out1.textures_delta.clear();

        // Frame 2: later backdrop click without Escape -> still must NOT dismiss.
        let mut out2 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(2.0),
                events: vec![
                    egui::Event::PointerMoved(egui::pos2(700.0, 600.0)),
                    egui::Event::PointerButton {
                        pos: egui::pos2(700.0, 600.0),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                let guard = super::prompt_open_guard(ui.ctx(), "test-prompt-guard", 7);
                assert!(
                    !super::prompt_may_dismiss(ui.ctx(), guard),
                    "backdrop click must never auto-deny a security prompt"
                );
            },
        );
        out2.textures_delta.clear();

        // Frame 3: later Escape press -> allowed to dismiss.
        let mut out3 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(3.0),
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let guard = super::prompt_open_guard(ui.ctx(), "test-prompt-guard", 7);
                assert!(
                    super::prompt_may_dismiss(ui.ctx(), guard),
                    "deliberate Escape on a later frame should dismiss"
                );
            },
        );
        out3.textures_delta.clear();
    }

    #[test]
    fn dialog_open_fade_scales_native_card_background() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                crate::native_theme::clear();
            }
        }
        let _guard = ResetGuard;
        let root = crate::paths::unique_test_dir("dialog-open-fade");
        let _ = std::fs::remove_dir_all(&root);
        let mut app = crate::app::App::new(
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
        let card_fill = egui::Color32::from_rgb(36, 48, 86);
        let variant = crate::native_theme::ThemeVariant {
            regions: crate::native_theme::RegionsSpec {
                dialog: Some(crate::native_theme::RegionGlassSpec {
                    fill: Some(card_fill),
                    opacity: 1.0,
                    ..crate::native_theme::RegionGlassSpec::default()
                }),
                ..crate::native_theme::RegionsSpec::default()
            },
            ..crate::native_theme::ThemeVariant::default()
        };
        let resolved =
            crate::native_theme::resolve_variant("test:dialog-fade".into(), &variant, true, 1);
        let expected_rgb = resolved
            .region(crate::native_theme::RegionKind::Dialog)
            .fill
            .to_srgba_unmultiplied();
        app.palette = resolved.palette;
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        app.dialog = Some(crate::model::Dialog::ConfirmSignOut);

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        crate::motion::apply(&ctx, false);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut run = |time: f64| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| super::show(&mut app, ui.ctx()),
            );
            out.textures_delta.clear();
            let mut fills = Vec::new();
            fn walk(s: &egui::Shape, fills: &mut Vec<(egui::Rect, egui::Color32)>) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, fills)),
                    egui::Shape::Rect(r) if r.blur_width == 0.0 && r.rect.width() >= 250.0 => {
                        fills.push((r.rect, r.fill));
                    }
                    _ => {}
                }
            }
            out.shapes.iter().for_each(|c| walk(&c.shape, &mut fills));
            fills.into_iter().find_map(|(_, c)| {
                let [r, g, b, a] = c.to_srgba_unmultiplied();
                (a > 0
                    && r.abs_diff(expected_rgb[0]) <= 6
                    && g.abs_diff(expected_rgb[1]) <= 6
                    && b.abs_diff(expected_rgb[2]) <= 6)
                    .then_some(a)
            })
        };

        let mut mid_alpha = None;
        for step in 0..5 {
            mid_alpha = run(1.0 + step as f64 * 0.02);
        }
        let mid_alpha = mid_alpha.expect("mid-fade dialog card fill");
        assert!(
            mid_alpha < 220,
            "mid-fade dialog card background alpha must fade in with content, got {mid_alpha}"
        );
        let mut final_alpha = None;
        for step in 5..35 {
            final_alpha = run(1.0 + step as f64 * 0.02);
        }
        assert_eq!(final_alpha.expect("settled dialog card fill"), 255);

        crate::native_theme::clear();
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
