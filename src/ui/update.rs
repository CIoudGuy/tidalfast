use egui::{
    Align, Color32, CornerRadius, Frame, Id, Layout, Margin, RichText, Sense, Stroke, Vec2,
};

use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;
use crate::theme::{self, Icon, Palette};
use crate::updates::{DownloadStage, DownloadState};

/// Formats a byte count cleanly in megabytes (e.g. `17.3 MB`).
fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// Formats bytes/sec as `8.4 MB/s` or `420 KB/s`.
fn format_speed(bps: f64) -> Option<String> {
    if !bps.is_finite() || bps < 1024.0 {
        return None;
    }
    if bps >= 1_000_000.0 {
        Some(format!("{:.1} MB/s", bps / 1_000_000.0))
    } else {
        Some(format!("{:.0} KB/s", bps / 1_000.0))
    }
}

/// Formats remaining seconds as `1s left`, `42s left`, or `2m 10s left`.
fn format_eta(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s left")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("{mins}m left")
        } else {
            format!("{mins}m {rem}s left")
        }
    }
}

/// Secondary tonal button for footer actions (`Later`, `Cancel`).
fn secondary_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    widget_type: egui::WidgetType,
) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::semibold(13.5), palette.text);
    let pad = Vec2::new(16.0, 8.0);
    let size = Vec2::new(galley.size().x + pad.x * 2.0, 36.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(widget_type, ui.is_enabled(), label));
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            super::release_notes::tonal_fill(palette, if palette.dark { 0.12 } else { 0.10 })
        } else {
            super::release_notes::tonal_fill(palette, if palette.dark { 0.07 } else { 0.06 })
        };
        ui.painter().rect_filled(rect, CornerRadius::same(18), fill);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            palette.text,
        );
    }
    theme::focus_ring_radius(ui, &response, 20.0);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Muted verified-state green (never neon Tailwind green).
fn verified_ink(palette: &Palette) -> Color32 {
    if palette.dark {
        Color32::from_rgb(104, 185, 132)
    } else {
        Color32::from_rgb(35, 122, 75)
    }
}

/// Trust badge line with a verified checkmark icon.
fn trust_line(ui: &mut egui::Ui, palette: &Palette, label: &str, sha_short: Option<&str>) {
    let green = verified_ink(palette);
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            theme::paint_icon(ui, Icon::BadgeCheck, icon_rect, 14.0, green);
            theme::text(ui, label, theme::medium(12.0), palette.secondary);
        })
        .response;
    if let Some(sha) = sha_short {
        resp.on_hover_text(format!("SHA-256: {sha}..."));
    }
}

/// Custom sleek 6px rounded progress track with optional indeterminate pulse.
fn progress_bar(ui: &mut egui::Ui, palette: &Palette, fraction: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let radius = CornerRadius::same(3);
    let accent = super::release_notes::ui_accent(palette);
    ui.painter().rect_filled(rect, radius, palette.surface);
    match fraction {
        Some(f) => {
            let f = f.clamp(0.0, 1.0);
            let fill_w = (rect.width() * f).max(if f > 0.0 { 6.0 } else { 0.0 });
            if fill_w > 0.0 {
                let fill_rect =
                    egui::Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
                ui.painter().rect_filled(fill_rect, radius, accent);
            }
        }
        None => {
            let t = (ui.input(|i| i.time) as f32 * 0.9) % 1.0;
            let seg_w = (rect.width() * 0.28).max(36.0);
            let travel = rect.width() + seg_w;
            let left = (rect.left() - seg_w + travel * t).max(rect.left());
            let right = (rect.left() - seg_w + travel * t + seg_w).min(rect.right());
            if right > left {
                let fill_rect = egui::Rect::from_min_max(
                    egui::pos2(left, rect.top()),
                    egui::pos2(right, rect.bottom()),
                );
                ui.painter().rect_filled(fill_rect, radius, accent);
            }
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
fn entries_for(
    offered: &str,
    notes: &str,
    history: &[crate::updates::HistoryEntry],
    current: &str,
) -> Vec<crate::whats_new::Entry> {
    crate::updates::missed_notes(offered, notes, history, current)
        .into_iter()
        .map(|entry| crate::whats_new::Entry {
            blocks: crate::whats_new::parse(&entry.notes).blocks,
            date: Some(entry.date).filter(|date| !date.is_empty()),
            version: entry.version,
        })
        .filter(|entry| !entry.blocks.is_empty())
        .collect()
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let backdrop_id = Id::new("update-modal-backdrop");
    let open_guard_id = Id::new("update-modal-open-frame");
    let show_now = app.show_update && app.update.is_some();
    let dim = crate::motion::progress(ctx, backdrop_id, show_now, crate::motion::tidal::BACKDROP);
    let modal_order = egui::Order::Tooltip;

    if dim > 0.0 {
        egui::Area::new(backdrop_id)
            .order(modal_order)
            .fixed_pos(ctx.content_rect().min)
            .fade_in(false)
            .interactable(false)
            .show(ctx, |ui| {
                let alpha = if app.palette.dark { 204.0 } else { 80.0 };
                ui.painter().rect_filled(
                    ctx.content_rect(),
                    0.0,
                    Color32::from_black_alpha((alpha * dim).round() as u8),
                );
            });
    }

    if !app.show_update {
        ctx.data_mut(|d| {
            d.remove::<u64>(open_guard_id);
        });
        return;
    }
    let Some(release) = app.update.clone() else {
        app.show_update = false;
        return;
    };

    let frame_nr = ctx.cumulative_frame_nr();
    let newly_opened = ctx.data_mut(|d| match d.get_temp::<u64>(open_guard_id) {
        Some(prev) if frame_nr <= prev.saturating_add(1) => {
            d.insert_temp(open_guard_id, frame_nr);
            false
        }
        _ => {
            d.insert_temp(open_guard_id, frame_nr);
            true
        }
    });

    let shown = crate::motion::appear(
        ctx,
        Id::new("update-modal-open"),
        crate::motion::tidal::DIALOG,
    );
    let scale = egui::lerp(crate::motion::tidal::DIALOG_SCALE..=1.0, shown);
    let modal_id = Id::new("tidalfast-update");
    let area = egui::Modal::default_area(modal_id)
        .order(modal_order)
        .fade_in(false);
    let centre = ctx.content_rect().center().to_vec2();
    ctx.set_transform_layer(
        area.layer(),
        egui::emath::TSTransform::new(centre * (1.0 - scale), scale),
    );

    let native = crate::native_theme::active();
    let own = super::on_region::palette(&app.palette, crate::native_theme::RegionKind::Dialog);
    let fill = own.overlay;
    let modal_key = crate::luna::dom_anchors::keys::MODAL;
    let effective_fill = if native.is_some() {
        fill
    } else {
        super::plugin_dom::card_surface_fill(modal_key, fill, app.palette.window)
    };
    let palette = super::dialogs::overlay_palette(&own, effective_fill);
    let native_stroke = Stroke::new(1.0, palette.outline);
    let native_corners = native.as_deref().map_or_else(
        || CornerRadius::same(theme::RADIUS + 6),
        |nt| CornerRadius::same(nt.corners.panel.clamp(0.0, 255.0).round() as u8),
    );
    let native_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 40,
        spread: 0,
        color: palette.shadow,
    };

    let locale = app.locale;
    let title = gettext(locale, "Update Tidalfast");
    let installing = matches!(app.update_download, DownloadState::Installing);
    let mut close = !installing && ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let mut skip_requested = false;
    let mut cancel_requested = false;

    let offer = app
        .update_offer
        .as_ref()
        .filter(|o| o.release.version == release.version)
        .cloned();
    let offer_channel = offer
        .as_ref()
        .map(|o| o.channel)
        .unwrap_or_else(|| crate::whats_new::release_channel(&release.version));
    let offer_date = offer
        .as_ref()
        .and_then(|o| crate::whats_new::display_date_long(&o.published_at));
    let offer_size = offer.as_ref().and_then(|o| o.asset_size);
    let offer_sha = offer.as_ref().and_then(|o| o.sha256_short.clone());
    let has_part = app.has_resumable_update_part(&release.version);
    let cached_notes = app.cached_update_notes(&release.version).to_vec();
    let highlight_items = cached_notes
        .first()
        .map(|entry| crate::whats_new::highlights(&entry.blocks, 3))
        .unwrap_or_default();

    let card_width = 560.0_f32.min((ctx.content_rect().width() - 64.0).max(280.0));
    let expand_id = Id::new(("update-changelog-open", &release.version));
    let mut expanded = ctx.data(|d| d.get_temp::<bool>(expand_id)).unwrap_or(false);

    let response = egui::Modal::new(modal_id)
        .area(area)
        .frame(Frame::NONE)
        .backdrop_color(Color32::TRANSPARENT)
        .show(ctx, |ui| {
            if shown < 1.0 {
                ui.multiply_opacity(shown);
            }
            let bg_slot = ui.painter().add(egui::Shape::Noop);
            let card = Frame::new().inner_margin(Margin::same(22)).show(ui, |ui| {
                theme::apply_colors(ui, &palette);
                super::cursor::keep_arrow_around(ui);
                ui.set_width(card_width);

                // Header: Title + X close button
                ui.horizontal(|ui| {
                    theme::text(ui, title.as_ref(), theme::bold(20.0), palette.text);
                    if !installing {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                            if resp.hovered() {
                                ui.painter()
                                    .rect_filled(rect, CornerRadius::same(8), palette.surface);
                            }
                            theme::paint_icon(
                                ui,
                                Icon::X,
                                rect,
                                15.0,
                                if resp.hovered() {
                                    palette.text
                                } else {
                                    palette.secondary
                                },
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    }
                });

                ui.add_space(6.0);
                // Version transition pill + Channel pill + Date + Size
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    super::release_notes::version_pill(
                        ui,
                        &palette,
                        &format!(
                            "{} -> {}",
                            crate::updates::running_version(),
                            release.version
                        ),
                        true,
                    );
                    super::release_notes::channel_pill(ui, &palette, offer_channel);
                    let mut meta_parts = Vec::new();
                    if let Some(date) = &offer_date {
                        meta_parts.push(date.clone());
                    }
                    if let Some(size) = offer_size {
                        meta_parts.push(format_mb(size));
                    }
                    if !meta_parts.is_empty() {
                        theme::text(
                            ui,
                            meta_parts.join(" · "),
                            theme::regular(12.0),
                            palette.secondary,
                        );
                    }
                });

                // Inset WHAT'S NEW highlights card + collapsible full changelog
                if !cached_notes.is_empty() {
                    ui.add_space(14.0);
                    Frame::new()
                        .fill(super::release_notes::tonal_fill(
                            &palette,
                            if palette.dark { 0.045 } else { 0.04 },
                        ))
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.set_width((card_width - 28.0).max(200.0));
                            theme::text(
                                ui,
                                "WHAT'S NEW",
                                theme::semibold(10.5),
                                palette.secondary,
                            );
                            ui.add_space(6.0);
                            if !expanded {
                                for item in &highlight_items {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        let (dot, _) = ui.allocate_exact_size(
                                            Vec2::new(14.0, 19.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            dot.left_center() + Vec2::new(4.0, 0.0),
                                            2.4,
                                            palette.secondary,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(item)
                                                    .font(theme::regular(13.0))
                                                    .color(palette.text)
                                                    .line_height(Some(19.0)),
                                            )
                                            .wrap()
                                            .selectable(false),
                                        );
                                    });
                                    ui.add_space(4.0);
                                }
                            } else {
                                let max_h = (ctx.content_rect().height() * 0.45).clamp(180.0, 360.0);
                                egui::ScrollArea::vertical()
                                    .id_salt(("update-notes-scroll", &release.version))
                                    .max_height(max_h)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        if cached_notes.len() == 1 {
                                            super::release_notes::show_blocks_compact(
                                                ui,
                                                &palette,
                                                &cached_notes[0].blocks,
                                            );
                                        } else {
                                            super::release_notes::show_entries(
                                                ui,
                                                &palette,
                                                &cached_notes,
                                                true,
                                            );
                                        }
                                    });
                                ui.add_space(4.0);
                            }

                            ui.add_space(4.0);
                            let (div, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 1.0),
                                Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(div, 0.0, palette.outline.gamma_multiply(0.55));
                            ui.add_space(6.0);

                            let toggle_label = if expanded {
                                "Hide full changelog"
                            } else {
                                "Show full changelog"
                            };
                            let toggle = ui
                                .horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (icon_rect, icon_resp) =
                                        ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
                                    let accent = super::release_notes::link_accent(&palette);
                                    theme::paint_icon(
                                        ui,
                                        if expanded {
                                            Icon::ChevronUp
                                        } else {
                                            Icon::ChevronDown
                                        },
                                        icon_rect,
                                        13.0,
                                        accent,
                                    );
                                    let label_resp = theme::link(
                                        ui,
                                        toggle_label,
                                        theme::medium(12.5),
                                        accent,
                                    );
                                    icon_resp.union(label_resp)
                                })
                                .inner
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if toggle.clicked() {
                                expanded = !expanded;
                                ctx.data_mut(|d| d.insert_temp(expand_id, expanded));
                            }
                        });
                }

                ui.add_space(16.0);
                let mut primary_action: Option<(String, Action)> = None;
                let mut fallback_github = false;

                match &app.update_download {
                    DownloadState::Downloading { received, total } => {
                        let live = app.update_progress.as_ref();
                        let stage = live.map_or(DownloadStage::Downloading, |p| p.stage);
                        let stage_label = match stage {
                            DownloadStage::Downloading => {
                                if *total > 0 && received == total {
                                    gettext(locale, "Checking download…").into_owned()
                                } else {
                                    gettext(locale, "Downloading update…").into_owned()
                                }
                            }
                            DownloadStage::Verifying => "Verifying update…".to_owned(),
                            DownloadStage::Extracting => "Preparing installer…".to_owned(),
                        };
                        let pct = (*total > 0)
                            .then(|| ((*received as f64 / *total as f64) * 100.0).clamp(0.0, 100.0));

                        ui.horizontal(|ui| {
                            theme::text(ui, &stage_label, theme::medium(13.5), palette.text);
                            if let Some(pct) = pct {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    theme::text(
                                        ui,
                                        format!("{pct:.0}%"),
                                        theme::semibold(13.0),
                                        super::release_notes::ui_accent(&palette),
                                    );
                                });
                            }
                        });
                        ui.add_space(8.0);
                        progress_bar(
                            ui,
                            &palette,
                            (*total > 0).then(|| (*received as f32 / *total as f32).clamp(0.0, 1.0)),
                        );
                        ui.add_space(8.0);
                        let mut stats = Vec::new();
                        if *total > 0 {
                            stats.push(format!(
                                "{:.1} / {:.1} MB",
                                *received as f64 / 1_000_000.0,
                                *total as f64 / 1_000_000.0
                            ));
                        }
                        if let Some(speed) = live.and_then(|p| format_speed(p.speed_bps)) {
                            stats.push(speed);
                        }
                        if let Some(eta) = live.and_then(|p| p.eta_secs)
                            && stage == DownloadStage::Downloading
                            && eta > 0
                        {
                            stats.push(format_eta(eta));
                        }
                        if !stats.is_empty() {
                            theme::text(
                                ui,
                                stats.join(" · "),
                                theme::regular(12.0),
                                palette.secondary,
                            );
                            ui.add_space(6.0);
                        }
                        trust_line(ui, &palette, "Verified update", offer_sha.as_deref());
                    }
                    DownloadState::Ready(_) => {
                        let green = verified_ink(&palette);
                        Frame::new()
                            .fill(super::release_notes::tonal_fill(
                                &palette,
                                if palette.dark { 0.055 } else { 0.045 },
                            ))
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let (rect, _) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                    theme::paint_icon(ui, Icon::CircleCheck, rect, 16.0, green);
                                    theme::text(
                                        ui,
                                        gettext(locale, "Ready to install"),
                                        theme::semibold(13.5),
                                        palette.text,
                                    );
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(gettext(
                                            locale,
                                            "Music playing on this computer will stop when Tidalfast restarts.",
                                        ))
                                        .font(theme::regular(12.5))
                                        .color(palette.secondary),
                                    )
                                    .wrap()
                                    .selectable(false),
                                );
                            });
                        ui.add_space(8.0);
                        trust_line(ui, &palette, "Verified update", offer_sha.as_deref());
                        primary_action = Some((
                            gettext(locale, "Restart to update").into_owned(),
                            Action::InstallUpdate,
                        ));
                    }
                    DownloadState::Installing => {
                        ui.horizontal(|ui| {
                            theme::spinner(ui, 16.0, super::release_notes::ui_accent(&palette));
                            theme::text(
                                ui,
                                gettext(locale, "Preparing to restart…"),
                                theme::medium(13.5),
                                palette.text,
                            );
                        });
                    }
                    DownloadState::Idle | DownloadState::Failed(_) => {
                        if let DownloadState::Failed(error) = &app.update_download {
                            Frame::new()
                                .fill(palette.overlay.lerp_to_gamma(palette.danger, 0.10))
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::splat(16.0),
                                            Sense::hover(),
                                        );
                                        theme::paint_icon(
                                            ui,
                                            Icon::CircleAlert,
                                            rect,
                                            16.0,
                                            palette.danger,
                                        );
                                        ui.vertical(|ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(error)
                                                        .font(theme::regular(13.0))
                                                        .color(palette.danger),
                                                )
                                                .wrap()
                                                .selectable(false),
                                            );
                                            if has_part {
                                                ui.add_space(4.0);
                                                theme::text(
                                                    ui,
                                                    "Partial download saved. Retrying will resume where it left off.",
                                                    theme::regular(12.0),
                                                    palette.secondary,
                                                );
                                            }
                                        });
                                    });
                                });
                            ui.add_space(10.0);
                        }

                        match &app.update_support {
                            None => {
                                ui.horizontal(|ui| {
                                    theme::spinner(
                                        ui,
                                        14.0,
                                        super::release_notes::ui_accent(&palette),
                                    );
                                    theme::text(
                                        ui,
                                        "Checking installation support...",
                                        theme::regular(12.5),
                                        palette.secondary,
                                    );
                                });
                            }
                            Some(Err(reason)) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(reason)
                                            .font(theme::regular(13.0))
                                            .color(palette.secondary),
                                    )
                                    .wrap()
                                    .selectable(false),
                                );
                                fallback_github = true;
                            }
                            Some(Ok(_)) => {
                                trust_line(ui, &palette, "Verified update", offer_sha.as_deref());
                                if has_part && matches!(app.update_download, DownloadState::Idle) {
                                    ui.add_space(4.0);
                                    theme::text(
                                        ui,
                                        "Saved partial download will resume automatically.",
                                        theme::regular(12.0),
                                        palette.secondary,
                                    );
                                }
                                primary_action = Some((
                                    if matches!(app.update_download, DownloadState::Failed(_)) {
                                        gettext(locale, "Retry download").into_owned()
                                    } else {
                                        gettext(locale, "Update now").into_owned()
                                    },
                                    Action::DownloadUpdate,
                                ));
                            }
                        }
                    }
                }

                ui.add_space(16.0);
                // Footer controls
                ui.horizontal(|ui| {
                    match &app.update_download {
                        DownloadState::Idle | DownloadState::Failed(_) => {
                            if theme::link(
                                ui,
                                "Skip version",
                                theme::medium(12.5),
                                palette.secondary,
                            )
                            .clicked()
                            {
                                skip_requested = true;
                            }
                        }
                        DownloadState::Downloading { .. } => {
                            if secondary_button(
                                ui,
                                &palette,
                                &gettext(locale, "Cancel"),
                                egui::WidgetType::Button,
                            )
                            .clicked()
                            {
                                cancel_requested = true;
                            }
                        }
                        DownloadState::Ready(_) | DownloadState::Installing => {}
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if let Some((label, action)) = primary_action {
                            if theme::pill_button(ui, &palette, &label, true).clicked() {
                                app.actions.push(action);
                            }
                        } else if fallback_github
                            && theme::pill_button(
                                ui,
                                &palette,
                                &gettext(locale, "Download from GitHub"),
                                true,
                            )
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&release.url));
                        }
                        if !installing
                            && secondary_button(
                                ui,
                                &palette,
                                &gettext(locale, "Later"),
                                egui::WidgetType::Link,
                            )
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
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

    if !newly_opened && !installing && response.should_close() {
        close = true;
    }
    if cancel_requested {
        app.cancel_update_download();
    }
    if skip_requested {
        app.skip_update_version(release.version);
    } else if close {
        app.show_update = false;
    }
}

#[cfg(test)]
mod tests {
    use super::entries_for;
    use crate::updates::HistoryEntry;

    fn entry(version: &str, notes: &str) -> HistoryEntry {
        HistoryEntry {
            version: version.into(),
            date: "2026-10-01".into(),
            notes: notes.into(),
        }
    }

    #[test]
    fn the_dialog_lists_every_missed_release_newest_first() {
        let history = [
            entry("7.13.0", "- Thirteen"),
            entry("7.12.0", "- Twelve"),
            entry("7.11.0", "- Eleven"),
            entry("7.10.5", "- Installed"),
            entry("7.10.0", "- Older"),
        ];
        let shown = entries_for("7.13.0", "- Thirteen", &history, "7.10.5");
        let versions: Vec<_> = shown.iter().map(|e| e.version.as_str()).collect();
        assert_eq!(versions, ["7.13.0", "7.12.0", "7.11.0"]);
        assert_eq!(shown[1].date.as_deref(), Some("2026-10-01"));
    }

    #[test]
    fn a_feed_without_history_shows_the_offered_notes_alone() {
        let shown = entries_for("7.13.0", "- Thirteen", &[], "7.10.5");
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].version, "7.13.0");
        assert_eq!(shown[0].date, None);
        assert!(entries_for("7.13.0", "", &[], "7.10.5").is_empty());
    }

    #[test]
    fn update_dialog_recomputes_ink_on_mismatched_overlay() {
        let root = crate::paths::unique_test_dir("update-overlay-contrast");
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
        let mut mixed = crate::theme::Palette::light();
        mixed.themed = true;
        mixed.overlay = crate::theme::Palette::TIDAL_MENU;
        mixed.text = egui::Color32::BLACK;
        app.palette = mixed;
        app.show_update = true;
        app.update = Some(crate::updates::Release {
            version: "9.9.9".into(),
            url: "https://example.invalid/release".into(),
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    super::show(&mut app, ui.ctx());
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        fn find_text_color(
            shapes: &[egui::epaint::ClippedShape],
            needle: &str,
        ) -> Option<egui::Color32> {
            fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Color32> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == needle => {
                        Some(t.galley.job.sections[0].format.color)
                    }
                    egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                    _ => None,
                }
            }
            shapes.iter().find_map(|c| walk(&c.shape, needle))
        }
        let title_ink = find_text_color(&shapes, "Update Tidalfast").expect("update dialog title");
        assert!(
            super::super::plugin_dom::contrast(title_ink, mixed.overlay) >= 4.5,
            "update dialog title {title_ink:?} must contrast against dark overlay {:?}",
            mixed.overlay
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn update_dialog_open_fade_scales_native_card_background() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                crate::native_theme::clear();
            }
        }
        let _guard = ResetGuard;
        let root = crate::paths::unique_test_dir("update-open-fade");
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
            crate::native_theme::resolve_variant("test:update-fade".into(), &variant, true, 1);
        let expected_rgb = resolved
            .region(crate::native_theme::RegionKind::Dialog)
            .fill
            .to_srgba_unmultiplied();
        app.palette = resolved.palette;
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        app.show_update = true;
        app.update = Some(crate::updates::Release {
            version: "9.9.9".into(),
            url: "https://example.invalid/release".into(),
        });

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
        let mid_alpha = mid_alpha.expect("mid-fade update card fill");
        assert!(
            mid_alpha < 220,
            "mid-fade update card background alpha must fade in with content, got {mid_alpha}"
        );
        let mut final_alpha = None;
        for step in 5..35 {
            final_alpha = run(1.0 + step as f64 * 0.02);
        }
        assert_eq!(final_alpha.expect("settled update card fill"), 255);

        crate::native_theme::clear();
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
