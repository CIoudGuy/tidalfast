//! Tidalfast's local listening activity view: time ranges, KPI tiles,
//! activity/hourly/weekday charts, and clickable top Tracks/Artists/Albums/Recent lists.

use std::borrow::Cow;
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Vec2, pos2, vec2};

use crate::activity::{LOCAL_TOP_TRACKS, LocalRange, LocalSort, LocalTab};
use crate::api::models::{Album, ArtistRef, Image, PlayableItem, Track};
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, Dialog, Loadable, Page};
use crate::play_stats::{PeriodTotals, RecentListen, StatsReport, TopEntry, Totals};
use crate::theme::{self, Icon, Palette};

use super::activity::{caps, caps_fit, streams};
use super::{skeleton, widgets};

const PANEL_RADIUS: u8 = 12;
const PILL_RADIUS: u8 = 8;
const ROW_H: f32 = 54.0;
const ART_SIZE: f32 = 38.0;

fn range_label(locale: Locale, range: LocalRange) -> Cow<'static, str> {
    match range {
        LocalRange::Today => pgettext(locale, "activity range", "Today"),
        LocalRange::Last7Days => pgettext(locale, "activity range", "7 Days"),
        LocalRange::ThisMonth => pgettext(locale, "activity range", "This Month"),
        LocalRange::ThisYear => pgettext(locale, "activity range", "This Year"),
        LocalRange::AllTime => pgettext(locale, "activity range", "All Time"),
    }
}

fn tab_label(locale: Locale, tab: LocalTab) -> Cow<'static, str> {
    match tab {
        LocalTab::Tracks => pgettext(locale, "activity list", "Tracks"),
        LocalTab::Artists => pgettext(locale, "activity list", "Artists"),
        LocalTab::Albums => pgettext(locale, "activity list", "Albums"),
        LocalTab::Recent => pgettext(locale, "activity list", "Recent"),
    }
}

fn sort_label(locale: Locale, sort: LocalSort) -> Cow<'static, str> {
    match sort {
        LocalSort::Streams => pgettext(locale, "activity sort", "Streams"),
        LocalSort::Time => pgettext(locale, "activity sort", "Time"),
    }
}

fn weekday_short(locale: Locale, index: usize) -> Cow<'static, str> {
    match index {
        0 => pgettext(locale, "weekday short", "Mon"),
        1 => pgettext(locale, "weekday short", "Tue"),
        2 => pgettext(locale, "weekday short", "Wed"),
        3 => pgettext(locale, "weekday short", "Thu"),
        4 => pgettext(locale, "weekday short", "Fri"),
        5 => pgettext(locale, "weekday short", "Sat"),
        _ => pgettext(locale, "weekday short", "Sun"),
    }
}

pub(super) fn format_duration_short(locale: Locale, ms: u64) -> String {
    let total_min = ms / 60_000;
    if total_min >= 60 {
        // Translators: A listening time like "12 h 5 min". Keep {hours} and {minutes}.
        gettext(locale, "{hours} h {minutes} min")
            .replace("{hours}", &(total_min / 60).to_string())
            .replace("{minutes}", &(total_min % 60).to_string())
    } else if total_min > 0 {
        // Translators: Short duration in minutes like "42 min". Keep {minutes}.
        gettext(locale, "{minutes} min").replace("{minutes}", &total_min.to_string())
    } else {
        let secs = (ms / 1_000).max(u64::from(ms > 0));
        // Translators: Short duration in seconds like "30 s". Keep {seconds}.
        gettext(locale, "{seconds} s").replace("{seconds}", &secs.to_string())
    }
}

fn days_count(locale: Locale, count: u32) -> String {
    // Translators: Number of days like "6 days". Keep {count}.
    ngettext(locale, "{count} day", "{count} days", count).replace("{count}", &count.to_string())
}

fn surface_fill(palette: &Palette) -> Color32 {
    if super::plugin_dom::page_see_through() {
        if palette.dark {
            Color32::from_white_alpha(18)
        } else {
            Color32::from_white_alpha(135)
        }
    } else if palette.tidal_dark() {
        Color32::from_rgb(0x18, 0x18, 0x1b)
    } else {
        palette.panel
    }
}

fn selected_pill_fill(palette: &Palette) -> Color32 {
    if super::plugin_dom::page_see_through() {
        if palette.dark {
            Color32::from_white_alpha(38)
        } else {
            Color32::from_white_alpha(185)
        }
    } else if palette.tidal_dark() {
        Color32::from_rgb(0x2b, 0x2b, 0x30)
    } else if palette.themed {
        palette.surface_active
    } else {
        Color32::from_rgb(0xe2, 0xe2, 0xe7)
    }
}

fn hover_fill(palette: &Palette) -> Color32 {
    if super::plugin_dom::page_see_through() {
        if palette.dark {
            Color32::from_white_alpha(24)
        } else {
            Color32::from_white_alpha(120)
        }
    } else {
        palette.surface_hover
    }
}

fn pill_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    selected: bool,
    height: f32,
) -> egui::Response {
    let font = if selected {
        theme::semibold(13.0)
    } else {
        theme::regular(13.0)
    };
    let text_color = if selected {
        palette.text
    } else {
        palette.secondary
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let size = vec2(galley.size().x + 22.0, height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label)
    });
    let fill = if selected {
        selected_pill_fill(palette)
    } else if response.hovered() {
        hover_fill(palette)
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(PILL_RADIUS), fill);
    }
    let pos = pos2(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, text_color);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    theme::focus_ring(ui, &response);
    response
}

fn action_pill(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
    danger: bool,
) -> egui::Response {
    let font = theme::medium(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let icon_sz = 13.5;
    let pad_x = 11.0;
    let gap = 6.0;
    let size = vec2(pad_x * 2.0 + icon_sz + gap + galley.size().x, 30.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let hovered = enabled && response.hovered();
    let (fill, ink) = if !enabled {
        (Color32::TRANSPARENT, palette.dim.gamma_multiply(0.6))
    } else if danger && hovered {
        let red = if palette.dark {
            Color32::from_rgb(0xf2, 0x6b, 0x6b)
        } else {
            Color32::from_rgb(0xc8, 0x28, 0x28)
        };
        (
            Color32::from_rgba_unmultiplied(0xe0, 0x48, 0x48, if palette.dark { 34 } else { 22 }),
            red,
        )
    } else if hovered {
        (hover_fill(palette), palette.text)
    } else {
        (surface_fill(palette), palette.secondary)
    };
    if fill != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(PILL_RADIUS), fill);
    }
    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + pad_x + icon_sz / 2.0, rect.center().y),
        Vec2::splat(icon_sz),
    );
    theme::paint_icon(ui, icon, icon_rect, icon_sz, ink);
    ui.painter().galley(
        pos2(
            icon_rect.right() + gap,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled {
        theme::focus_ring(ui, &response);
    }
    response
}

fn action_pill_width(ui: &egui::Ui, label: &str) -> f32 {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::medium(12.5), Color32::PLACEHOLDER);
    11.0 * 2.0 + 13.5 + 6.0 + galley.size().x
}

fn history_actions_rtl(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    has_history: bool,
    io_busy: bool,
) {
    ui.spacing_mut().item_spacing.x = 6.0;
    // Right-to-left order: Clear on far right, then Export, then Import.
    let clear_label = pgettext(locale, "activity history", "Clear");
    let clear_btn = action_pill(
        ui,
        palette,
        Icon::Trash,
        &clear_label,
        has_history && !io_busy,
        true,
    )
    .on_hover_text(gettext(locale, "Clear local listening history"));
    if clear_btn.clicked() {
        app.actions
            .push(Action::ShowDialog(Dialog::ConfirmClearActivityStats));
    }
    let export_label = pgettext(locale, "activity history", "Export");
    let export_btn = action_pill(
        ui,
        palette,
        Icon::Download,
        &export_label,
        has_history && !io_busy,
        false,
    )
    .on_hover_text(gettext(
        locale,
        "Export listening history (.jsonl, .csv, .json)",
    ));
    if export_btn.clicked() {
        app.actions.push(Action::ExportActivityStats(None));
    }
    let import_label = pgettext(locale, "activity history", "Import");
    let import_btn = action_pill(ui, palette, Icon::Upload, &import_label, !io_busy, false)
        .on_hover_text(gettext(
            locale,
            "Import and merge listening history (.jsonl, .csv, .json)",
        ));
    if import_btn.clicked() {
        app.actions.push(Action::ImportActivityStats(None));
    }
}

/// Renders Tidalfast's local listening activity section.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, width: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let io_busy = app.activity_io_busy;
    let has_history = match &app.activity.local {
        Loadable::Loaded(report) => report.total_records > 0 || report.totals.listens > 0,
        _ => false,
    };

    // Measure title + action buttons so they never collide in narrow windows or
    // longer translations (e.g. German/Russian).
    let header = caps(
        ui,
        &gettext(locale, "Listening in Tidalfast"),
        12.0,
        palette.secondary,
    );
    let import_label = pgettext(locale, "activity history", "Import");
    let export_label = pgettext(locale, "activity history", "Export");
    let clear_label = pgettext(locale, "activity history", "Clear");
    let actions_w = action_pill_width(ui, &import_label)
        + action_pill_width(ui, &export_label)
        + action_pill_width(ui, &clear_label)
        + 12.0;
    let single_row = header.size().x + actions_w + 20.0 <= width;

    // Header row: title + sleek right-aligned Import / Export / Clear actions.
    if single_row {
        ui.horizontal(|ui| {
            ui.set_min_width(width);
            let (title_rect, _) =
                ui.allocate_exact_size(vec2(header.size().x + 4.0, 30.0), Sense::hover());
            ui.painter().galley(
                pos2(
                    title_rect.left(),
                    title_rect.center().y - header.size().y / 2.0,
                ),
                header,
                palette.secondary,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                history_actions_rtl(app, ui, &palette, locale, has_history, io_busy);
            });
        });
    } else {
        let (title_rect, _) =
            ui.allocate_exact_size(vec2(header.size().x + 4.0, 24.0), Sense::hover());
        ui.painter().galley(
            pos2(
                title_rect.left(),
                title_rect.center().y - header.size().y / 2.0,
            ),
            header,
            palette.secondary,
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if action_pill(ui, &palette, Icon::Upload, &import_label, !io_busy, false)
                .on_hover_text(gettext(
                    locale,
                    "Import and merge listening history (.jsonl, .csv, .json)",
                ))
                .clicked()
            {
                app.actions.push(Action::ImportActivityStats(None));
            }
            if action_pill(
                ui,
                &palette,
                Icon::Download,
                &export_label,
                has_history && !io_busy,
                false,
            )
            .on_hover_text(gettext(
                locale,
                "Export listening history (.jsonl, .csv, .json)",
            ))
            .clicked()
            {
                app.actions.push(Action::ExportActivityStats(None));
            }
            if action_pill(
                ui,
                &palette,
                Icon::Trash,
                &clear_label,
                has_history && !io_busy,
                true,
            )
            .on_hover_text(gettext(locale, "Clear local listening history"))
            .clicked()
            {
                app.actions
                    .push(Action::ShowDialog(Dialog::ConfirmClearActivityStats));
            }
        });
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        for range in LocalRange::ALL {
            let label = range_label(locale, range);
            let selected = app.activity.local_range == range;
            if pill_button(ui, &palette, &label, selected, 30.0).clicked() && !selected {
                app.actions.push(Action::SetActivityLocalRange(range));
            }
        }
    });
    ui.add_space(16.0);

    let report = match &app.activity.local {
        Loadable::Loaded(report) => Arc::clone(report),
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(Page::MyActivity));
            return;
        }
        _ => {
            skeleton::block(ui, &palette, vec2(width, 84.0), f32::from(PANEL_RADIUS));
            ui.add_space(14.0);
            skeleton::lines(ui, &palette, 4, 48.0, 14.0, false);
            return;
        }
    };

    if report.totals.listens == 0 {
        theme::subtle(
            ui,
            &palette,
            &gettext(locale, "Nothing played in Tidalfast in this period yet."),
        );
        return;
    }

    kpi_strip(ui, &palette, locale, &report, width);
    ui.add_space(18.0);

    let has_periods = report.periods.len() > 1;
    let has_clock = report.hours.iter().any(|h| h.listened_ms > 0)
        || report.weekdays.iter().any(|d| d.listened_ms > 0);
    if has_periods || has_clock {
        charts(
            ui,
            &palette,
            locale,
            &report,
            app.activity.local_range,
            width,
        );
        ui.add_space(22.0);
    }

    // View tabs (Tracks / Artists / Albums / Recent) + Sort toggle (Streams / Time).
    let active_tab = app.activity.local_tab;
    let active_sort = app.activity.local_sort;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        for tab in LocalTab::ALL {
            let label = tab_label(locale, tab);
            if pill_button(ui, &palette, &label, active_tab == tab, 32.0).clicked()
                && active_tab != tab
            {
                app.actions.push(Action::SetActivityLocalTab(tab));
            }
        }
        if active_tab != LocalTab::Recent {
            ui.add_space(12.0);
            for sort in [LocalSort::Streams, LocalSort::Time] {
                let label = sort_label(locale, sort);
                if pill_button(ui, &palette, &label, active_sort == sort, 32.0).clicked()
                    && active_sort != sort
                {
                    app.actions.push(Action::SetActivityLocalSort(sort));
                }
            }
        }
    });
    ui.add_space(12.0);

    // Resolve missing artwork for the visible tab from local caches first,
    // then via one deduplicated background batch request.
    app.resolve_local_activity_art(&report);

    match active_tab {
        LocalTab::Tracks => {
            let items = if active_sort == LocalSort::Time {
                &report.top_tracks_by_time
            } else {
                &report.top_tracks_by_plays
            };
            top_list(app, ui, width, items, LocalTab::Tracks, active_sort);
        }
        LocalTab::Artists => {
            let items = if active_sort == LocalSort::Time {
                &report.top_artists_by_time
            } else {
                &report.top_artists_by_plays
            };
            top_list(app, ui, width, items, LocalTab::Artists, active_sort);
        }
        LocalTab::Albums => {
            let items = if active_sort == LocalSort::Time {
                &report.top_albums_by_time
            } else {
                &report.top_albums_by_plays
            };
            top_list(app, ui, width, items, LocalTab::Albums, active_sort);
        }
        LocalTab::Recent => recent_list(app, ui, width, &report.recent),
    }
}

fn kpi_strip(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    report: &StatsReport,
    width: f32,
) {
    let time_val = format_duration_short(locale, report.totals.listened_ms);
    let completion_pct = (report.completed_listens * 100)
        .checked_div(report.totals.listens)
        .unwrap_or(0)
        .min(100);
    let streams_tip = format!(
        "{} ({}%)",
        ngettext(
            locale,
            "{count} listen",
            "{count} listens",
            u32::try_from(report.totals.listens).unwrap_or(u32::MAX),
        )
        .replace("{count}", &report.totals.listens.to_string()),
        completion_pct,
    );
    let streak_tip = gettext(locale, "Longest: {days}")
        .replace("{days}", &days_count(locale, report.longest_streak_days));
    let unique_val = if report.unique_tracks > 0 {
        report.unique_tracks.to_string()
    } else {
        report.top_tracks_by_plays.len().to_string()
    };
    let unique_tip = format!(
        "{} / {} / {}",
        ngettext(
            locale,
            "{count} track",
            "{count} tracks",
            report.unique_tracks
        )
        .replace("{count}", &report.unique_tracks.to_string()),
        ngettext(
            locale,
            "{count} artist",
            "{count} artists",
            report.unique_artists
        )
        .replace("{count}", &report.unique_artists.to_string()),
        ngettext(
            locale,
            "{count} album",
            "{count} albums",
            report.unique_albums
        )
        .replace("{count}", &report.unique_albums.to_string()),
    );
    let tiles: [(String, Cow<'static, str>, Option<String>); 5] = [
        (time_val, gettext(locale, "Listening time"), None),
        (
            report.totals.streams.to_string(),
            gettext(locale, "Streams"),
            Some(streams_tip),
        ),
        (
            days_count(locale, report.active_days),
            gettext(locale, "Active days"),
            None,
        ),
        (
            days_count(locale, report.current_streak_days),
            gettext(locale, "Streak"),
            Some(streak_tip),
        ),
        (
            unique_val,
            gettext(locale, "Unique tracks"),
            Some(unique_tip),
        ),
    ];

    let cols = if width >= 760.0 {
        5
    } else if width >= 500.0 {
        3
    } else if width >= 290.0 {
        2
    } else {
        1
    };
    let gap = 10.0;
    let tile_w = ((width - gap * (cols - 1) as f32) / cols as f32).max(1.0);
    let tile_h = 74.0;
    let fill = surface_fill(palette);

    for chunk in tiles.chunks(cols) {
        let (row_rect, _) = ui.allocate_exact_size(vec2(width, tile_h), Sense::hover());
        for (i, (value, label, tip)) in chunk.iter().enumerate() {
            let rect = Rect::from_min_size(
                pos2(row_rect.left() + i as f32 * (tile_w + gap), row_rect.top()),
                vec2(tile_w, tile_h),
            );
            ui.painter()
                .rect_filled(rect, CornerRadius::same(PANEL_RADIUS), fill);
            let inner_w = (tile_w - 28.0).max(20.0);
            let val_galley = crate::bidi::layout(
                ui.painter(),
                value,
                theme::bold(21.0),
                palette.text,
                inner_w,
                1,
                Some('…'),
            );
            let lbl_galley = caps_fit(ui, label, 10.5, palette.dim, inner_w);
            ui.painter().galley(
                pos2(rect.left() + 14.0, rect.top() + 14.0),
                val_galley,
                palette.text,
            );
            ui.painter().galley(
                pos2(
                    rect.left() + 14.0,
                    rect.bottom() - 14.0 - lbl_galley.size().y,
                ),
                lbl_galley,
                palette.dim,
            );
            if let Some(tip) = tip {
                let resp = ui.interact(
                    rect,
                    ui.id().with(("local-kpi", label.as_ref())),
                    Sense::hover(),
                );
                resp.on_hover_text(tip);
            }
        }
        ui.add_space(gap);
    }
}

fn charts(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    report: &StatsReport,
    range: LocalRange,
    width: f32,
) {
    let gap = 12.0;
    let has_periods = report.periods.len() > 1;
    let has_hours = report.hours.iter().any(|h| h.listened_ms > 0);
    let has_weekdays = report.weekdays.iter().any(|d| d.listened_ms > 0);

    if has_periods {
        period_chart(ui, palette, locale, &report.periods, range, width);
        if has_hours || has_weekdays {
            ui.add_space(gap);
        }
    }

    if has_hours && has_weekdays && width >= 680.0 {
        let half = (width - gap) / 2.0;
        let card_h = 152.0;
        let (row_rect, _) = ui.allocate_exact_size(vec2(width, card_h), Sense::hover());
        let left = Rect::from_min_size(row_rect.min, vec2(half, card_h));
        let right =
            Rect::from_min_size(pos2(left.right() + gap, row_rect.top()), vec2(half, card_h));
        hours_chart(ui, palette, locale, &report.hours, left);
        weekdays_chart(ui, palette, locale, &report.weekdays, right);
    } else {
        if has_hours {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 152.0), Sense::hover());
            hours_chart(ui, palette, locale, &report.hours, rect);
            if has_weekdays {
                ui.add_space(gap);
            }
        }
        if has_weekdays {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 152.0), Sense::hover());
            weekdays_chart(ui, palette, locale, &report.weekdays, rect);
        }
    }
}

fn paint_chart_card(
    ui: &mut egui::Ui,
    palette: &Palette,
    rect: Rect,
    title: &str,
    right_note: Option<&str>,
) -> Rect {
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(PANEL_RADIUS),
        surface_fill(palette),
    );
    let header = caps(ui, title, 10.5, palette.secondary);
    ui.painter().galley(
        pos2(rect.left() + 16.0, rect.top() + 14.0),
        header,
        palette.secondary,
    );
    if let Some(note) = right_note {
        let galley =
            ui.painter()
                .layout_no_wrap(note.to_string(), theme::semibold(11.0), palette.dim);
        ui.painter().galley(
            pos2(rect.right() - 16.0 - galley.size().x, rect.top() + 13.0),
            galley,
            palette.dim,
        );
    }
    Rect::from_min_max(
        pos2(rect.left() + 16.0, rect.top() + 40.0),
        pos2(rect.right() - 16.0, rect.bottom() - 26.0),
    )
}

fn period_chart(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    periods: &[PeriodTotals],
    range: LocalRange,
    width: f32,
) {
    // Keep at most the latest 31 buckets so bars stay crisp and readable.
    let slice = if periods.len() > 31 {
        &periods[periods.len() - 31..]
    } else {
        periods
    };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 156.0), Sense::hover());
    let plot = paint_chart_card(ui, palette, rect, &gettext(locale, "Activity"), None);
    let max_ms = slice
        .iter()
        .map(|p| p.totals.listened_ms)
        .max()
        .unwrap_or(1)
        .max(1);
    let count = slice.len().max(1);
    let step = plot.width() / count as f32;
    let bar_w = (step * 0.68).clamp(3.0, 26.0);

    for (i, bucket) in slice.iter().enumerate() {
        let frac = bucket.totals.listened_ms as f32 / max_ms as f32;
        let h = (plot.height() * frac).max(if bucket.totals.listened_ms > 0 {
            3.0
        } else {
            0.0
        });
        let cx = plot.left() + (i as f32 + 0.5) * step;
        let bar = Rect::from_min_max(
            pos2(cx - bar_w / 2.0, plot.bottom() - h),
            pos2(cx + bar_w / 2.0, plot.bottom()),
        );
        let hit = Rect::from_min_max(
            pos2(plot.left() + i as f32 * step, plot.top()),
            pos2(plot.left() + (i + 1) as f32 * step, plot.bottom()),
        );
        let resp = ui.interact(hit, ui.id().with(("period-bar", i)), Sense::hover());
        let color = if resp.hovered() {
            palette.accent
        } else {
            palette.accent.gamma_multiply(0.72)
        };
        if h > 0.0 {
            ui.painter().rect_filled(bar, CornerRadius::same(3), color);
        }
        let date_label = match range {
            LocalRange::ThisYear | LocalRange::AllTime => {
                format!("{}-{:02}", bucket.start.year(), bucket.start.month())
            }
            _ => format!("{:02}-{:02}", bucket.start.month(), bucket.start.day()),
        };
        resp.on_hover_text(format!(
            "{date_label}: {} ({})",
            streams(locale, bucket.totals.streams),
            format_duration_short(locale, bucket.totals.listened_ms),
        ));
        if i == 0 || i + 1 == count || (count > 6 && i == count / 2) {
            let align = if i == 0 {
                Align2::LEFT_TOP
            } else if i + 1 == count {
                Align2::RIGHT_TOP
            } else {
                Align2::CENTER_TOP
            };
            let x = if i == 0 {
                plot.left()
            } else if i + 1 == count {
                plot.right()
            } else {
                cx
            };
            ui.painter().text(
                pos2(x, plot.bottom() + 6.0),
                align,
                date_label,
                theme::regular(10.5),
                palette.dim,
            );
        }
    }
}

fn hours_chart(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    hours: &[Totals; 24],
    rect: Rect,
) {
    let (peak_hour, peak_val) = hours
        .iter()
        .enumerate()
        .max_by_key(|(_, h)| h.listened_ms)
        .map_or((0, 0), |(i, h)| (i, h.listened_ms));
    let peak_note = (peak_val > 0).then(|| format!("{peak_hour:02}:00"));
    let plot = paint_chart_card(
        ui,
        palette,
        rect,
        &gettext(locale, "Time of day"),
        peak_note.as_deref(),
    );
    let max_ms = peak_val.max(1);
    let step = plot.width() / 24.0;
    let bar_w = (step * 0.65).clamp(2.5, 16.0);
    let base_bar = if palette.dark {
        Color32::from_white_alpha(18)
    } else {
        Color32::from_black_alpha(14)
    };

    for (hour, totals) in hours.iter().enumerate() {
        let cx = plot.left() + (hour as f32 + 0.5) * step;
        let hit = Rect::from_min_max(
            pos2(plot.left() + hour as f32 * step, plot.top()),
            pos2(plot.left() + (hour + 1) as f32 * step, plot.bottom()),
        );
        let resp = ui.interact(hit, ui.id().with(("hour-bar", hour)), Sense::hover());
        let frac = totals.listened_ms as f32 / max_ms as f32;
        let h = if totals.listened_ms > 0 {
            (plot.height() * frac).max(3.0)
        } else {
            2.0
        };
        let bar = Rect::from_min_max(
            pos2(cx - bar_w / 2.0, plot.bottom() - h),
            pos2(cx + bar_w / 2.0, plot.bottom()),
        );
        let color = if totals.listened_ms == 0 {
            base_bar
        } else if resp.hovered() || hour == peak_hour {
            palette.accent
        } else {
            palette.accent.gamma_multiply(0.65)
        };
        ui.painter().rect_filled(bar, CornerRadius::same(2), color);
        resp.on_hover_text(format!(
            "{hour:02}:00 - {hour:02}:59: {} ({})",
            streams(locale, totals.streams),
            format_duration_short(locale, totals.listened_ms),
        ));
    }
    for mark in [0usize, 6, 12, 18, 23] {
        let x = plot.left() + (mark as f32 + 0.5) * step;
        ui.painter().text(
            pos2(x, plot.bottom() + 6.0),
            Align2::CENTER_TOP,
            format!("{mark:02}"),
            theme::regular(10.0),
            palette.dim,
        );
    }
}

fn weekdays_chart(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    weekdays: &[Totals; 7],
    rect: Rect,
) {
    let (peak_day, peak_val) = weekdays
        .iter()
        .enumerate()
        .max_by_key(|(_, d)| d.listened_ms)
        .map_or((0, 0), |(i, d)| (i, d.listened_ms));
    let peak_note = (peak_val > 0).then(|| weekday_short(locale, peak_day).into_owned());
    let plot = paint_chart_card(
        ui,
        palette,
        rect,
        &gettext(locale, "Day of week"),
        peak_note.as_deref(),
    );
    let max_ms = peak_val.max(1);
    let step = plot.width() / 7.0;
    let bar_w = (step * 0.48).clamp(8.0, 32.0);
    let base_bar = if palette.dark {
        Color32::from_white_alpha(18)
    } else {
        Color32::from_black_alpha(14)
    };

    for (day, totals) in weekdays.iter().enumerate() {
        let cx = plot.left() + (day as f32 + 0.5) * step;
        let hit = Rect::from_min_max(
            pos2(plot.left() + day as f32 * step, plot.top()),
            pos2(plot.left() + (day + 1) as f32 * step, plot.bottom()),
        );
        let resp = ui.interact(hit, ui.id().with(("weekday-bar", day)), Sense::hover());
        let frac = totals.listened_ms as f32 / max_ms as f32;
        let h = if totals.listened_ms > 0 {
            (plot.height() * frac).max(3.0)
        } else {
            2.0
        };
        let bar = Rect::from_min_max(
            pos2(cx - bar_w / 2.0, plot.bottom() - h),
            pos2(cx + bar_w / 2.0, plot.bottom()),
        );
        let color = if totals.listened_ms == 0 {
            base_bar
        } else if resp.hovered() || day == peak_day {
            palette.accent
        } else {
            palette.accent.gamma_multiply(0.65)
        };
        ui.painter().rect_filled(bar, CornerRadius::same(3), color);
        let label = weekday_short(locale, day);
        resp.on_hover_text(format!(
            "{label}: {} ({})",
            streams(locale, totals.streams),
            format_duration_short(locale, totals.listened_ms),
        ));
        ui.painter().text(
            pos2(cx, plot.bottom() + 6.0),
            Align2::CENTER_TOP,
            label.as_ref(),
            theme::regular(10.5),
            palette.dim,
        );
    }
}

fn artist_refs_from_pairs(pairs: &[(String, String)]) -> Vec<ArtistRef> {
    pairs
        .iter()
        .filter(|(_, name)| !name.is_empty())
        .map(|(id, name)| ArtistRef {
            id: (!id.is_empty()).then(|| id.clone()),
            name: name.clone(),
            uri: (!id.is_empty()).then(|| format!("tidal:artist:{id}")),
            picture: None,
        })
        .collect()
}

fn fill_track_art(track: &mut Track, art_url: Option<&str>) {
    let Some(url) = art_url.filter(|u| !u.is_empty()) else {
        return;
    };
    let album = track.album.get_or_insert_with(Album::default);
    if album.images.is_empty() {
        album.images.push(Image {
            url: url.to_string(),
            width: None,
            height: None,
        });
    }
}

fn playable_from_top_entry(app: &App, entry: &TopEntry, art_url: Option<&str>) -> PlayableItem {
    let art_url = art_url.filter(|u| !u.is_empty());
    if let Some(cached) = app.cached_item(&entry.uri) {
        let mut track = cached.clone();
        fill_track_art(&mut track, art_url);
        return PlayableItem::Track(track.into());
    }
    let id = crate::util::uri_id(&entry.uri).map(str::to_string);
    let artists = if !entry.artists.is_empty() {
        artist_refs_from_pairs(&entry.artists)
    } else if !entry.subtitle.is_empty() {
        entry
            .subtitle
            .split(", ")
            .filter(|name| !name.is_empty())
            .map(|name| ArtistRef {
                name: name.to_string(),
                ..Default::default()
            })
            .collect()
    } else {
        Vec::new()
    };
    let album_id = crate::util::uri_id(&entry.album_uri)
        .unwrap_or_default()
        .to_string();
    let album = if !album_id.is_empty() || !entry.album_name.is_empty() || art_url.is_some() {
        let images = art_url
            .map(|url| {
                vec![Image {
                    url: url.to_string(),
                    width: None,
                    height: None,
                }]
            })
            .unwrap_or_default();
        Some(Album {
            id: album_id,
            name: entry.album_name.clone(),
            uri: entry.album_uri.clone(),
            images,
            ..Default::default()
        })
    } else {
        None
    };
    PlayableItem::Track(
        Track {
            id,
            name: entry.name.clone(),
            uri: entry.uri.clone(),
            duration_ms: entry.duration_ms,
            artists,
            album,
            ..Default::default()
        }
        .into(),
    )
}

fn playable_from_recent(app: &App, item: &RecentListen, art_url: Option<&str>) -> PlayableItem {
    let art_url = art_url.filter(|u| !u.is_empty());
    let uri = item.uri();
    if let Some(cached) = app.cached_item(&uri) {
        let mut track = cached.clone();
        fill_track_art(&mut track, art_url);
        return PlayableItem::Track(track.into());
    }
    let album = if !item.album_id.is_empty() || !item.album_name.is_empty() || art_url.is_some() {
        let images = art_url
            .map(|url| {
                vec![Image {
                    url: url.to_string(),
                    width: None,
                    height: None,
                }]
            })
            .unwrap_or_default();
        let album_uri = if item.album_id.is_empty() {
            String::new()
        } else {
            format!("tidal:album:{}", item.album_id)
        };
        Some(Album {
            id: item.album_id.clone(),
            name: item.album_name.clone(),
            uri: album_uri,
            images,
            ..Default::default()
        })
    } else {
        None
    };
    PlayableItem::Track(
        Track {
            id: (!item.track_id.is_empty()).then(|| item.track_id.clone()),
            name: item.track_name.clone(),
            uri,
            duration_ms: item.duration_ms,
            artists: artist_refs_from_pairs(&item.artists),
            album,
            ..Default::default()
        }
        .into(),
    )
}

fn top_list(
    app: &mut App,
    ui: &mut egui::Ui,
    width: f32,
    items: &[TopEntry],
    tab: LocalTab,
    sort: LocalSort,
) {
    let palette = app.palette;
    let locale = app.locale;
    let shown: Vec<&TopEntry> = items.iter().take(LOCAL_TOP_TRACKS).collect();
    if shown.is_empty() {
        theme::subtle(ui, &palette, &gettext(locale, "No items yet."));
        return;
    }
    let max_metric = shown
        .iter()
        .map(|entry| {
            if sort == LocalSort::Time {
                entry.listened_ms
            } else {
                entry.plays
            }
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let play_uris: Vec<String> = if tab == LocalTab::Tracks {
        shown
            .iter()
            .filter(|entry| !entry.uri.is_empty())
            .map(|entry| entry.uri.clone())
            .collect()
    } else {
        Vec::new()
    };

    let (fallback_icon, round_art) = match tab {
        LocalTab::Tracks => (Icon::Music, false),
        LocalTab::Artists => (Icon::Mic, true),
        LocalTab::Albums => (Icon::Disc, false),
        LocalTab::Recent => (Icon::Music, false),
    };

    let compact = width < 380.0;
    let bar_w = if width >= 620.0 { 72.0 } else { 0.0 };
    let format_right = |entry: &TopEntry| -> String {
        if compact {
            if sort == LocalSort::Time && entry.listened_ms > 0 {
                format_duration_short(locale, entry.listened_ms)
            } else if width < 280.0 {
                entry.plays.to_string()
            } else {
                streams(locale, entry.plays)
            }
        } else if entry.listened_ms > 0 {
            if sort == LocalSort::Time {
                format!(
                    "{} · {}",
                    format_duration_short(locale, entry.listened_ms),
                    streams(locale, entry.plays)
                )
            } else {
                format!(
                    "{} · {}",
                    streams(locale, entry.plays),
                    format_duration_short(locale, entry.listened_ms)
                )
            }
        } else {
            streams(locale, entry.plays)
        }
    };
    let right_texts: Vec<String> = shown.iter().map(|entry| format_right(entry)).collect();
    // Reserve a shared right-side metric column width when bars are drawn so
    // every row's relative progress bar starts on the exact same vertical axis.
    let shared_metric_w = if bar_w > 0.0 {
        right_texts
            .iter()
            .map(|text| {
                ui.painter()
                    .layout_no_wrap(text.clone(), theme::semibold(12.0), palette.secondary)
                    .size()
                    .x
            })
            .fold(0.0f32, f32::max)
            .min(220.0)
    } else {
        0.0
    };

    for (index, (entry, right_text)) in shown.into_iter().zip(right_texts).enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), hover_fill(&palette));
        }
        let y = rect.center().y;
        ui.painter().text(
            pos2(rect.left() + 18.0, y),
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            theme::semibold(13.0),
            palette.dim,
        );
        let art_rect = Rect::from_center_size(
            pos2(rect.left() + 42.0 + ART_SIZE / 2.0, y),
            Vec2::splat(ART_SIZE),
        );
        let art_url: Option<String> = if !entry.image.is_empty() {
            Some(entry.image.clone())
        } else {
            let id = crate::util::uri_id(&entry.uri).unwrap_or_default();
            match tab {
                LocalTab::Tracks => {
                    let album_id = crate::util::uri_id(&entry.album_uri).unwrap_or_default();
                    app.activity
                        .art
                        .track_url(&entry.uri, album_id)
                        .or_else(|| app.activity.art.track_url(id, album_id))
                        .map(str::to_string)
                }
                LocalTab::Artists => app.activity.art.artist_url(id).map(str::to_string),
                LocalTab::Albums => app.activity.art.album_url(id).map(str::to_string),
                LocalTab::Recent => None,
            }
        };
        let row_icon =
            if tab == LocalTab::Tracks && crate::tidal_engine::video::is_video_uri(&entry.uri) {
                Icon::ListVideo
            } else {
                fallback_icon
            };
        widgets::paint_cover(
            ui,
            &palette,
            art_url.as_deref(),
            art_rect,
            if round_art { ART_SIZE / 2.0 } else { 4.0 },
            row_icon,
            Some(app.backend.art()),
        );

        let metric = if sort == LocalSort::Time {
            entry.listened_ms
        } else {
            entry.plays
        };
        let frac = (metric as f32 / max_metric as f32).clamp(0.0, 1.0);
        let text_left = art_rect.right() + 12.0;
        let max_right_w = (rect.right() - text_left - 80.0).clamp(0.0, 220.0);
        let right_block = if max_right_w >= 28.0 {
            let count = crate::bidi::layout(
                ui.painter(),
                &right_text,
                theme::semibold(12.0),
                palette.secondary,
                max_right_w,
                1,
                Some('…'),
            );
            let count_width = count.size().x;
            let metric_col = if bar_w > 0.0 {
                shared_metric_w.max(count_width).min(max_right_w)
            } else {
                count_width
            };
            let block = metric_col + if bar_w > 0.0 { bar_w + 14.0 } else { 0.0 };
            ui.painter().galley(
                pos2(rect.right() - 12.0 - count_width, y - count.size().y / 2.0),
                count,
                palette.secondary,
            );
            if bar_w > 0.0 {
                let bar_left = rect.right() - 12.0 - block;
                let bar_track = Rect::from_min_size(pos2(bar_left, y - 2.0), vec2(bar_w, 4.0));
                let track_fill = if palette.dark {
                    Color32::from_white_alpha(20)
                } else {
                    Color32::from_black_alpha(16)
                };
                ui.painter()
                    .rect_filled(bar_track, CornerRadius::same(2), track_fill);
                let bar_fill = Rect::from_min_size(bar_track.min, vec2(bar_w * frac, 4.0));
                ui.painter().rect_filled(
                    bar_fill,
                    CornerRadius::same(2),
                    palette.accent.gamma_multiply(0.8),
                );
            }
            block + 12.0
        } else {
            0.0
        };

        let text_width = (rect.right() - text_left - right_block - 12.0).max(40.0);
        let name = crate::bidi::layout(
            ui.painter(),
            &entry.name,
            theme::semibold(14.0),
            palette.text,
            text_width,
            1,
            Some('…'),
        );
        if entry.subtitle.is_empty() {
            ui.painter()
                .galley(pos2(text_left, y - name.size().y / 2.0), name, palette.text);
        } else {
            let subtitle = crate::bidi::layout(
                ui.painter(),
                &entry.subtitle,
                theme::regular(12.0),
                palette.secondary,
                text_width,
                1,
                Some('…'),
            );
            ui.painter()
                .galley(pos2(text_left, y - 16.0), name, palette.text);
            ui.painter()
                .galley(pos2(text_left, y + 2.0), subtitle, palette.secondary);
        }

        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                if entry.subtitle.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{}, {}", entry.name, entry.subtitle)
                },
            )
        });
        if response.hovered() && !entry.uri.is_empty() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        theme::focus_ring(ui, &response);

        if response.clicked() && !entry.uri.is_empty() {
            match tab {
                LocalTab::Tracks => {
                    if let Some(play_index) = play_uris.iter().position(|uri| uri == &entry.uri) {
                        app.actions.push(Action::PlayUris {
                            uris: play_uris.clone(),
                            index: play_index as u32,
                        });
                    }
                }
                LocalTab::Artists => {
                    if let Some(id) = crate::util::uri_id(&entry.uri) {
                        app.actions.push(Action::Open(Page::Artist(id.to_string())));
                    }
                }
                LocalTab::Albums => {
                    if let Some(id) = crate::util::uri_id(&entry.uri) {
                        app.actions.push(Action::Open(Page::Album(id.to_string())));
                    }
                }
                LocalTab::Recent => {}
            }
        }
        if !entry.uri.is_empty() {
            let menu_id = ui.make_persistent_id(("local-activity-menu", tab as u8, &entry.uri));
            if response.secondary_clicked() || egui::Popup::is_id_open(ui.ctx(), menu_id) {
                if tab == LocalTab::Tracks {
                    let playable = playable_from_top_entry(app, entry, art_url.as_deref());
                    widgets::context_popup(&response)
                        .id(menu_id)
                        .frame(widgets::menu_frame(&palette))
                        .show(|ui| {
                            super::menus::item_menu(ui, app, &playable, None, None);
                        });
                } else {
                    let uri = entry.uri.clone();
                    let title = entry.name.clone();
                    let subtitle = entry.subtitle.clone();
                    let image = art_url;
                    widgets::context_popup(&response)
                        .id(menu_id)
                        .frame(widgets::menu_frame(&palette))
                        .show(|ui| {
                            let head = super::menus::MenuHead {
                                image,
                                title: title.clone(),
                                subtitle,
                                artists: Vec::new(),
                                round: round_art,
                            };
                            super::menus::context_menu_with_head(
                                ui,
                                app,
                                &uri,
                                &title,
                                None,
                                Some(head),
                            );
                        });
                }
            }
        }
    }
}

fn recent_list(app: &mut App, ui: &mut egui::Ui, width: f32, recent: &[RecentListen]) {
    let palette = app.palette;
    let locale = app.locale;
    if recent.is_empty() {
        theme::subtle(ui, &palette, &gettext(locale, "No recent plays."));
        return;
    }
    let tz = jiff::tz::TimeZone::system();
    let mut play_uris: Vec<String> = Vec::with_capacity(recent.len());
    let mut row_play_index: Vec<Option<usize>> = Vec::with_capacity(recent.len());
    for r in recent {
        let uri = r.uri();
        if uri.is_empty() {
            row_play_index.push(None);
        } else {
            let idx = play_uris.len();
            play_uris.push(uri);
            row_play_index.push(Some(idx));
        }
    }

    for (index, item) in recent.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), hover_fill(&palette));
        }
        let y = rect.center().y;
        let art_rect = Rect::from_center_size(
            pos2(rect.left() + 12.0 + ART_SIZE / 2.0, y),
            Vec2::splat(ART_SIZE),
        );
        let item_uri = item.uri();
        let art_url: Option<String> = if !item.image.is_empty() {
            Some(item.image.clone())
        } else {
            app.activity
                .art
                .track_url(&item_uri, &item.album_id)
                .or_else(|| app.activity.art.track_url(&item.track_id, &item.album_id))
                .map(str::to_string)
        };
        widgets::paint_cover(
            ui,
            &palette,
            art_url.as_deref(),
            art_rect,
            4.0,
            if item.video {
                Icon::ListVideo
            } else {
                Icon::Music
            },
            Some(app.backend.art()),
        );

        let text_left = art_rect.right() + 12.0;
        let when_label = if width >= 360.0 {
            jiff::Timestamp::from_millisecond(item.start_ms)
                .ok()
                .map(|ts| {
                    let z = ts.to_zoned(tz.clone());
                    format!(
                        "{:02}-{:02} {:02}:{:02}",
                        z.month(),
                        z.day(),
                        z.hour(),
                        z.minute()
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let right_text = if when_label.is_empty() {
            format_duration_short(locale, item.listened_ms)
        } else {
            format!(
                "{} · {when_label}",
                format_duration_short(locale, item.listened_ms),
            )
        };
        let max_right_w = (rect.right() - text_left - 80.0).clamp(0.0, 200.0);
        let right_w = if max_right_w >= 28.0 {
            let right_galley = crate::bidi::layout(
                ui.painter(),
                &right_text,
                theme::regular(12.0),
                palette.dim,
                max_right_w,
                1,
                Some('…'),
            );
            let w = right_galley.size().x;
            ui.painter().galley(
                pos2(rect.right() - 12.0 - w, y - right_galley.size().y / 2.0),
                right_galley,
                palette.dim,
            );
            w + 12.0
        } else {
            0.0
        };

        let artists = item
            .artists
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let text_width = (rect.right() - text_left - right_w - 12.0).max(40.0);
        let name = crate::bidi::layout(
            ui.painter(),
            &item.track_name,
            theme::semibold(14.0),
            palette.text,
            text_width,
            1,
            Some('…'),
        );
        let subtitle = crate::bidi::layout(
            ui.painter(),
            &artists,
            theme::regular(12.0),
            palette.secondary,
            text_width,
            1,
            Some('…'),
        );
        ui.painter()
            .galley(pos2(text_left, y - 16.0), name, palette.text);
        ui.painter()
            .galley(pos2(text_left, y + 2.0), subtitle, palette.secondary);

        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                if artists.is_empty() {
                    item.track_name.clone()
                } else {
                    format!("{}, {artists}", item.track_name)
                },
            )
        });
        if response.hovered() && !item_uri.is_empty() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        theme::focus_ring(ui, &response);

        if response.clicked()
            && let Some(play_index) = row_play_index[index]
        {
            app.actions.push(Action::PlayUris {
                uris: play_uris.clone(),
                index: play_index as u32,
            });
        }
        if !item_uri.is_empty() {
            let menu_id = ui.make_persistent_id(("local-recent-menu", index, item.start_ms));
            if response.secondary_clicked() || egui::Popup::is_id_open(ui.ctx(), menu_id) {
                let playable = playable_from_recent(app, item, art_url.as_deref());
                widgets::context_popup(&response)
                    .id(menu_id)
                    .frame(widgets::menu_frame(&palette))
                    .show(|ui| {
                        super::menus::item_menu(ui, app, &playable, None, None);
                    });
            }
        }
    }
}
