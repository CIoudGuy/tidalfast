//! TIDAL 2.49.0 Studio Insights page (`Page::Insights`): timeframe selector,
//! Streams KPI + interactive line chart, New followers, and Collection adds.

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, pos2, vec2};

use crate::api::tidal::studio::{InsightPoint, InsightsRange, InsightsReport};
use crate::app::App;
use crate::model::{Action, Loadable, Page};
use crate::studio::StudioAction;
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::{skeleton, widgets};

const CHART_HEIGHT: f32 = 180.0;
const RANGES: [InsightsRange; 3] = [
    InsightsRange::Days7,
    InsightsRange::Days28,
    InsightsRange::Months12,
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let selected = app.studio.insights_range;
    ui.add_space(super::collection::HERO_TOP);

    let (heading, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let title = "Insights";
    let title_color = super::plugin_dom::headline_color(palette.text);
    let title_galley = super::plugin_dom::headline_galley(
        ui,
        title.to_string(),
        super::plugin_dom::headline_font(27.0),
        title_color,
    );
    let title_rect = Align2::LEFT_CENTER.anchor_size(heading.left_center(), title_galley.size());
    ui.painter()
        .galley(title_rect.min, title_galley, title_color);
    super::plugin_dom::page_title(ui, title, title_rect, true);
    let noted_title = super::plugin_dom::rect(title_rect);
    super::plugin_dom::note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.studio_stats = Some(crate::luna::dom_anchors::StudioStatsPage {
                title: Some((title.to_string(), noted_title)),
                ..Default::default()
            });
        }
    });
    ui.add_space(16.0);

    // Right-aligned timeframe pill (`28 days v`) matching TIDAL 2.49.0.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let pill = range_pill(ui, &palette, selected.pill_label());
            let noted_range = super::plugin_dom::rect(pill.rect);
            let range_text = selected.pill_label().to_string();
            super::plugin_dom::note(|f| {
                if let Some(s) = f.page.as_mut().and_then(|p| p.studio_stats.as_mut()) {
                    s.range_label = Some((range_text, noted_range));
                }
            });
            widgets::menu_popup(&pill)
                .frame(widgets::menu_frame(&palette))
                .align(egui::RectAlign::BOTTOM_END)
                .gap(8.0)
                .show(|ui| {
                    ui.set_width(172.0);
                    let palette = widgets::menu_palette(&palette);
                    for range in RANGES {
                        if range_menu_row(ui, &palette, range.label(), range == selected) {
                            app.actions
                                .push(Action::Studio(StudioAction::SelectInsightsRange(range)));
                        }
                    }
                });
        });
    });

    match &app.studio.insights {
        Loadable::Failed(err) => {
            let err = err.clone();
            ui.add_space(16.0);
            widgets::error_row(ui, app, &err, Some(Page::Insights));
            return;
        }
        Loadable::Loading | Loadable::NotLoaded if app.studio.home.get().is_none() => {
            ui.add_space(16.0);
            skeleton::loading(ui, "insights");
            let (rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), CHART_HEIGHT + 80.0),
                Sense::hover(),
            );
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(12),
                palette.surface.gamma_multiply(0.5),
            );
            return;
        }
        _ => {}
    }

    let report = app
        .studio
        .insights_report(selected)
        .cloned()
        .unwrap_or_else(|| fallback_report(app, selected));

    // Primary Streams KPI.
    let kpi_val = theme::text(
        ui,
        util::format_compact_count(report.total_streams),
        theme::bold(36.0),
        palette.text,
    )
    .rect;
    let kpi_lbl = theme::text(ui, "Streams", theme::regular(13.0), palette.secondary).rect;
    let noted_streams = super::plugin_dom::rect(kpi_val.union(kpi_lbl));
    ui.add_space(28.0);

    // Full-width Streams chart + hover tooltip + 3 X-axis date labels.
    let chart_rect = streams_chart(ui, &palette, &report);
    let noted_chart = super::plugin_dom::rect(chart_rect);
    ui.add_space(28.0);

    // Secondary KPIs: New followers and Collection adds.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 32.0;
        kpi_block(ui, &palette, "New followers", report.new_followers);
        kpi_block(ui, &palette, "Collection adds", report.collection_adds);
    });
    let page_rect = Rect::from_min_max(heading.min, pos2(heading.right(), ui.cursor().top()));
    let noted_page = super::plugin_dom::rect(page_rect);
    super::plugin_dom::note(|f| {
        if let Some(s) = f.page.as_mut().and_then(|p| p.studio_stats.as_mut()) {
            s.rect = noted_page;
            s.streams_rect = noted_streams;
            s.streams_chart_rect = noted_chart;
        }
    });
}

fn fallback_report(app: &App, range: InsightsRange) -> InsightsReport {
    if range == InsightsRange::Days28
        && let Some(home) = app.studio.home.get()
    {
        return InsightsReport {
            range,
            total_streams: home.streams_28d,
            series: home.streams_28d_series.clone(),
            ..InsightsReport::default()
        };
    }
    InsightsReport {
        range,
        ..InsightsReport::default()
    }
}

fn range_pill(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::semibold(13.0), palette.text);
    let size = vec2(galley.size().x + 42.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            palette.surface_active
        } else if palette.tidal_dark() {
            Color32::from_rgb(0x1B, 0x1B, 0x1E)
        } else {
            palette.surface
        };
        ui.painter().rect_filled(rect, CornerRadius::same(17), fill);
        ui.painter().galley(
            pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0),
            galley,
            palette.text,
        );
        let chev =
            Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(14.0, 14.0));
        theme::paint_icon(ui, Icon::ChevronDown, chev, 14.0, palette.secondary);
    }
    theme::focus_ring(ui, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn range_menu_row(ui: &mut egui::Ui, palette: &Palette, label: &str, active: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, label));
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
        }
        let galley =
            ui.painter()
                .layout_no_wrap(label.to_string(), theme::medium(13.5), palette.text);
        ui.painter().galley(
            pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
            galley,
            palette.text,
        );
        if active {
            let check = Rect::from_center_size(
                pos2(rect.right() - 16.0, rect.center().y),
                vec2(14.0, 14.0),
            );
            theme::paint_icon(ui, Icon::Check, check, 14.0, palette.text);
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn kpi_block(ui: &mut egui::Ui, palette: &Palette, label: &str, value: u64) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        theme::text(ui, label, theme::regular(12.0), palette.secondary);
        theme::text(
            ui,
            util::format_compact_count(value),
            theme::bold(17.0),
            palette.text,
        );
    });
}

fn streams_chart(ui: &mut egui::Ui, palette: &Palette, report: &InsightsReport) -> Rect {
    let width = ui.available_width().max(200.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, CHART_HEIGHT + 24.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return rect;
    }
    let plot = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 24.0));
    let painter = ui.painter();

    let series = &report.series;
    let max_plays = series.iter().map(|p| p.plays).max().unwrap_or(0);
    if series.len() < 2 || max_plays == 0 {
        painter.line_segment(
            [
                pos2(plot.left(), plot.bottom()),
                pos2(plot.right(), plot.bottom()),
            ],
            Stroke::new(1.5, palette.text),
        );
    } else {
        let step = plot.width() / (series.len() - 1) as f32;
        let pts: Vec<egui::Pos2> = series
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let x = plot.left() + i as f32 * step;
                let t = p.plays as f32 / max_plays as f32;
                let y = plot.bottom() - t * (plot.height() - 16.0);
                pos2(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(
            pts.clone(),
            Stroke::new(1.5, palette.text),
        ));

        if let Some(pointer) = response.hover_pos()
            && plot.contains(pointer)
        {
            let idx = (((pointer.x - plot.left()) / step).round() as isize)
                .clamp(0, (series.len() - 1) as isize) as usize;
            let pt = pts[idx];
            let entry = &series[idx];
            painter.line_segment(
                [pos2(pt.x, plot.top()), pos2(pt.x, plot.bottom())],
                Stroke::new(1.0, palette.outline),
            );
            painter.circle_filled(pt, 4.0, palette.text);
            paint_chart_tooltip(painter, plot, pt, entry, palette);
        }
    }

    let (start_label, mid_label, end_label) = date_ticks(report);
    let label_y = plot.bottom() + 8.0;
    let font = theme::regular(11.0);
    let color = palette.secondary;
    if !start_label.is_empty() {
        painter.text(
            pos2(plot.left(), label_y),
            Align2::LEFT_TOP,
            start_label,
            font.clone(),
            color,
        );
    }
    if !mid_label.is_empty() {
        painter.text(
            pos2(plot.center().x, label_y),
            Align2::CENTER_TOP,
            mid_label,
            font.clone(),
            color,
        );
    }
    if !end_label.is_empty() {
        painter.text(
            pos2(plot.right(), label_y),
            Align2::RIGHT_TOP,
            end_label,
            font,
            color,
        );
    }
    rect
}

fn paint_chart_tooltip(
    painter: &egui::Painter,
    plot: Rect,
    pt: egui::Pos2,
    entry: &InsightPoint,
    palette: &Palette,
) {
    let text = format!(
        "{} · {} streams",
        format_short_date(&entry.date),
        entry.plays
    );
    let galley = painter.layout_no_wrap(text, theme::medium(12.0), palette.text);
    let box_size = galley.size() + vec2(16.0, 10.0);
    let x =
        (pt.x - box_size.x / 2.0).clamp(plot.left(), (plot.right() - box_size.x).max(plot.left()));
    let y = (pt.y - box_size.y - 10.0).max(plot.top());
    let tip = Rect::from_min_size(pos2(x, y), box_size);
    painter.rect_filled(tip, CornerRadius::same(8), palette.overlay);
    painter.rect_stroke(
        tip,
        CornerRadius::same(8),
        Stroke::new(1.0, palette.outline),
        egui::StrokeKind::Inside,
    );
    painter.galley(tip.min + vec2(8.0, 5.0), galley, palette.text);
}

fn date_ticks(report: &InsightsReport) -> (String, String, String) {
    if !report.series.is_empty() {
        let first = format_short_date(&report.series[0].date);
        let mid = format_short_date(&report.series[report.series.len() / 2].date);
        let last = format_short_date(&report.series[report.series.len() - 1].date);
        return (first, mid, last);
    }
    if !report.start_date.is_empty() || !report.end_date.is_empty() {
        return (
            format_short_date(&report.start_date),
            String::new(),
            format_short_date(&report.end_date),
        );
    }
    (String::new(), String::new(), String::new())
}

fn format_short_date(iso: &str) -> String {
    let parts: Vec<&str> = iso.split('-').collect();
    if parts.len() < 3 {
        return iso.to_string();
    }
    let month = match parts[1] {
        "01" => "Jan",
        "02" => "Feb",
        "03" => "Mar",
        "04" => "Apr",
        "05" => "May",
        "06" => "Jun",
        "07" => "Jul",
        "08" => "Aug",
        "09" => "Sep",
        "10" => "Oct",
        "11" => "Nov",
        "12" => "Dec",
        _ => return iso.to_string(),
    };
    let day = parts[2].trim_start_matches('0');
    format!("{month} {}", if day.is_empty() { "0" } else { day })
}
