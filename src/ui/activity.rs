//! My Activity, as TIDAL's Android app draws it: the top artists card with
//! this month's two leaders, the previous month's spotlight, and the full
//! ranking per month on its own page. Below, set apart, what Tidalfast
//! itself counted this month.

use std::borrow::Cow;
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::activity::{MonthKey, MonthReport, RankedArtist, Share, ShareShot, TOP_ARTISTS};
use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, Loadable, Page};
use crate::theme::{self, Icon, Palette};

use super::skeleton;
use super::widgets;

const CARD_RADIUS: f32 = 16.0;
const CARD_PAD: f32 = 28.0;
const CARD_HEADER: f32 = 64.0;
/// Two cards side by side from this width.
const SIDE_BY_SIDE: f32 = 880.0;
const ROW_HEIGHT: f32 = 76.0;
const ROW_PICTURE: f32 = 56.0;
/// TIDAL's trophy.
const GOLD: Color32 = Color32::from_rgb(0xf2, 0xb2, 0x2e);

// ---- text ---------------------------------------------------------------------

fn month_name(locale: Locale, month: u32) -> Cow<'static, str> {
    match month {
        1 => pgettext(locale, "month", "January"),
        2 => pgettext(locale, "month", "February"),
        3 => pgettext(locale, "month", "March"),
        4 => pgettext(locale, "month", "April"),
        5 => pgettext(locale, "month", "May"),
        6 => pgettext(locale, "month", "June"),
        7 => pgettext(locale, "month", "July"),
        8 => pgettext(locale, "month", "August"),
        9 => pgettext(locale, "month", "September"),
        10 => pgettext(locale, "month", "October"),
        11 => pgettext(locale, "month", "November"),
        _ => pgettext(locale, "month", "December"),
    }
}

/// An ISO date with the month written out, "September 27, 2011", as the
/// album Credits page's header dates the release; a date without its day
/// stays as given.
pub(crate) fn long_date(locale: Locale, iso: &str) -> String {
    let mut parts = iso.get(..10).unwrap_or(iso).split('-');
    let (Some(year), Some(month), Some(day)) = (
        parts.next(),
        parts.next().and_then(|month| month.parse::<u32>().ok()),
        parts.next().and_then(|day| day.parse::<u8>().ok()),
    ) else {
        return crate::util::format_date(locale, iso);
    };
    if !(1..=12).contains(&month) {
        return crate::util::format_date(locale, iso);
    }
    // Translators: A date. {month} is an abbreviated month name; reorder as your language writes dates.
    crate::i18n::gettext(locale, "{month} {day}, {year}")
        .replace("{day}", &day.to_string())
        .replace("{month}", &month_name(locale, month))
        .replace("{year}", year)
}

/// A past month's tab: "September ’26".
fn tab_label(locale: Locale, month: MonthKey) -> String {
    pgettext(
        locale,
        "activity tab",
        // Translators: A month tab on My Activity. {month} is the month's name, {year} the year's last two digits.
        "{month} ’{year}",
    )
    .replace("{month}", &month_name(locale, month.month))
    .replace("{year}", &format!("{:02}", month.year.rem_euclid(100)))
}

/// Puts each `{name}` of `template` in place in one pass, so a value that
/// happens to contain a placeholder stays as it is.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    'scan: while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        for (name, value) in values {
            if let Some(after) = rest
                .strip_prefix('{')
                .and_then(|tail| tail.strip_prefix(name))
                .and_then(|tail| tail.strip_prefix('}'))
            {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        out.push('{');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

pub(super) fn streams(locale: Locale, count: u64) -> String {
    let count = u32::try_from(count).unwrap_or(u32::MAX);
    // Translators: Keep {count} exactly as written. It becomes a number of times songs were played.
    ngettext(locale, "{count} stream", "{count} streams", count)
        .replace("{count}", &count.to_string())
}

fn days_left(locale: Locale, days: u32) -> String {
    // Translators: Keep {count} exactly as written. Days until this month's ranking closes; shown in capitals.
    ngettext(locale, "{count} day left", "{count} days left", days)
        .replace("{count}", &days.to_string())
}

/// The sentence under this month's two leaders.
fn current_sentence(locale: Locale, artists: &[RankedArtist]) -> String {
    match artists {
        [first, second, ..] => {
            let template = gettext(
                locale,
                // Translators: {first} and {second} are artists; {first_streams} and {second_streams} read like "84 streams".
                "{first} and {second} are currently your top streamed artists with {first_streams} and {second_streams}.",
            );
            fill(
                &template,
                &[
                    ("first_streams", &streams(locale, first.streams)),
                    ("second_streams", &streams(locale, second.streams)),
                    ("first", &first.name),
                    ("second", &second.name),
                ],
            )
        }
        [only] => {
            let template = gettext(
                locale,
                // Translators: {artist} is an artist; {streams} reads like "84 streams".
                "{artist} is currently your top streamed artist with {streams}.",
            );
            fill(
                &template,
                &[
                    ("streams", &streams(locale, only.streams)),
                    ("artist", &only.name),
                ],
            )
        }
        [] => gettext(locale, "No streams counted yet this month.").into_owned(),
    }
}

fn past_sentence(locale: Locale, artist: &RankedArtist, month: MonthKey) -> String {
    let template = gettext(
        locale,
        // Translators: {artist} is an artist, {month} a month's name, {streams} reads like "258 streams".
        "{artist} was your top artist in {month} with {streams}.",
    );
    fill(
        &template,
        &[
            ("streams", &streams(locale, artist.streams)),
            ("month", &month_name(locale, month.month)),
            ("artist", &artist.name),
        ],
    )
}

/// Letter-spaced capitals, as TIDAL's card labels.
pub(super) fn caps(ui: &egui::Ui, text: &str, size: f32, color: Color32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &text.to_uppercase(),
        0.0,
        egui::TextFormat {
            font_id: theme::semibold(size),
            color,
            extra_letter_spacing: size * 0.16,
            ..Default::default()
        },
    );
    ui.painter().layout_job(job)
}

/// Letter-spaced capitals truncated cleanly within `max_width` so KPI and
/// section labels never overflow narrow cards.
pub(super) fn caps_fit(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping::truncate_at_width(max_width.max(16.0)),
        ..Default::default()
    };
    job.append(
        &text.to_uppercase(),
        0.0,
        egui::TextFormat {
            font_id: theme::semibold(size),
            color,
            extra_letter_spacing: size * 0.16,
            ..Default::default()
        },
    );
    ui.painter().layout_job(job)
}

/// A paragraph whose first line leaves room for the trophy.
fn trophy_text(
    ui: &egui::Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
    centred: bool,
) -> Arc<egui::Galley> {
    let indent = font.size * 1.35;
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        indent,
        egui::TextFormat {
            font_id: font,
            color,
            line_height: None,
            ..Default::default()
        },
    );
    job.wrap.max_width = width.max(1.0);
    if centred {
        job.halign = egui::Align::Center;
    }
    ui.painter().layout_job(job)
}

/// Paints [`trophy_text`] with its trophy before the first line. `x` is
/// the left edge, or the centre for centred text.
fn paint_trophy_text(ui: &egui::Ui, galley: Arc<egui::Galley>, x: f32, y: f32, color: Color32) {
    let size = galley
        .job
        .sections
        .first()
        .map_or(16.0, |section| section.format.font_id.size);
    let origin = galley_origin(&galley, x, y);
    if let Some(row) = galley.rows.first() {
        let line = row.rect_without_leading_space();
        let icon = Rect::from_center_size(
            pos2(
                origin.x + line.left() - size * 0.7,
                origin.y + line.center().y,
            ),
            Vec2::splat(size * 1.1),
        );
        theme::paint_icon(ui, Icon::Trophy, icon, size * 1.05, GOLD);
    }
    ui.painter().galley(origin, galley, color);
}

/// Where to paint `galley` so it starts at `x`, or is centred on it when
/// its lines are centred.
fn galley_origin(galley: &egui::Galley, x: f32, y: f32) -> Pos2 {
    if galley.job.halign == egui::Align::Center {
        pos2(x - galley.rect.center().x, y)
    } else {
        pos2(x, y)
    }
}

// ---- painting -----------------------------------------------------------------

/// The points of a rounded rectangle, clockwise from the top left.
fn rounded_outline(rect: Rect, radius: f32) -> Vec<Pos2> {
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (rect.left_top() + vec2(radius, radius), std::f32::consts::PI),
        (
            rect.right_top() + vec2(-radius, radius),
            1.5 * std::f32::consts::PI,
        ),
        (rect.right_bottom() + vec2(-radius, -radius), 0.0),
        (
            rect.left_bottom() + vec2(radius, -radius),
            0.5 * std::f32::consts::PI,
        ),
    ];
    let mut points = Vec::with_capacity(4 * 9);
    for (centre, start) in corners {
        for step in 0..=8 {
            let angle = start + step as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            points.push(centre + radius * vec2(angle.cos(), angle.sin()));
        }
    }
    points
}

/// Fills a convex outline with a colour that varies linearly across it.
fn paint_fan(ui: &egui::Ui, outline: &[Pos2], colour: impl Fn(Pos2) -> Color32) {
    if outline.len() < 3 {
        return;
    }
    let centre = outline
        .iter()
        .fold(Vec2::ZERO, |sum, point| sum + point.to_vec2())
        / outline.len() as f32;
    let centre = centre.to_pos2();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(centre, colour(centre));
    for point in outline {
        mesh.colored_vertex(*point, colour(*point));
    }
    let count = outline.len() as u32;
    for index in 0..count {
        mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn lerp(from: Color32, to: Color32, t: f32) -> Color32 {
    crate::motion::blend(from, to, t.clamp(0.0, 1.0))
}

/// The card's own colour: TIDAL's cards are a step above the page.
fn card_base(palette: &Palette) -> Color32 {
    if palette.tidal_dark() {
        Color32::from_rgb(0x1f, 0x1f, 0x22)
    } else {
        palette.panel
    }
}

fn activity_card_radius() -> f32 {
    crate::native_theme::active().map_or(CARD_RADIUS, |nt| nt.corners.card.clamp(0.0, 255.0))
}

fn paint_card_border(ui: &egui::Ui, rect: Rect, radius: f32) {
    if let Some(stroke) = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
    {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(radius.round() as u8),
            stroke,
            egui::StrokeKind::Inside,
        );
    }
}

/// An artist's colour behind their picture, or a neutral grey.
fn artist_tint(palette: &Palette, artist: Option<&RankedArtist>) -> Color32 {
    match artist.and_then(|artist| artist.color) {
        Some(rgb) => palette.tint_from_art(rgb),
        None if palette.dark => Color32::from_rgb(0x5a, 0x5a, 0x5e),
        None => Color32::from_rgb(0xc4, 0xc4, 0xca),
    }
}

/// The top artists card's wash: plain on the left, the second artist's
/// colour on the right.
fn paint_duo_background(ui: &egui::Ui, palette: &Palette, rect: Rect, right: Color32, radius: f32) {
    let base = card_base(palette);
    let right = lerp(base, right, if palette.dark { 0.45 } else { 0.28 });
    paint_fan(ui, &rounded_outline(rect, radius), |point| {
        lerp(base, right, (point.x - rect.left()) / rect.width().max(1.0))
    });
    paint_card_border(ui, rect, radius);
}

/// The previous month's stage: a tinted wall and three beams from above.
fn paint_spotlight(ui: &egui::Ui, palette: &Palette, rect: Rect, tint: Color32, radius: f32) {
    let base = card_base(palette);
    let top = lerp(base, tint, if palette.dark { 0.8 } else { 0.45 });
    let bottom = if palette.dark {
        lerp(base, Color32::BLACK, 0.4)
    } else {
        base
    };
    paint_fan(ui, &rounded_outline(rect, radius), |point| {
        lerp(top, bottom, (point.y - rect.top()) / rect.height().max(1.0))
    });
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let beam = if palette.dark {
        Color32::from_white_alpha(34)
    } else {
        Color32::from_white_alpha(120)
    };
    let width = rect.width();
    let length = rect.height() * 0.8;
    // Top edge (from, to) as fractions of the width, and where the bottom
    // edge spreads to.
    let beams = [
        ((0.17, 0.26), (-0.12, 0.12)),
        ((0.27, 0.73), (0.18, 0.82)),
        ((0.74, 0.83), (0.88, 1.12)),
    ];
    for ((top_left, top_right), (bottom_left, bottom_right)) in beams {
        let mut mesh = egui::Mesh::default();
        let y = rect.top();
        mesh.colored_vertex(pos2(rect.left() + width * top_left, y), beam);
        mesh.colored_vertex(pos2(rect.left() + width * top_right, y), beam);
        mesh.colored_vertex(
            pos2(rect.left() + width * bottom_right, y + length),
            Color32::TRANSPARENT,
        );
        mesh.colored_vertex(
            pos2(rect.left() + width * bottom_left, y + length),
            Color32::TRANSPARENT,
        );
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// TIDAL's microphone disc for an artist without a picture.
fn paint_placeholder(ui: &egui::Ui, palette: &Palette, rect: Rect) {
    let (top, bottom) = if palette.dark {
        (
            Color32::from_rgb(0x9a, 0x9a, 0x9e),
            Color32::from_rgb(0x3a, 0x3a, 0x3e),
        )
    } else {
        (
            Color32::from_rgb(0xe4, 0xe4, 0xe8),
            Color32::from_rgb(0xb0, 0xb0, 0xb6),
        )
    };
    let radius = rect.width() / 2.0;
    let outline: Vec<Pos2> = (0..48)
        .map(|step| {
            let angle = step as f32 / 48.0 * std::f32::consts::TAU;
            rect.center() + radius * vec2(angle.cos(), angle.sin())
        })
        .collect();
    paint_fan(ui, &outline, |point| {
        lerp(top, bottom, (point.y - rect.top()) / rect.height().max(1.0))
    });
    let mic = if palette.dark {
        Color32::from_white_alpha(150)
    } else {
        Color32::from_black_alpha(90)
    };
    theme::paint_icon(ui, Icon::Mic, rect, radius * 0.5, mic);
}

/// An artist's round picture, or the microphone disc.
fn paint_artist(app: &App, ui: &egui::Ui, artist: Option<&RankedArtist>, rect: Rect, list: bool) {
    let palette = app.palette;
    let images = artist.map(|artist| {
        if list {
            &artist.thumbnail
        } else {
            &artist.picture
        }
    });
    match images.and_then(|images| pick_image(images, app.art_px(rect.width()))) {
        Some(url) => widgets::paint_cover(
            ui,
            &palette,
            Some(url),
            rect,
            rect.width() / 2.0,
            Icon::Mic,
            Some(app.backend.art()),
        ),
        None => paint_placeholder(ui, &palette, rect),
    }
}

/// Layout rectangles for this month's two leader discs, strictly contained
/// inside `area` (including the second disc's vertical stagger).
fn duo_discs(area: Rect) -> [Rect; 2] {
    let gap = (area.width() * 0.06).clamp(16.0, 40.0);
    let disc = ((area.width() - gap) / 2.0 * 0.9)
        .min((area.height().max(0.0)) / 1.15)
        .max(1.0);
    let left = area.center().x - gap / 2.0 - disc;
    [
        Rect::from_min_size(pos2(left, area.top()), Vec2::splat(disc)),
        Rect::from_min_size(
            pos2(left + disc + gap, area.top() + disc * 0.15),
            Vec2::splat(disc),
        ),
    ]
}

/// This month's two leaders, each on a column of their colour that fades
/// down; the first stands a little higher.
fn paint_duo(app: &App, ui: &egui::Ui, artists: &[RankedArtist], area: Rect) {
    let palette = app.palette;
    let discs = duo_discs(area);
    for (index, picture) in discs.into_iter().enumerate() {
        let artist = artists.get(index);
        let column = Rect::from_min_max(
            pos2(picture.left(), picture.center().y),
            pos2(picture.right(), area.bottom()),
        );
        // The microphone disc stands on grey, as TIDAL's does.
        let tint = artist_tint(&palette, artist.filter(|artist| !artist.picture.is_empty()));
        widgets::paint_vertical_gradient(
            ui,
            column,
            tint.gamma_multiply(0.85),
            Color32::TRANSPARENT,
        );
        paint_artist(app, ui, artist, picture, false);
    }
}

fn chevron(ui: &egui::Ui, palette: &Palette, centre: Pos2) {
    let fill = if palette.dark {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_black_alpha(14)
    };
    ui.painter().circle_filled(centre, 14.0, fill);
    theme::paint_icon(
        ui,
        Icon::ChevronRight,
        Rect::from_center_size(centre, Vec2::splat(16.0)),
        14.0,
        palette.text,
    );
}

fn card_header(ui: &egui::Ui, palette: &Palette, rect: Rect, icon: Icon, label: &str) {
    let y = rect.top() + CARD_HEADER / 2.0 + 4.0;
    theme::paint_icon(
        ui,
        icon,
        Rect::from_center_size(pos2(rect.left() + CARD_PAD + 10.0, y), Vec2::splat(20.0)),
        20.0,
        palette.text,
    );
    let text_left = rect.left() + CARD_PAD + 32.0;
    let chevron_x = rect.right() - CARD_PAD - 14.0;
    let max_label_w = (chevron_x - 20.0 - text_left).max(16.0);
    let text = caps_fit(ui, label, 13.0, palette.text, max_label_w);
    let height = text.size().y;
    ui.painter()
        .galley(pos2(text_left, y - height / 2.0), text, palette.text);
    chevron(ui, palette, pos2(chevron_x, y));
}

fn progress_bar(ui: &egui::Ui, palette: &Palette, rect: Rect, fraction: f32) {
    let track = if palette.dark {
        Color32::from_white_alpha(30)
    } else {
        Color32::from_black_alpha(22)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(2), track);
    let filled = Rect::from_min_size(
        rect.min,
        vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter()
        .rect_filled(filled, CornerRadius::same(2), palette.accent);
}

/// The card's hover: a faint lift, as TIDAL's pressed state.
fn card_response(ui: &mut egui::Ui, rect: Rect, id: &str) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(("activity-card", id)), Sense::click());
    let hover = crate::motion::progress(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::HOVER,
    );
    let radius = activity_card_radius();
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(radius.round() as u8),
            Color32::from_white_alpha(8).gamma_multiply(hover),
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    theme::focus_ring(ui, &response);
    response
}

// ---- My Activity --------------------------------------------------------------

/// Auto-triggers `Action::RefreshActivity` once per calendar day when the page
/// stays open past midnight (or when the current month's report has not loaded
/// yet while online and signed in), preventing permanent loading skeletons
/// after a month rollover.
fn maybe_auto_refresh(app: &mut App, ui: &egui::Ui, today: jiff::civil::Date, current: MonthKey) {
    let seen_day_id = egui::Id::new("activity-seen-day");
    let prev_day = ui
        .ctx()
        .data(|d| d.get_temp::<jiff::civil::Date>(seen_day_id));
    ui.ctx().data_mut(|d| d.insert_temp(seen_day_id, today));

    if app.offline
        || !app.is_connected()
        || !app.network_reachable
        || app.activity_fixed_day.is_some()
        || app.activity.is_refreshing()
    {
        return;
    }

    let day_rolled_over = prev_day.is_some_and(|prev| prev != today);
    let current_missing = matches!(app.activity.report(current), Loadable::NotLoaded);
    if !day_rolled_over && !current_missing {
        return;
    }

    let refreshed_day_id = egui::Id::new("activity-auto-refreshed-day");
    if ui
        .ctx()
        .data(|d| d.get_temp::<jiff::civil::Date>(refreshed_day_id))
        == Some(today)
    {
        return;
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(refreshed_day_id, today));
    app.actions.push(Action::RefreshActivity);
}

/// The My Activity page.
pub fn overview(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let today = app.activity_today();
    let current = MonthKey::of(today);
    maybe_auto_refresh(app, ui, today, current);
    ui.add_space(super::collection::HERO_TOP.min(24.0));
    let header_w = ui.available_width();
    let title_size = if header_w < 320.0 { 26.0 } else { 32.0 };
    let title = crate::bidi::layout(
        ui.painter(),
        &gettext(locale, "My Activity"),
        theme::bold(title_size),
        palette.text,
        (header_w - 48.0).max(60.0),
        1,
        Some('…'),
    );
    let title_h = title.size().y;
    let (row, _) = ui.allocate_exact_size(vec2(header_w, title_h.max(36.0) + 24.0), Sense::hover());
    ui.painter().galley(row.left_top(), title, palette.text);
    let refresh_rect = Rect::from_center_size(
        pos2(row.right() - 20.0, row.top() + title_h.max(36.0) / 2.0),
        Vec2::splat(36.0),
    );
    let refreshing = app.activity.is_refreshing();
    let mut refresh_ui = ui.new_child(egui::UiBuilder::new().max_rect(refresh_rect));
    let refresh = refresh_ui
        .add_enabled_ui(!refreshing, |ui| {
            theme::icon_button(
                ui,
                Icon::Refresh,
                18.0,
                palette.text,
                palette.secondary,
                &gettext(locale, "Refresh"),
            )
        })
        .inner;
    if refresh.clicked() {
        app.actions.push(Action::RefreshActivity);
    }

    let failed = [app.activity.report(current)]
        .into_iter()
        .chain(
            app.activity
                .previous_month(today)
                .map(|month| app.activity.report(month)),
        )
        .find_map(|report| match report {
            Loadable::Failed(error) => Some(error.clone()),
            _ => None,
        });
    if let Some(error) = failed {
        widgets::error_row(ui, app, &error, Some(Page::MyActivity));
        ui.add_space(24.0);
    }

    let width = ui.available_width();
    let side_by_side = width >= SIDE_BY_SIDE;
    let card_width = if side_by_side {
        (width - 24.0) / 2.0
    } else {
        width
    };
    let previous = app.activity.previous_month(today);
    let timeline_pending = app.activity.timeline.is_loading();
    let height = if side_by_side {
        (card_width * 0.98).clamp(500.0, 620.0)
    } else {
        0.0
    };

    if side_by_side {
        let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let left = Rect::from_min_size(row.min, vec2(card_width, height));
        let right = Rect::from_min_size(
            pos2(left.right() + 24.0, row.top()),
            vec2(card_width, height),
        );
        top_artists_card(app, ui, Some(left), card_width, today);
        match previous {
            Some(month) => previous_card(app, ui, Some(right), card_width, month),
            None if timeline_pending => skeleton::paint(ui, &palette, right, CARD_RADIUS),
            None => {}
        };
    } else {
        top_artists_card(app, ui, None, card_width, today);
        ui.add_space(24.0);
        match previous {
            Some(month) => {
                previous_card(app, ui, None, card_width, month);
            }
            None if timeline_pending => {
                skeleton::block(ui, &palette, vec2(card_width, 420.0), CARD_RADIUS);
            }
            None => {}
        }
    }

    // ⚡ UPDATED ONCE A DAY
    ui.add_space(36.0);
    let label = caps(
        ui,
        &gettext(locale, "Updated once a day"),
        12.0,
        palette.secondary,
    );
    let (row, _) = ui.allocate_exact_size(vec2(width, label.size().y), Sense::hover());
    let total = label.size().x + 22.0;
    let left = row.center().x - total / 2.0;
    theme::paint_icon(
        ui,
        Icon::Zap,
        Rect::from_center_size(pos2(left + 7.0, row.center().y), Vec2::splat(14.0)),
        13.0,
        palette.secondary,
    );
    ui.painter()
        .galley(pos2(left + 22.0, row.top()), label, palette.secondary);
    ui.add_space(36.0);

    supports_artists(ui, &palette, locale, width);
    ui.add_space(48.0);
    local_section(app, ui, width);
}

/// The top artists card; `rect` is given when it sits beside the other.
fn top_artists_card(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: Option<Rect>,
    width: f32,
    today: jiff::civil::Date,
) {
    let palette = app.palette;
    let locale = app.locale;
    let current = MonthKey::of(today);
    let Loadable::Loaded(report) = app.activity.report(current) else {
        match rect {
            Some(rect) => skeleton::paint(ui, &palette, rect, CARD_RADIUS),
            None => {
                skeleton::block(ui, &palette, vec2(width, 480.0), CARD_RADIUS);
            }
        }
        return;
    };
    let inner = width - 2.0 * CARD_PAD;
    let sentence = trophy_text(
        ui,
        &current_sentence(locale, &report.artists),
        theme::bold(18.0),
        palette.text,
        inner,
        false,
    );
    let footer = 72.0;
    let duo_height = (inner * 0.45).clamp(170.0, 250.0) * 1.15;
    let natural = CARD_HEADER + 16.0 + duo_height + 20.0 + sentence.size().y + 24.0 + footer;
    let rect = rect.unwrap_or_else(|| {
        ui.allocate_exact_size(vec2(width, natural), Sense::hover())
            .0
    });
    let response = card_response(ui, rect, "top");
    let second = report.artists.get(1).or(report.artists.first());
    paint_duo_background(
        ui,
        &palette,
        rect,
        artist_tint(&palette, second),
        activity_card_radius(),
    );
    card_header(
        ui,
        &palette,
        rect,
        Icon::Mic,
        &gettext(locale, "Your Top Artists"),
    );

    // The text and the footer keep to the bottom; the pictures take the rest.
    let footer_rect = Rect::from_min_max(pos2(rect.left(), rect.bottom() - footer), rect.max);
    let text_top = footer_rect.top() - 24.0 - sentence.size().y;
    let duo_top = rect.top() + CARD_HEADER + 16.0;
    let duo_bottom = (text_top - 20.0).max(duo_top + 64.0);
    let duo = Rect::from_min_max(
        pos2(rect.left() + CARD_PAD, duo_top),
        pos2(rect.right() - CARD_PAD, duo_bottom),
    );
    {
        let clip = ui.painter().clip_rect();
        let mut painter_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        painter_ui.set_clip_rect(rect.intersect(clip));
        paint_duo(app, &painter_ui, &report.artists, duo);
    }
    paint_trophy_text(ui, sentence, rect.left() + CARD_PAD, text_top, palette.text);
    let line = if palette.dark {
        Color32::from_white_alpha(18)
    } else {
        Color32::from_black_alpha(14)
    };
    ui.painter()
        .hline(rect.x_range(), footer_rect.top(), Stroke::new(1.0, line));
    let (computed_left, fraction) = crate::activity::month_progress(today);
    let left_days = report.days_left.unwrap_or(computed_left);
    let label = caps(ui, &days_left(locale, left_days), 12.0, palette.secondary);
    let y = footer_rect.center().y;
    let label_width = label.size().x;
    ui.painter().galley(
        pos2(rect.left() + CARD_PAD, y - label.size().y / 2.0),
        label,
        palette.secondary,
    );
    let bar_left = rect.left() + CARD_PAD + label_width + 24.0;
    if bar_left < rect.right() - CARD_PAD - 40.0 {
        progress_bar(
            ui,
            &palette,
            Rect::from_min_max(
                pos2(bar_left, y - 2.0),
                pos2(rect.right() - CARD_PAD, y + 2.0),
            ),
            fraction,
        );
    }
    if response.clicked() {
        app.actions.push(Action::SelectActivityMonth(None));
        app.actions.push(Action::Open(Page::TopArtists));
    }
}

/// The previous month's card: its most played artist in the spotlight.
fn previous_card(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: Option<Rect>,
    width: f32,
    month: MonthKey,
) {
    let palette = app.palette;
    let locale = app.locale;
    let Loadable::Loaded(report) = app.activity.report(month) else {
        match rect {
            Some(rect) => skeleton::paint(ui, &palette, rect, CARD_RADIUS),
            None => {
                skeleton::block(ui, &palette, vec2(width, 480.0), CARD_RADIUS);
            }
        }
        return;
    };
    let Some(top) = report.artists.first() else {
        let rect =
            rect.unwrap_or_else(|| ui.allocate_exact_size(vec2(width, 320.0), Sense::hover()).0);
        let radius = activity_card_radius();
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(radius.round() as u8),
            card_base(&palette),
        );
        paint_card_border(ui, rect, radius);
        card_header(
            ui,
            &palette,
            rect,
            Icon::Calendar,
            &gettext(locale, "Previous Month"),
        );
        let msg = ui.painter().layout(
            gettext(locale, "No streams counted in this month.").into_owned(),
            theme::semibold(16.0),
            palette.secondary,
            (width - 2.0 * CARD_PAD).max(40.0),
        );
        ui.painter().galley(
            pos2(
                rect.center().x - msg.size().x / 2.0,
                rect.center().y - msg.size().y / 2.0 + 12.0,
            ),
            msg,
            palette.secondary,
        );
        return;
    };
    let inner = width - 2.0 * CARD_PAD;
    let sentence = trophy_text(
        ui,
        &past_sentence(locale, top, month),
        theme::semibold(18.0),
        palette.text,
        inner,
        false,
    );
    let disc = (width * 0.42).clamp(140.0, 240.0);
    let natural = CARD_HEADER + 24.0 + disc + 80.0 + sentence.size().y + CARD_PAD;
    let rect = rect.unwrap_or_else(|| {
        ui.allocate_exact_size(vec2(width, natural), Sense::hover())
            .0
    });
    let response = card_response(ui, rect, "previous");
    let card_r = activity_card_radius();
    paint_spotlight(ui, &palette, rect, artist_tint(&palette, Some(top)), card_r);
    paint_card_border(ui, rect, card_r);
    card_header(
        ui,
        &palette,
        rect,
        Icon::Calendar,
        &gettext(locale, "Previous Month"),
    );
    let text_top = rect.bottom() - CARD_PAD - sentence.size().y;
    let room = (text_top - 24.0) - (rect.top() + CARD_HEADER);
    let disc = disc.min(room - 24.0).max(64.0);
    let picture = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + CARD_HEADER + room / 2.0 - 8.0),
        Vec2::splat(disc),
    );
    paint_artist(app, ui, Some(top), picture, false);
    paint_trophy_text(ui, sentence, rect.left() + CARD_PAD, text_top, palette.text);
    if response.clicked() {
        app.actions.push(Action::SelectActivityMonth(Some(month)));
        app.actions.push(Action::Open(Page::TopArtists));
    }
}

/// TIDAL's closing note: three cyan bars and a word on TIDAL RISING.
fn supports_artists(ui: &mut egui::Ui, palette: &Palette, locale: Locale, width: f32) {
    let centred = |text: &str, font: egui::FontId, color: Color32, wrap: f32| {
        let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, wrap);
        job.halign = egui::Align::Center;
        ui.painter().layout_job(job)
    };
    let body = centred(
        &gettext(
            locale,
            "Your subscription helps fund TIDAL RISING, a program designed to support emerging talent.",
        ),
        theme::semibold(16.0),
        palette.secondary,
        (width - 64.0).min(560.0),
    );
    let title = centred(
        &gettext(locale, "Your listening supports artists"),
        theme::bold(24.0),
        palette.text,
        width - 64.0,
    );
    let height = 56.0 + 48.0 + 20.0 + title.size().y + 14.0 + body.size().y + 56.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let fill = if super::plugin_dom::page_see_through() {
        if palette.dark {
            Color32::from_white_alpha(18)
        } else {
            Color32::from_white_alpha(135)
        }
    } else if palette.tidal_dark() {
        Color32::from_rgb(0x16, 0x16, 0x19)
    } else {
        palette.panel
    };
    let radius = activity_card_radius();
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius.round() as u8), fill);
    paint_card_border(ui, rect, radius);
    // The bars: short, tall, middling.
    let centre_x = rect.center().x;
    let bottom = rect.top() + 56.0 + 48.0;
    for (offset, length) in [(-24.0, 26.0), (0.0, 48.0), (24.0, 34.0)] {
        ui.painter().line_segment(
            [
                pos2(centre_x + offset, bottom - length),
                pos2(centre_x + offset, bottom),
            ],
            Stroke::new(5.0, palette.accent),
        );
    }
    let mut y = bottom + 20.0;
    let title_height = title.size().y;
    ui.painter()
        .galley(galley_origin(&title, centre_x, y), title, palette.text);
    y += title_height + 14.0;
    ui.painter()
        .galley(galley_origin(&body, centre_x, y), body, palette.secondary);
}

// ---- Listening in Tidalfast ----------------------------------------------------

/// What Tidalfast itself counted locally, kept apart from TIDAL's numbers.
fn local_section(app: &mut App, ui: &mut egui::Ui, width: f32) {
    super::activity_local::show(app, ui, width);
}

// ---- Your Top Artists ----------------------------------------------------------

/// The Top Artists page: month tabs, the month's hero, and its ranking.
pub fn top_artists(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let today = app.activity_today();
    let current = MonthKey::of(today);
    maybe_auto_refresh(app, ui, today, current);
    let width = ui.available_width();
    ui.add_space(24.0);

    // Title, Refresh, and Share.
    let (row, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
    let title_size = if width < 320.0 { 24.0 } else { 32.0 };
    let title = crate::bidi::layout(
        ui.painter(),
        &gettext(locale, "Your Top Artists"),
        theme::bold(title_size),
        palette.text,
        (width - 96.0).max(60.0),
        1,
        Some('…'),
    );
    let title_height = title.size().y;
    ui.painter().galley(
        pos2(row.left(), row.center().y - title_height / 2.0),
        title,
        palette.text,
    );
    let refresh_rect =
        Rect::from_center_size(pos2(row.right() - 64.0, row.center().y), Vec2::splat(40.0));
    let refreshing = app.activity.is_refreshing();
    let mut refresh_ui = ui.new_child(egui::UiBuilder::new().max_rect(refresh_rect));
    let refresh = refresh_ui
        .add_enabled_ui(!refreshing, |ui| {
            theme::icon_button(
                ui,
                Icon::Refresh,
                18.0,
                palette.text,
                palette.secondary,
                &gettext(locale, "Refresh"),
            )
        })
        .inner;
    if refresh.clicked() {
        app.actions.push(Action::RefreshActivity);
    }
    let share_rect =
        Rect::from_center_size(pos2(row.right() - 20.0, row.center().y), Vec2::splat(40.0));
    let mut share_ui = ui.new_child(egui::UiBuilder::new().max_rect(share_rect));
    let share = theme::icon_button(
        &mut share_ui,
        Icon::ShareNodes,
        20.0,
        palette.text,
        palette.secondary,
        &gettext(locale, "Share"),
    );
    if share.clicked() {
        app.actions.push(Action::ShareActivity);
    }
    ui.add_space(16.0);

    // The month tabs: wheel, trackpad swipe, mouse drag, middle-click autoscroll,
    // horizontal scrollbar thumb, and edge `<`/`>` arrows all scroll when many
    // months overflow the row.
    let past = app.activity.past_months(today);
    let selected = app.activity.selected;
    let tab_top = ui.cursor().top();
    let target_id = ui.id().with("activity-tabs-target");
    let mut selected_tab_x: Option<(f32, f32)> = None;
    let mut tabs_origin_x: f32 = 0.0;
    let output = ui
        .push_id("activity-tabs", |ui| {
            ui.style_mut().always_scroll_the_only_direction = true;
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut area = egui::ScrollArea::horizontal()
                .id_salt("activity-month-tabs")
                .max_width(width)
                .auto_shrink([false, true])
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
            if let Some(target) = ui.ctx().data_mut(|data| data.remove_temp::<f32>(target_id)) {
                area = area.horizontal_scroll_offset(target);
            }
            crate::autoscroll::show(ui, area, egui::Vec2b::new(true, false), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                tabs_origin_x = ui.min_rect().left();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let mut tabs = vec![(
                        None,
                        pgettext(locale, "activity tab", "This Month").into_owned(),
                    )];
                    tabs.extend(
                        past.iter()
                            .map(|month| (Some(*month), tab_label(locale, *month))),
                    );
                    for (month, label) in tabs {
                        let response = tab(ui, &palette, &label, month == selected);
                        if response.clicked() && month != selected {
                            app.actions.push(Action::SelectActivityMonth(month));
                        }
                        if month == selected {
                            selected_tab_x = Some((response.rect.left(), response.rect.right()));
                        }
                    }
                });
                // Dedicated strip below the tab underline for the floating
                // horizontal scrollbar thumb so it never covers tab labels.
                ui.add_space(8.0);
            })
        })
        .inner;
    let viewport_w = output.inner_rect.width().max(1.0);
    let tab_row = Rect::from_min_size(
        pos2(output.inner_rect.left(), tab_top),
        vec2(viewport_w, 44.0),
    );
    let max_offset = (output.content_size.x - viewport_w).max(0.0);
    // Bring any newly selected month tab (including "This Month" when jumping
    // back from a scrolled-right past month) into view horizontally without
    // touching the outer vertical page scroll area.
    let seen_id = ui.id().with("seen-selected");
    let seen = ui.data(|data| data.get_temp::<Option<MonthKey>>(seen_id));
    if seen != Some(selected)
        && let Some((tab_left, tab_right)) = selected_tab_x
    {
        ui.data_mut(|data| data.insert_temp(seen_id, selected));
        let rel_left = (tab_left - tabs_origin_x).max(0.0);
        let rel_right = (tab_right - tabs_origin_x).max(rel_left);
        let cur = output.state.offset.x;
        let next = if rel_left < cur {
            Some(rel_left.clamp(0.0, max_offset))
        } else if rel_right > cur + viewport_w {
            Some((rel_right - viewport_w).clamp(0.0, max_offset))
        } else {
            None
        };
        if let Some(target) = next {
            ui.ctx()
                .data_mut(|data| data.insert_temp(target_id, target));
            ui.ctx().request_repaint();
        }
    }
    if let Some(target) = widgets::horizontal_scroll_arrows(
        ui,
        &palette,
        &gettext(locale, "Previous"),
        &gettext(locale, "Next"),
        "activity-month-tabs",
        tab_row,
        output.state.offset.x,
        max_offset,
        64.0,
    ) {
        ui.ctx()
            .data_mut(|data| data.insert_temp(target_id, target));
        ui.ctx().request_repaint();
    }
    // Draw the hairline flush beneath the 44 pt tab underline (above the 8 pt
    // scrollbar strip) so the selected tab underline never floats above a gap.
    ui.painter().hline(
        ui.max_rect().x_range(),
        tab_row.bottom(),
        Stroke::new(1.0, palette.outline),
    );
    ui.add_space(16.0);

    let month = selected.unwrap_or(current);
    match app.activity.report(month) {
        Loadable::Loaded(_) => {}
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(Page::TopArtists));
            return;
        }
        _ => {
            skeleton::loading(ui, ("activity", month.year, month.month));
            skeleton::block(ui, &palette, vec2(width, 440.0), CARD_RADIUS);
            ui.add_space(24.0);
            skeleton::list_rows(ui, &palette, 6, ROW_HEIGHT, ROW_PICTURE, true);
            return;
        }
    }
    skeleton::fade_in(ui, ("activity", month.year, month.month));

    let mut pending_actions: Vec<Action> = Vec::new();
    let mut open_menu: Option<OpenArtistMenu> = None;
    let hero = {
        let Loadable::Loaded(report) = app.activity.report(month) else {
            return;
        };
        if report.artists.is_empty() {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(locale, "No streams counted yet this month."),
                &gettext(locale, "Updated once a day"),
            );
            return;
        }
        let hero = if selected.is_none() {
            current_hero(app, ui, report, width, today, &mut pending_actions)
        } else {
            past_hero_into(app, ui, report, width, &mut pending_actions)
        };
        ui.add_space(20.0);

        let max_streams = report
            .artists
            .iter()
            .take(TOP_ARTISTS)
            .map(|artist| artist.streams)
            .max()
            .unwrap_or(1)
            .max(1);

        for (index, artist) in report.artists.iter().take(TOP_ARTISTS).enumerate() {
            if let Some(menu) = ranked_row_into(
                app,
                ui,
                index + 1,
                artist,
                width,
                max_streams,
                &mut pending_actions,
            ) {
                open_menu = Some(menu);
            }
        }

        // TIDAL's note under the list.
        ui.add_space(24.0);
        let default_note = gettext(
            locale,
            "We do our best to calculate your listening activity.",
        );
        let (text, url): (&str, &str) = match &report.disclaimer {
            Some((text, url)) => (text.as_str(), url.as_str()),
            None => (default_note.as_ref(), ""),
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                egui::RichText::new(text)
                    .font(theme::regular(14.0))
                    .color(palette.secondary),
            );
            if !url.is_empty() {
                let link = ui.add(
                    egui::Label::new(
                        egui::RichText::new(gettext(locale, "Learn more"))
                            .font(theme::semibold(14.0))
                            .color(palette.text),
                    )
                    .sense(Sense::click()),
                );
                if link.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if link.clicked() {
                    pending_actions.push(Action::OpenUrl(url.to_string()));
                }
            }
        });
        hero
    };
    app.actions.extend(pending_actions);
    share_capture(app, ui, hero);
    if let Some(menu) = open_menu {
        show_artist_menu(app, menu);
    }
}

/// A month tab: the chosen one bright and underlined.
fn tab(ui: &mut egui::Ui, palette: &Palette, label: &str, selected: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        theme::semibold(16.0),
        Color32::PLACEHOLDER,
    );
    let size = vec2(galley.size().x + 32.0, 44.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label)
    });
    let chosen = crate::motion::progress(
        ui.ctx(),
        response.id.with("selected"),
        selected,
        crate::motion::tidal::TAB,
    );
    let hover = crate::motion::progress(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::HOVER,
    );
    let rest = lerp(palette.secondary, palette.text, hover * 0.5);
    let colour = lerp(rest, palette.text, chosen);
    ui.painter().galley(
        pos2(
            rect.left() + 16.0,
            rect.center().y - galley.size().y / 2.0 - 2.0,
        ),
        galley,
        colour,
    );
    if chosen > 0.0 {
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.right_bottom());
        ui.painter().rect_filled(
            line,
            CornerRadius::ZERO,
            palette.text.gamma_multiply(chosen),
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    theme::focus_ring(ui, &response);
    response
}

/// Whether the hero leaves out its Share pill: while its picture is taken.
fn capturing(app: &App) -> bool {
    app.activity.share != Share::Idle
}

/// TIDAL's Share pill. Hidden while the picture is taken.
fn share_pill_into(app: &App, ui: &mut egui::Ui, centre: Pos2, actions: &mut Vec<Action>) -> Rect {
    let palette = app.palette;
    let share_label = gettext(app.locale, "Share");
    let label = caps(ui, &share_label, 13.0, palette.text);
    let size = vec2(label.size().x + 72.0, 48.0);
    let rect = Rect::from_center_size(centre, size);
    if capturing(app) {
        return rect;
    }
    let response = ui.interact(rect, ui.id().with("activity-share"), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            share_label.as_ref(),
        )
    });
    let hover = crate::motion::progress(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::PILL,
    );
    let rest = if palette.dark {
        Color32::from_white_alpha(22)
    } else {
        Color32::from_black_alpha(14)
    };
    let fill = lerp(rest, rest.gamma_multiply(1.8), hover);
    ui.painter().rect_filled(rect, CornerRadius::same(24), fill);
    theme::paint_icon(
        ui,
        Icon::ShareNodes,
        Rect::from_center_size(pos2(rect.left() + 32.0, rect.center().y), Vec2::splat(18.0)),
        18.0,
        palette.text,
    );
    let label_height = label.size().y;
    ui.painter().galley(
        pos2(rect.left() + 52.0, rect.center().y - label_height / 2.0),
        label,
        palette.text,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    theme::focus_ring(ui, &response);
    if response.clicked() {
        actions.push(Action::ShareActivity);
    }
    rect
}

#[cfg(test)]
fn share_pill(app: &mut App, ui: &mut egui::Ui, centre: Pos2) -> Rect {
    let mut pending = Vec::new();
    let rect = share_pill_into(app, ui, centre, &mut pending);
    app.actions.extend(pending);
    rect
}

/// This month's hero: the two leaders, their names, how far the month has
/// run, and Share.
fn current_hero(
    app: &App,
    ui: &mut egui::Ui,
    report: &MonthReport,
    width: f32,
    today: jiff::civil::Date,
    actions: &mut Vec<Action>,
) -> Rect {
    let palette = app.palette;
    let locale = app.locale;
    let text_width = (width - 2.0 * CARD_PAD).min(640.0);
    let names = match report.artists.as_slice() {
        [first, second, ..] => fill(
            // Translators: Two artists' names, as in "Bonobo and Khruangbin".
            &gettext(locale, "{first} and {second}"),
            &[("first", &first.name), ("second", &second.name)],
        ),
        [only] => only.name.clone(),
        [] => String::new(),
    };
    let names = ui
        .painter()
        .layout(names, theme::bold(30.0), palette.text, text_width);
    let sentence = trophy_text(
        ui,
        &current_sentence(locale, &report.artists),
        theme::semibold(16.0),
        palette.secondary,
        text_width,
        true,
    );
    let duo_height = (width * 0.24).clamp(180.0, 260.0) * 1.15;
    let height = 40.0
        + duo_height
        + 16.0
        + names.size().y
        + 12.0
        + sentence.size().y
        + 28.0
        + 4.0
        + 24.0
        + 16.0
        + 32.0
        + 48.0
        + 32.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let second = report.artists.get(1).or(report.artists.first());
    paint_duo_background(
        ui,
        &palette,
        rect,
        artist_tint(&palette, second),
        activity_card_radius(),
    );
    let duo = Rect::from_min_size(
        pos2(rect.left() + CARD_PAD, rect.top() + 40.0),
        vec2(width - 2.0 * CARD_PAD, duo_height),
    );
    paint_duo(app, ui, &report.artists, duo);
    if !capturing(app) {
        for (index, picture) in duo_discs(duo).into_iter().enumerate() {
            if let Some(artist) = report.artists.get(index)
                && !artist.id.is_empty()
            {
                let hit = ui.interact(
                    picture,
                    ui.id().with(("hero-duo-artist", &artist.id)),
                    Sense::click(),
                );
                if hit.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if hit.clicked() {
                    actions.push(Action::Open(Page::Artist(artist.id.clone())));
                }
            }
        }
    }
    let mut y = duo.bottom() + 16.0;
    let names_height = names.size().y;
    let names_width = names.size().x;
    ui.painter().galley(
        pos2(rect.center().x - names_width / 2.0, y),
        names,
        palette.text,
    );
    y += names_height + 12.0;
    let sentence_height = sentence.size().y;
    paint_trophy_text(ui, sentence, rect.center().x, y, palette.secondary);
    y += sentence_height + 28.0;
    let (computed_left, fraction) = crate::activity::month_progress(today);
    let bar_width = (width * 0.45).min(420.0);
    progress_bar(
        ui,
        &palette,
        Rect::from_center_size(pos2(rect.center().x, y + 2.0), vec2(bar_width, 4.0)),
        fraction,
    );
    y += 4.0 + 24.0;
    let label = caps(
        ui,
        &days_left(locale, report.days_left.unwrap_or(computed_left)),
        12.0,
        palette.secondary,
    );
    let label_width = label.size().x;
    ui.painter().galley(
        pos2(rect.center().x - label_width / 2.0, y),
        label,
        palette.secondary,
    );
    y += 16.0 + 32.0;
    share_pill_into(app, ui, pos2(rect.center().x, y + 24.0), actions);
    rect
}

/// A past month's hero: its most played artist in the spotlight.
fn past_hero_into(
    app: &App,
    ui: &mut egui::Ui,
    report: &MonthReport,
    width: f32,
    actions: &mut Vec<Action>,
) -> Rect {
    let palette = app.palette;
    let locale = app.locale;
    let Some(top) = report.artists.first() else {
        return Rect::NOTHING;
    };
    let pad = CARD_PAD.min((width * 0.1).max(16.0));
    let inner_w = (width - 2.0 * pad).max(40.0);
    let stacked = inner_w < 320.0;
    let disc = (width * 0.36).clamp(96.0, 280.0).min(inner_w.max(72.0));
    let height = 48.0 + disc + 72.0 + 96.0 + if stacked { 56.0 } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let card_r = activity_card_radius();
    paint_spotlight(ui, &palette, rect, artist_tint(&palette, Some(top)), card_r);
    paint_card_border(ui, rect, card_r);
    let picture = Rect::from_min_size(
        pos2(rect.center().x - disc / 2.0, rect.top() + 48.0),
        Vec2::splat(disc),
    );
    paint_artist(app, ui, Some(top), picture, false);
    if !capturing(app) && !top.id.is_empty() {
        let hit = ui.interact(
            picture,
            ui.id().with(("hero-past-artist", &top.id)),
            Sense::click(),
        );
        if hit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if hit.clicked() {
            actions.push(Action::Open(Page::Artist(top.id.clone())));
        }
    }
    let name_max_w = if stacked {
        inner_w
    } else {
        (inner_w - 170.0).max(80.0)
    };
    let label = caps_fit(
        ui,
        &gettext(locale, "Your most streamed artist"),
        12.0,
        palette.secondary,
        name_max_w,
    );
    let bottom = rect.bottom() - pad;
    let name_bottom = if stacked { bottom - 56.0 } else { bottom };
    let name = crate::bidi::layout(
        ui.painter(),
        &top.name,
        theme::bold(if stacked { 24.0 } else { 30.0 }),
        palette.text,
        name_max_w,
        1,
        Some('…'),
    );
    let name_height = name.size().y;
    ui.painter().galley(
        pos2(rect.left() + pad, name_bottom - name_height),
        name,
        palette.text,
    );
    let label_height = label.size().y;
    ui.painter().galley(
        pos2(
            rect.left() + pad,
            name_bottom - name_height - 10.0 - label_height,
        ),
        label,
        palette.secondary,
    );
    let pill_centre = if stacked {
        pos2(rect.center().x, bottom - 22.0)
    } else {
        pos2(rect.right() - pad - 70.0, bottom - name_height / 2.0 - 10.0)
    };
    share_pill_into(app, ui, pill_centre, actions);
    rect
}

#[cfg(test)]
fn past_hero(app: &mut App, ui: &mut egui::Ui, report: &MonthReport, width: f32) -> Rect {
    let mut pending = Vec::new();
    let rect = past_hero_into(app, ui, report, width, &mut pending);
    app.actions.extend(pending);
    rect
}

/// Takes the hero's picture for Share: the frame that leaves out the pill
/// asks for the window's picture, and its arrival copies the hero.
fn share_capture(app: &mut App, ui: &mut egui::Ui, hero: Rect) {
    let now = ui.input(|input| input.time);
    match app.activity.share {
        Share::Idle => {}
        Share::Requested { since } => {
            let visible = ui.clip_rect();
            if !visible.contains_rect(hero) && now - since < 1.0 {
                ui.scroll_to_rect_animation(
                    hero,
                    Some(egui::Align::TOP),
                    egui::style::ScrollAnimation::none(),
                );
                ui.ctx().request_repaint();
                return;
            }
            let rect = hero.intersect(visible);
            app.activity.share = Share::Capturing {
                rect,
                pixels_per_point: ui.ctx().pixels_per_point(),
                since: now,
            };
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                    ShareShot,
                )));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
        Share::Capturing { since, .. } => {
            let shot = ui.input(|input| {
                input.raw.events.iter().find_map(|event| match event {
                    egui::Event::Screenshot {
                        user_data, image, ..
                    } if user_data
                        .data
                        .as_ref()
                        .is_some_and(|data| data.downcast_ref::<ShareShot>().is_some()) =>
                    {
                        Some(image.clone())
                    }
                    _ => None,
                })
            });
            if let Some(image) = shot {
                app.actions.push(Action::ActivityShot(image));
            } else if now - since > 3.0 {
                app.activity.share = Share::Idle;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    }
}

struct OpenArtistMenu {
    id: egui::Id,
    response: egui::Response,
    uri: String,
    name: String,
    image: Option<String>,
}

fn show_artist_menu(app: &mut App, menu: OpenArtistMenu) {
    let palette = app.palette;
    let locale = app.locale;
    egui::Popup::context_menu(&menu.response)
        .id(menu.id)
        .frame(super::widgets::menu_frame(&palette))
        .show(|ui| {
            let head = super::menus::MenuHead {
                image: menu.image,
                title: menu.name.clone(),
                subtitle: crate::i18n::pgettext(locale, "menu head", "Artist").into_owned(),
                artists: Vec::new(),
                round: true,
            };
            super::menus::context_menu_with_head(ui, app, &menu.uri, &menu.name, None, Some(head));
        });
}

/// One artist of the ranking: rank, round picture with hover play button,
/// name, stream count, and bar relative to the #1 artist.
fn ranked_row_into(
    app: &App,
    ui: &mut egui::Ui,
    rank: usize,
    artist: &RankedArtist,
    width: f32,
    max_streams: u64,
    actions: &mut Vec<Action>,
) -> Option<OpenArtistMenu> {
    let palette = app.palette;
    let locale = app.locale;
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let hover = crate::motion::progress(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::HOVER,
    );
    if hover > 0.0 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(8),
            palette.surface_hover.gamma_multiply(hover),
        );
    }
    let y = rect.center().y;
    ui.painter().text(
        pos2(rect.left() + 28.0, y),
        Align2::CENTER_CENTER,
        rank.to_string(),
        theme::semibold(15.0),
        palette.text,
    );
    let picture = Rect::from_center_size(
        pos2(rect.left() + 64.0 + ROW_PICTURE / 2.0, y),
        Vec2::splat(ROW_PICTURE),
    );
    paint_artist(app, ui, Some(artist), picture, true);
    let mut play_clicked = false;
    if !artist.id.is_empty() {
        let play_hit = ui.interact(
            picture,
            ui.id().with(("activity-artist-play", &artist.id, rank)),
            Sense::click(),
        );
        if play_hit.hovered() || response.hovered() {
            ui.painter().circle_filled(
                picture.center(),
                ROW_PICTURE / 2.0,
                Color32::from_black_alpha(150),
            );
            theme::paint_icon(
                ui,
                Icon::PlayFilled,
                picture,
                20.0,
                if play_hit.hovered() {
                    palette.accent
                } else {
                    Color32::WHITE
                },
            );
        }
        if play_hit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if play_hit.clicked() {
            play_clicked = true;
            actions.push(Action::PlayContext {
                uri: artist.uri(),
                offset_uri: None,
                offset_index: None,
            });
        }
    }

    let bar_w = if width >= 500.0 { 120.0 } else { 0.0 };
    let right_reserved = if bar_w > 0.0 { bar_w + 24.0 } else { 16.0 };
    if bar_w > 0.0 {
        let frac = (artist.streams as f32 / max_streams.max(1) as f32).clamp(0.0, 1.0);
        let bar_right = rect.right() - 12.0;
        let bar_rect =
            Rect::from_min_max(pos2(bar_right - bar_w, y - 2.5), pos2(bar_right, y + 2.5));
        let track = if palette.dark {
            Color32::from_white_alpha(20)
        } else {
            Color32::from_black_alpha(16)
        };
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(3), track);
        let fill_color = artist
            .color
            .map(|rgb| palette.tint_from_art(rgb))
            .unwrap_or(palette.accent);
        ui.painter().rect_filled(
            Rect::from_min_size(bar_rect.min, vec2(bar_w * frac, bar_rect.height())),
            CornerRadius::same(3),
            fill_color,
        );
    }

    let left = picture.right() + 20.0;
    let name = crate::bidi::layout(
        ui.painter(),
        &artist.name,
        theme::bold(17.0),
        palette.text,
        (rect.right() - left - right_reserved).max(40.0),
        1,
        Some('…'),
    );
    let stream_text = streams(locale, artist.streams);
    let count = caps(ui, &stream_text, 12.0, palette.secondary);
    let name_height = name.size().y;
    ui.painter()
        .galley(pos2(left, y - name_height - 1.0), name, palette.text);
    ui.painter()
        .galley(pos2(left, y + 5.0), count, palette.secondary);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            format!("{rank}. {}, {stream_text}", artist.name),
        )
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    theme::focus_ring(ui, &response);
    if response.clicked() && !play_clicked && !artist.id.is_empty() {
        actions.push(Action::Open(Page::Artist(artist.id.clone())));
    }
    if !artist.id.is_empty() {
        let menu_id = ui.make_persistent_id(("activity-artist-menu", &artist.id));
        if response.secondary_clicked() || egui::Popup::is_id_open(ui.ctx(), menu_id) {
            let uri = format!("tidal:artist:{}", artist.id);
            let image = pick_image(&artist.thumbnail, app.art_px(38.0)).map(str::to_string);
            return Some(OpenArtistMenu {
                id: menu_id,
                response,
                uri,
                name: artist.name.clone(),
                image,
            });
        }
    }
    None
}

#[cfg(test)]
fn ranked_row(
    app: &mut App,
    ui: &mut egui::Ui,
    rank: usize,
    artist: &RankedArtist,
    width: f32,
    max_streams: u64,
) {
    let mut pending = Vec::new();
    let open_menu = ranked_row_into(app, ui, rank, artist, width, max_streams, &mut pending);
    app.actions.extend(pending);
    if let Some(menu) = open_menu {
        show_artist_menu(app, menu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(name: &str, streams: u64) -> RankedArtist {
        RankedArtist {
            name: name.into(),
            streams,
            ..RankedArtist::default()
        }
    }

    #[test]
    fn sentences_read_as_tidal_writes_them() {
        let locale = Locale::English;
        assert_eq!(
            current_sentence(locale, &[artist("A", 84), artist("B", 69)]),
            "A and B are currently your top streamed artists with 84 streams and 69 streams."
        );
        assert_eq!(
            current_sentence(locale, &[artist("A", 1)]),
            "A is currently your top streamed artist with 1 stream."
        );
        assert_eq!(
            past_sentence(locale, &artist("E", 258), MonthKey::new(2026, 9).unwrap()),
            "E was your top artist in September with 258 streams."
        );
        assert_eq!(
            tab_label(locale, MonthKey::new(2026, 9).unwrap()),
            "September ’26"
        );
        assert_eq!(days_left(locale, 17), "17 days left");
    }

    #[test]
    fn a_name_with_a_placeholder_is_not_substituted_twice() {
        let text = current_sentence(Locale::English, &[artist("{second}", 2), artist("B", 1)]);
        assert!(text.starts_with("{second} and B"), "{text}");
    }

    #[test]
    fn activity_controls_expose_accessible_labels_and_local_row_cursor() {
        let root = crate::paths::unique_test_dir("activity-a11y");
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
        let ranked = RankedArtist {
            id: "1".into(),
            name: "Daft Punk".into(),
            streams: 42,
            ..RankedArtist::default()
        };
        app.activity.local = Loadable::Loaded(Arc::new(crate::play_stats::StatsReport {
            totals: crate::play_stats::Totals {
                listens: 9,
                streams: 9,
                listened_ms: 300_000,
                ..Default::default()
            },
            top_tracks_by_plays: vec![crate::play_stats::TopEntry {
                uri: "tidal:track:10".into(),
                name: "One More Time".into(),
                subtitle: "Daft Punk".into(),
                plays: 9,
                listened_ms: 300_000,
                ..Default::default()
            }],
            ..Default::default()
        }));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                share_pill(&mut app, ui, pos2(120.0, 40.0));
                ui.add_space(60.0);
                ranked_row(&mut app, ui, 1, &ranked, 600.0, 42);
                local_section(&mut app, ui, 600.0);
            },
        );
        out.textures_delta.clear();
        let update = out
            .platform_output
            .accesskit_update
            .expect("accesskit update");
        let labels: Vec<String> = update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label().map(str::to_string))
            .collect();
        assert!(
            labels.iter().any(|l| l == "Share"),
            "share_pill must expose accessible Share label: {labels:?}"
        );
        assert!(
            labels
                .iter()
                .any(|l| l.contains("Daft Punk") && l.contains("42")),
            "ranked_row must expose accessible artist label: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l == "One More Time, Daft Punk"),
            "local_section row must expose accessible track label: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l == "Import"),
            "local_section must expose Import button: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l == "Export"),
            "local_section must expose Export button: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l == "Clear"),
            "local_section must expose Clear button: {labels:?}"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn top_artists_month_tabs_scroll_by_arrows_drag_and_wheel() {
        use egui::accesskit::Role;
        let root = crate::paths::unique_test_dir("activity-month-scroll");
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
        let today = jiff::civil::date(2026, 12, 24);
        let mut past = Vec::new();
        let mut m = MonthKey::of(today);
        for _ in 0..24 {
            m = m.previous();
            past.push(m);
        }
        let report = MonthReport {
            artists: vec![artist("Daft Punk", 42)],
            ..MonthReport::default()
        };
        app.activity.fill(
            Some("user"),
            today,
            past,
            vec![(MonthKey::of(today), report)],
            Default::default(),
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let size = vec2(620.0, 560.0);
        let mut run = |events: Vec<egui::Event>| -> (egui::accesskit::TreeUpdate, f32) {
            let mut outer_offset = 0.0_f32;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let area = egui::ScrollArea::vertical()
                        .id_salt(("page", Page::TopArtists.encode()))
                        .auto_shrink([false, false]);
                    let page =
                        crate::autoscroll::show(ui, area, egui::Vec2b::new(false, true), |ui| {
                            widgets::page_column(ui, |ui| {
                                top_artists(&mut app, ui);
                                ui.allocate_space(vec2(100.0, 1200.0));
                            });
                        });
                    outer_offset = page.state.offset.y;
                },
            );
            out.textures_delta.clear();
            (
                out.platform_output
                    .accesskit_update
                    .expect("accesskit update"),
                outer_offset,
            )
        };
        let find_btn = |tree: &egui::accesskit::TreeUpdate, label: &str| -> Option<Rect> {
            tree.nodes.iter().find_map(|(_, node)| {
                (node.role() == Role::Button && node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
                    .map(|b| {
                        Rect::from_min_max(
                            pos2(b.x0 as f32, b.y0 as f32),
                            pos2(b.x1 as f32, b.y1 as f32),
                        )
                    })
            })
        };
        run(vec![]);
        let (initial, _) = run(vec![]);
        let this_month_start = find_btn(&initial, "This Month").expect("This Month tab");
        let next_btn = find_btn(&initial, "Next").expect("overflowing months show Next arrow");
        assert!(
            find_btn(&initial, "Previous").is_none(),
            "Previous arrow hidden at offset 0"
        );

        // 1. Clicking Next arrow pages the strip forward without scrolling the outer page.
        let p = next_btn.center();
        run(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        run(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (after_next, outer_offset) = run(vec![]);
        let this_month_after_next = find_btn(&after_next, "This Month").expect("This Month tab");
        assert!(
            this_month_after_next.left() < this_month_start.left() - 100.0,
            "clicking Next must scroll month tabs forward ({} vs {})",
            this_month_after_next.left(),
            this_month_start.left()
        );
        assert_eq!(outer_offset, 0.0, "outer page must not scroll");
        let prev_btn =
            find_btn(&after_next, "Previous").expect("Previous arrow appears after scrolling");

        // 2. Clicking Previous arrow scrolls back to the start.
        let pp = prev_btn.center();
        run(vec![
            egui::Event::PointerMoved(pp),
            egui::Event::PointerButton {
                pos: pp,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        run(vec![
            egui::Event::PointerMoved(pp),
            egui::Event::PointerButton {
                pos: pp,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (after_prev, _) = run(vec![]);
        let this_month_after_prev = find_btn(&after_prev, "This Month").expect("This Month tab");
        assert!(
            (this_month_after_prev.left() - this_month_start.left()).abs() < 2.0,
            "clicking Previous must return to start ({} vs {})",
            this_month_after_prev.left(),
            this_month_start.left()
        );

        // 3. Mouse wheel (Line units as Windows mice emit) over the strip moves
        // it sideways without scrolling the outer page.
        let mid = pos2(size.x * 0.5, this_month_start.center().y);
        run(vec![
            egui::Event::PointerMoved(mid),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, -3.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (after_wheel, outer_offset) = run(vec![]);
        let this_month_after_wheel = find_btn(&after_wheel, "This Month").expect("This Month tab");
        assert!(
            this_month_after_wheel.left() < this_month_start.left() - 20.0,
            "wheel must scroll month tabs horizontally ({} vs {})",
            this_month_after_wheel.left(),
            this_month_start.left()
        );
        assert_eq!(
            outer_offset, 0.0,
            "wheel over month strip must not scroll page"
        );

        // 4. Mouse click-and-drag across the strip scrolls it further sideways.
        let y = this_month_start.center().y;
        run(vec![
            egui::Event::PointerMoved(pos2(420.0, y)),
            egui::Event::PointerButton {
                pos: pos2(420.0, y),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for step in 1..=5 {
            run(vec![egui::Event::PointerMoved(pos2(
                420.0 - step as f32 * 40.0,
                y,
            ))]);
        }
        run(vec![
            egui::Event::PointerMoved(pos2(220.0, y)),
            egui::Event::PointerButton {
                pos: pos2(220.0, y),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let (after_drag, _) = run(vec![]);
        let this_month_after_drag = find_btn(&after_drag, "This Month").expect("This Month tab");
        assert!(
            this_month_after_drag.left() < this_month_after_wheel.left() - 60.0,
            "mouse drag must scroll month tabs ({} vs {})",
            this_month_after_drag.left(),
            this_month_after_wheel.left()
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_history_button_opens_confirmation_modal_and_cancel_preserves_data() {
        use egui::accesskit::Role;
        let root = crate::paths::unique_test_dir("activity-clear-confirm");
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
        app.activity.local = Loadable::Loaded(Arc::new(crate::play_stats::StatsReport {
            total_records: 5,
            totals: crate::play_stats::Totals {
                listens: 5,
                streams: 5,
                listened_ms: 180_000,
                ..Default::default()
            },
            ..Default::default()
        }));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let size = vec2(760.0, 560.0);
        let find_btn = |tree: &egui::accesskit::TreeUpdate, label: &str| -> Option<Rect> {
            tree.nodes.iter().find_map(|(_, node)| {
                (node.role() == Role::Button && node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
                    .map(|b| {
                        Rect::from_min_max(
                            pos2(b.x0 as f32, b.y0 as f32),
                            pos2(b.x1 as f32, b.y1 as f32),
                        )
                    })
            })
        };
        let click = |p: Pos2| {
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };

        // Frame 1: locate Clear button on My Activity's local section.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        let clear_rect = find_btn(&tree, "Clear").expect("Clear button");

        // Click Clear -> MUST open ConfirmClearActivityStats dialog, NEVER clear directly.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: click(clear_rect.center()),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::ShowDialog(crate::model::Dialog::ConfirmClearActivityStats)
            )),
            "clicking Clear must open confirmation dialog: {:?}",
            app.actions
        );
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::ClearActivityStats)),
            "clicking Clear must never immediately wipe history"
        );
        app.actions.clear();

        // Render confirmation modal (settle layout/appear animation) and click Cancel.
        app.dialog = Some(crate::model::Dialog::ConfirmClearActivityStats);
        let dialog_frame =
            |app: &mut App, time: f64, events: Vec<egui::Event>| -> egui::accesskit::TreeUpdate {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| crate::ui::dialogs::show(app, ui.ctx()),
                );
                out.textures_delta.clear();
                out.platform_output
                    .accesskit_update
                    .expect("dialog accesskit update")
            };
        dialog_frame(&mut app, 0.5, vec![]);
        dialog_frame(&mut app, 1.0, vec![]);
        let tree = dialog_frame(&mut app, 1.5, vec![]);
        let cancel_rect = find_btn(&tree, "Cancel").expect("Cancel button in modal");
        let modal_clear_rect = find_btn(&tree, "Clear").expect("Clear confirm button in modal");

        // Cancel closes without clearing.
        let cp = cancel_rect.center();
        dialog_frame(
            &mut app,
            1.6,
            vec![
                egui::Event::PointerMoved(cp),
                egui::Event::PointerButton {
                    pos: cp,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        dialog_frame(
            &mut app,
            1.65,
            vec![
                egui::Event::PointerMoved(cp),
                egui::Event::PointerButton {
                    pos: cp,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            app.actions.iter().any(|a| matches!(a, Action::CloseDialog)),
            "Cancel must close dialog: {:?}",
            app.actions
        );
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::ClearActivityStats)),
            "Cancel must never clear history"
        );
        app.actions.clear();

        // Confirming Clear inside modal emits Action::ClearActivityStats.
        let mp = modal_clear_rect.center();
        dialog_frame(
            &mut app,
            1.7,
            vec![
                egui::Event::PointerMoved(mp),
                egui::Event::PointerButton {
                    pos: mp,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        dialog_frame(
            &mut app,
            1.75,
            vec![
                egui::Event::PointerMoved(mp),
                egui::Event::PointerButton {
                    pos: mp,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::ClearActivityStats)),
            "confirming Clear in modal must emit ClearActivityStats: {:?}",
            app.actions
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn previous_card_click_on_artist_disc_opens_top_artists_and_local_controls_emit_actions() {
        use egui::accesskit::Role;
        let root = crate::paths::unique_test_dir("activity-ux-fixes");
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
        let today = jiff::civil::date(2026, 12, 24);
        let nov = MonthKey::new(2026, 11).unwrap();
        app.activity.fill(
            Some("user"),
            today,
            vec![nov],
            vec![(
                nov,
                MonthReport {
                    artists: vec![RankedArtist {
                        id: "artist-42".into(),
                        name: "Daft Punk".into(),
                        streams: 120,
                        ..RankedArtist::default()
                    }],
                    ..MonthReport::default()
                },
            )],
            crate::play_stats::StatsReport {
                total_records: 4,
                totals: crate::play_stats::Totals {
                    listens: 4,
                    streams: 4,
                    listened_ms: 400_000,
                    ..Default::default()
                },
                top_tracks_by_plays: vec![crate::play_stats::TopEntry {
                    uri: "tidal:track:1".into(),
                    name: "Song A".into(),
                    subtitle: "Artist A".into(),
                    plays: 4,
                    listened_ms: 400_000,
                    ..Default::default()
                }],
                recent: vec![
                    crate::play_stats::ListenRecord {
                        start_ms: 3_000,
                        listened_ms: 100_000,
                        track_id: String::new(),
                        track_name: "Unknown ID".into(),
                        ..Default::default()
                    },
                    crate::play_stats::ListenRecord {
                        start_ms: 2_000,
                        listened_ms: 100_000,
                        track_id: "10".into(),
                        track_name: "Repeated".into(),
                        ..Default::default()
                    },
                    crate::play_stats::ListenRecord {
                        start_ms: 1_000,
                        listened_ms: 100_000,
                        track_id: "10".into(),
                        track_name: "Repeated".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let size = vec2(520.0, 720.0);

        // 1. Clicking dead center of previous_card (where the artist disc sits)
        // must open TopArtists for November, not jump to Page::Artist.
        let card_rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, 500.0));
        let click = |p: Pos2| {
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| previous_card(&mut app, ui, Some(card_rect), card_rect.width(), nov),
        );
        out.textures_delta.clear();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: click(card_rect.center()),
                ..Default::default()
            },
            |ui| previous_card(&mut app, ui, Some(card_rect), card_rect.width(), nov),
        );
        out.textures_delta.clear();
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::SelectActivityMonth(Some(m)) if *m == nov))
                && app
                    .actions
                    .iter()
                    .any(|a| matches!(a, Action::Open(Page::TopArtists))),
            "clicking previous_card center must open TopArtists for that month: {:?}",
            app.actions
        );
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::Open(Page::Artist(_)))),
            "previous_card must not hijack click to Page::Artist: {:?}",
            app.actions
        );
        app.actions.clear();

        // 2. Local section narrow layout (480px in German) stacks header cleanly
        // with zero button overlap, and clicking Time/Recent emits Actions
        // instead of mutating state mid-frame.
        app.locale = Locale::German;
        let find_btn = |tree: &egui::accesskit::TreeUpdate, label: &str| -> Option<Rect> {
            tree.nodes.iter().find_map(|(_, node)| {
                (node.role() == Role::Button && node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
                    .map(|b| {
                        Rect::from_min_max(
                            pos2(b.x0 as f32, b.y0 as f32),
                            pos2(b.x1 as f32, b.y1 as f32),
                        )
                    })
            })
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 480.0),
        );
        out.textures_delta.clear();
        let de_tree = out.platform_output.accesskit_update.unwrap();
        let imp_rect = find_btn(
            &de_tree,
            &pgettext(Locale::German, "activity history", "Import"),
        )
        .expect("German Import button");
        let exp_rect = find_btn(
            &de_tree,
            &pgettext(Locale::German, "activity history", "Export"),
        )
        .expect("German Export button");
        let clr_rect = find_btn(
            &de_tree,
            &pgettext(Locale::German, "activity history", "Clear"),
        )
        .expect("German Clear button");
        assert!(
            !imp_rect.intersects(exp_rect) && !exp_rect.intersects(clr_rect),
            "action buttons must not overlap at 480px in German"
        );
        assert!(
            imp_rect.left() >= 0.0 && clr_rect.right() <= 490.0,
            "action buttons must stay within 480px width"
        );

        // Switch back to English and verify Time sort + Recent tab emit Actions.
        app.locale = Locale::English;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760.0, 720.0))),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let en_tree = out.platform_output.accesskit_update.unwrap();
        let time_rect = find_btn(&en_tree, "Time").expect("Time sort pill");
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760.0, 720.0))),
                events: click(time_rect.center()),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::SetActivityLocalSort(crate::activity::LocalSort::Time)
            )),
            "clicking Time must emit SetActivityLocalSort action: {:?}",
            app.actions
        );
        assert_eq!(
            app.activity.local_sort,
            crate::activity::LocalSort::Streams,
            "UI must not mutate local_sort mid-frame"
        );
        app.actions.clear();

        // 3. Clicking the first valid repeated track in Recent (index 1 after an
        // empty-track_id row at index 0) must play index 0 of play_uris, not 1.
        app.activity.local_tab = crate::activity::LocalTab::Recent;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760.0, 720.0))),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let rec_tree = out.platform_output.accesskit_update.unwrap();
        let first_repeated = rec_tree
            .nodes
            .iter()
            .filter_map(|(_, node)| {
                (node.role() == Role::Button && node.label() == Some("Repeated"))
                    .then(|| node.bounds())
                    .flatten()
                    .map(|b| {
                        Rect::from_min_max(
                            pos2(b.x0 as f32, b.y0 as f32),
                            pos2(b.x1 as f32, b.y1 as f32),
                        )
                    })
            })
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("first Repeated row");
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760.0, 720.0))),
                events: click(first_repeated.center()),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::PlayUris { uris, index }
                    if uris == &["tidal:track:10", "tidal:track:10"] && *index == 0
            )),
            "clicking first repeated row after empty track_id must play index 0: {:?}",
            app.actions
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn activity_overview_heading_and_narrow_local_layout_never_overlap() {
        let root = crate::paths::unique_test_dir("activity-layout");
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
        let today = jiff::civil::date(2026, 10, 14);
        let current = MonthKey::of(today);
        let prev = MonthKey::new(2026, 9).unwrap();
        let ranked = RankedArtist {
            id: "1".into(),
            name: "Bonobo".into(),
            streams: 84,
            ..RankedArtist::default()
        };
        app.activity_fixed_day = Some(today);
        app.activity.fill(
            Some("demo"),
            today,
            vec![prev],
            vec![
                (
                    current,
                    MonthReport {
                        artists: vec![ranked.clone()],
                        days_left: Some(17),
                        ..Default::default()
                    },
                ),
                (
                    prev,
                    MonthReport {
                        artists: vec![ranked],
                        ..Default::default()
                    },
                ),
            ],
            crate::play_stats::StatsReport {
                total_records: 10,
                totals: crate::play_stats::Totals {
                    listens: 10,
                    streams: 10,
                    listened_ms: 52_000_000,
                    ..Default::default()
                },
                active_days: 12,
                current_streak_days: 6,
                longest_streak_days: 9,
                unique_tracks: 94,
                top_tracks_by_plays: vec![crate::play_stats::TopEntry {
                    uri: "tidal:track:10".into(),
                    name: "Very Long Track Title That Must Not Collide".into(),
                    subtitle: "Bonobo".into(),
                    plays: 40,
                    listened_ms: 8_400_000,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);

        // 1. Wide overview: "My Activity" heading must sit strictly above "YOUR TOP ARTISTS".
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1020.0, 900.0))),
                ..Default::default()
            },
            |ui| overview(&mut app, ui),
        );
        out.textures_delta.clear();
        let mut heading_bottom: Option<f32> = None;
        let mut card_label_top: Option<f32> = None;
        fn walk_text(shape: &egui::Shape, f: &mut impl FnMut(&str, Rect)) {
            match shape {
                egui::Shape::Text(t) => f(t.galley.text(), t.visual_bounding_rect()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        walk_text(s, f);
                    }
                }
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk_text(&cs.shape, &mut |text, rect| {
                if text == "My Activity" {
                    heading_bottom = Some(rect.bottom());
                } else if text == "YOUR TOP ARTISTS" {
                    card_label_top = Some(rect.top());
                }
            });
        }
        let h_bot = heading_bottom.expect("My Activity heading painted");
        let c_top = card_label_top.expect("YOUR TOP ARTISTS painted");
        assert!(
            h_bot + 12.0 < c_top,
            "My Activity heading ({h_bot}) must not be overlapped by top card ({c_top})"
        );

        // 2. Narrow local section (220px): all painted text stays within horizontal bounds.
        let narrow_w = 220.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(narrow_w, 900.0))),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, narrow_w),
        );
        out.textures_delta.clear();
        for cs in &out.shapes {
            walk_text(&cs.shape, &mut |text, rect| {
                assert!(
                    rect.right() <= narrow_w + 4.0,
                    "narrow local text {text:?} overflowed right edge: {} > {narrow_w}",
                    rect.right()
                );
            });
        }

        // 3. Narrow Top Artists (220px): heading must stay left of Refresh icon (right - 84).
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(narrow_w, 600.0))),
                ..Default::default()
            },
            |ui| top_artists(&mut app, ui),
        );
        out.textures_delta.clear();
        for cs in &out.shapes {
            walk_text(&cs.shape, &mut |text, rect| {
                if text.starts_with("Your Top") {
                    assert!(
                        rect.right() <= narrow_w - 82.0,
                        "narrow Top Artists heading {text:?} collided with buttons: right={}",
                        rect.right()
                    );
                }
            });
        }

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn duo_discs_stay_within_area_and_top_artists_opens_at_scroll_top() {
        for (w, h) in [(320.0, 200.0), (500.0, 260.0), (1100.0, 299.0)] {
            let area = Rect::from_min_size(pos2(28.0, 40.0), vec2(w, h));
            let [first, second] = duo_discs(area);
            assert!(
                first.top() >= area.top() - 0.5 && first.bottom() <= area.bottom() + 0.5,
                "first disc {first:?} exceeded area {area:?}"
            );
            assert!(
                second.top() >= area.top() - 0.5 && second.bottom() <= area.bottom() + 0.5,
                "second disc {second:?} exceeded area {area:?}"
            );
        }

        let root = crate::paths::unique_test_dir("top-artists-scroll-zero");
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
        let today = jiff::civil::date(2026, 10, 14);
        let current = MonthKey::of(today);
        let prev = MonthKey::new(2026, 9).unwrap();
        let ranked = RankedArtist {
            id: "1".into(),
            name: "Bonobo".into(),
            streams: 84,
            ..RankedArtist::default()
        };
        app.activity_fixed_day = Some(today);
        app.activity.fill(
            Some("demo"),
            today,
            vec![prev],
            vec![(
                current,
                MonthReport {
                    artists: vec![ranked],
                    days_left: Some(17),
                    ..Default::default()
                },
            )],
            crate::play_stats::StatsReport::default(),
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut page_scroll_y = 0.0_f32;
        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 720.0))),
                    ..Default::default()
                },
                |ui| {
                    let area = egui::ScrollArea::vertical()
                        .id_salt(("page", Page::TopArtists.encode()))
                        .auto_shrink([false, false]);
                    let scroll = area.show(ui, |ui| {
                        widgets::page_column(ui, |ui| top_artists(&mut app, ui));
                    });
                    page_scroll_y = scroll.state.offset.y;
                },
            );
            out.textures_delta.clear();
        }
        assert!(
            page_scroll_y.abs() < 0.5,
            "opening TopArtists must keep vertical scroll at top, got {page_scroll_y}"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn narrow_past_hero_keeps_text_and_share_pill_inside_card_bounds() {
        let root =
            std::env::temp_dir().join(format!("tidalfast-narrow-past-hero-{}", std::process::id()));
        let mut app = App::new(
            &fastframe_shell::Waker::default(),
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
        let report = MonthReport {
            artists: vec![RankedArtist {
                id: "1".into(),
                name: "Khruangbin".into(),
                streams: 258,
                ..RankedArtist::default()
            }],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut hero_rect = Rect::NOTHING;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                hero_rect = past_hero(&mut app, ui, &report, 220.0);
            },
        );
        out.textures_delta.clear();
        let mut name_rect = None;
        let mut share_rect = None;
        for clipped in &out.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                let bounds = t.visual_bounding_rect();
                assert!(
                    bounds.left() >= hero_rect.left() - 1.0
                        && bounds.right() <= hero_rect.right() + 1.0,
                    "past_hero text {:?} ({bounds:?}) overflowed card {hero_rect:?}",
                    t.galley.text()
                );
                if t.galley.text().contains("Khruangbin") {
                    name_rect = Some(bounds);
                } else if t.galley.text().eq_ignore_ascii_case("SHARE") {
                    share_rect = Some(bounds);
                }
            }
        }
        let name = name_rect.expect("artist name painted inside narrow past_hero");
        let share = share_rect.expect("SHARE label painted inside narrow past_hero");
        assert!(
            name.bottom() <= share.top(),
            "narrow past_hero must stack SHARE ({share:?}) below artist name ({name:?})"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn midnight_rollover_auto_refreshes_once_when_online() {
        let root = crate::paths::unique_test_dir("activity-midnight-rollover");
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
        app.offline = false;
        app.network_reachable = true;
        app.auth = crate::backend::AuthStatus::Connected {
            username: "listener".into(),
        };
        app.activity_fixed_day = None;

        // 1. Direct midnight rollover Oct 31 -> Nov 1 emits RefreshActivity once.
        let oct = MonthKey::new(2026, 10).unwrap();
        let nov = MonthKey::new(2026, 11).unwrap();
        app.activity.fill(
            Some("user"),
            jiff::civil::date(2026, 10, 31),
            vec![],
            vec![(oct, MonthReport::default())],
            Default::default(),
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            maybe_auto_refresh(&mut app, ui, jiff::civil::date(2026, 10, 31), oct);
        });
        out.textures_delta.clear();
        assert!(
            app.actions.is_empty(),
            "already-loaded current month must not auto-refresh: {:?}",
            app.actions
        );

        let mut out = ctx.run_ui(Default::default(), |ui| {
            maybe_auto_refresh(&mut app, ui, jiff::civil::date(2026, 11, 1), nov);
        });
        out.textures_delta.clear();
        assert_eq!(
            app.actions
                .iter()
                .filter(|a| matches!(a, Action::RefreshActivity))
                .count(),
            1,
            "crossing into a new month must emit RefreshActivity once"
        );
        app.actions.clear();

        // Next frame on the same day must not re-fire RefreshActivity.
        let mut out = ctx.run_ui(Default::default(), |ui| {
            maybe_auto_refresh(&mut app, ui, jiff::civil::date(2026, 11, 1), nov);
        });
        out.textures_delta.clear();
        assert!(
            app.actions.is_empty(),
            "auto-refresh must be guarded to once per day: {:?}",
            app.actions
        );

        // 2. Full overview() and top_artists() trigger once when current month is NotLoaded,
        // and stay silent when offline or fixed-day.
        let today = app.activity_today();
        let prev_month = MonthKey::of(today).previous();
        app.activity.fill(
            Some("user"),
            today,
            vec![prev_month],
            vec![(prev_month, MonthReport::default())],
            Default::default(),
        );
        let size = vec2(900.0, 640.0);

        let ctx_overview = egui::Context::default();
        theme::install(&ctx_overview);
        let mut out = ctx_overview.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| overview(&mut app, ui),
        );
        out.textures_delta.clear();
        assert_eq!(
            app.actions
                .iter()
                .filter(|a| matches!(a, Action::RefreshActivity))
                .count(),
            1,
            "overview() must auto-refresh missing current month"
        );
        app.actions.clear();
        let mut out = ctx_overview.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| overview(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::RefreshActivity)),
            "overview() must not spam RefreshActivity every frame"
        );

        let ctx_top = egui::Context::default();
        theme::install(&ctx_top);
        let mut out = ctx_top.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| top_artists(&mut app, ui),
        );
        out.textures_delta.clear();
        assert_eq!(
            app.actions
                .iter()
                .filter(|a| matches!(a, Action::RefreshActivity))
                .count(),
            1,
            "top_artists() must auto-refresh missing current month"
        );
        app.actions.clear();

        // Offline must never auto-refresh.
        app.offline = true;
        let ctx_offline = egui::Context::default();
        theme::install(&ctx_offline);
        let mut out = ctx_offline.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| overview(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::RefreshActivity)),
            "offline mode must not emit RefreshActivity"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_activity_video_playback_and_full_track_context_menus() {
        use egui::accesskit::Role;
        let root = crate::paths::unique_test_dir("activity-video-and-menus");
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
        app.activity.local = Loadable::Loaded(Arc::new(crate::play_stats::StatsReport {
            total_records: 2,
            totals: crate::play_stats::Totals {
                listens: 2,
                streams: 2,
                listened_ms: 400_000,
                ..Default::default()
            },
            top_tracks_by_plays: vec![crate::play_stats::TopEntry {
                uri: "tidal:track:1001".into(),
                name: "Aerodynamic".into(),
                subtitle: "Daft Punk".into(),
                plays: 3,
                listened_ms: 210_000,
                album_uri: "tidal:album:2002".into(),
                album_name: "Discovery".into(),
                artists: vec![("3003".into(), "Daft Punk".into())],
                duration_ms: 207_000,
                ..Default::default()
            }],
            recent: vec![crate::play_stats::ListenRecord {
                start_ms: 1_791_763_260_000,
                listened_ms: 190_000,
                duration_ms: 200_000,
                completed: true,
                track_id: "9009".into(),
                track_name: "Robot Rock Video".into(),
                artists: vec![("3003".into(), "Daft Punk".into())],
                video: true,
                ..Default::default()
            }],
            ..Default::default()
        }));

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let size = vec2(760.0, 1200.0);
        let find_btn = |tree: &egui::accesskit::TreeUpdate, label: &str| -> Option<Rect> {
            tree.nodes.iter().find_map(|(_, node)| {
                (node.role() == Role::Button && node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
                    .map(|b| {
                        Rect::from_min_max(
                            pos2(b.x0 as f32, b.y0 as f32),
                            pos2(b.x1 as f32, b.y1 as f32),
                        )
                    })
            })
        };
        let collect_text = |shapes: &[egui::epaint::ClippedShape]| -> Vec<String> {
            fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    egui::Shape::Vec(v) => {
                        for s in v {
                            walk(s, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for cs in shapes {
                walk(&cs.shape, &mut out);
            }
            out
        };

        // 1. Right-clicking a Tracks row opens full menus::item_menu (Play next, Add to queue, Go to album, Go to artist).
        app.activity.local_tab = crate::activity::LocalTab::Tracks;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        let track_rect = find_btn(&tree, "Aerodynamic, Daft Punk").expect("Tracks row");
        let p = track_rect.center();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let menu_texts = collect_text(&out.shapes);
        for expected in [
            "Play next",
            "Add to queue",
            "Go to album",
            "Credits",
            "Go to artist",
        ] {
            assert!(
                menu_texts.iter().any(|t| t == expected),
                "Tracks context menu must include {expected:?}: {menu_texts:?}"
            );
        }

        // 2. Clicking a music video row in Recent emits tidal:video:9009 (not tidal:track:9009),
        // and right-clicking opens full item_menu (Play next, Add to queue, Go to artist).
        app.activity.local_tab = crate::activity::LocalTab::Recent;
        let ctx_recent = egui::Context::default();
        ctx_recent.enable_accesskit();
        theme::install(&ctx_recent);
        let mut out = ctx_recent.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.unwrap();
        let vid_rect = find_btn(&tree, "Robot Rock Video, Daft Punk").expect("Recent video row");
        let vp = vid_rect.center();
        let mut out = ctx_recent.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(vp),
                    egui::Event::PointerButton {
                        pos: vp,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: vp,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::PlayUris { uris, index }
                    if uris == &["tidal:video:9009"] && *index == 0
            )),
            "clicking music video in Recent must play tidal:video: URI: {:?}",
            app.actions
        );

        let mut out = ctx_recent.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(vp),
                    egui::Event::PointerButton {
                        pos: vp,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let mut out = ctx_recent.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(vp),
                    egui::Event::PointerButton {
                        pos: vp,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let mut out = ctx_recent.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| local_section(&mut app, ui, 700.0),
        );
        out.textures_delta.clear();
        let vid_menu_texts = collect_text(&out.shapes);
        for expected in ["Play next", "Add to queue", "Go to artist"] {
            assert!(
                vid_menu_texts.iter().any(|t| t == expected),
                "Recent video context menu must include {expected:?}: {vid_menu_texts:?}"
            );
        }
        for unexpected in ["Credits", "Go to album", "Go to track radio"] {
            assert!(
                !vid_menu_texts.iter().any(|t| t == unexpected),
                "Recent video context menu must omit track-only {unexpected:?}: {vid_menu_texts:?}"
            );
        }

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
