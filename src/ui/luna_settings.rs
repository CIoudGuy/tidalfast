//! The controls of a Luna plugin's settings panel in `@luna/ui`'s look:
//! palette-derived dark/light surfaces, uniform right-aligned controls,
//! intermediate-typing-safe number steppers with step support, dynamic-width
//! selects, inline links, loading spinners, and alert/swatch helpers.

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, Sense, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

use crate::luna::settings::{SettingsLink, SettingsMeta};
use crate::theme::{self, Palette};

/// MUI's font stack, as TIDAL resolves it (no Roboto is shipped).
pub const MUI_FONT: &str = "Roboto, Helvetica, Arial, sans-serif";

/// TidaLuna's root font size: `1rem`.
const REM: f32 = 14.0;

/// Palette-derived MUI control colors honoring Dark/Light polarity and active
/// `NativeTheme` corners with crisp contrast on both dark and light themes.
#[derive(Clone, Copy)]
pub(crate) struct Mui {
    pub text: Color32,
    pub secondary: Color32,
    pub subtitle: Color32,
    pub border: Color32,
    pub select_fill: Color32,
    pub arrow: Color32,
    pub track_off: Color32,
    pub thumb_off: Color32,
    pub thumb_on: Color32,
    pub button: Color32,
    pub button_hover: Color32,
    pub button_text: Color32,
    pub paper: Color32,
    pub box_fill: Color32,
    pub hover_wash: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub radius: f32,
    pub box_radius: u8,
}

impl Mui {
    pub fn new(palette: &Palette) -> Self {
        let native = crate::native_theme::active();
        let radius = native
            .as_deref()
            .map_or(4.0, |nt| nt.corners.button.clamp(0.0, 8.0));
        let box_radius = native
            .as_deref()
            .map_or(8, |nt| nt.corners.card.clamp(0.0, 16.0).round() as u8);
        let ui_acc = super::plugins::ui_accent(palette);
        let ui_on_acc = super::plugins::on_ui_accent(palette);
        if palette.dark {
            let border = if crate::native_theme::relative_luminance(palette.outline) > 0.04 {
                palette.outline
            } else {
                Color32::from_white_alpha(56)
            };
            let box_fill = if palette.themed {
                palette.panel.lerp_to_gamma(palette.window, 0.35)
            } else {
                Color32::from_black_alpha(51)
            };
            Mui {
                text: palette.text,
                secondary: palette.secondary,
                subtitle: palette.secondary,
                border,
                select_fill: palette.surface,
                arrow: palette.secondary,
                track_off: palette.text.gamma_multiply(0.28),
                thumb_off: palette.text,
                thumb_on: ui_on_acc,
                button: palette.text,
                button_hover: palette.text.gamma_multiply(0.84),
                button_text: palette.window,
                paper: palette.overlay,
                box_fill,
                hover_wash: Color32::from_white_alpha(20),
                accent: ui_acc,
                danger: palette.danger,
                warning: palette.warning,
                radius,
                box_radius,
            }
        } else {
            let border = if crate::native_theme::relative_luminance(palette.outline) < 0.85 {
                palette.outline
            } else {
                Color32::from_black_alpha(64)
            };
            Mui {
                text: palette.text,
                secondary: palette.secondary,
                subtitle: palette.secondary,
                border,
                select_fill: palette.surface,
                arrow: palette.secondary,
                track_off: Color32::from_black_alpha(84),
                thumb_off: Color32::WHITE,
                thumb_on: ui_on_acc,
                button: palette.text,
                button_hover: palette.secondary,
                button_text: palette.window,
                paper: palette.overlay,
                box_fill: Color32::from_black_alpha(10),
                hover_wash: Color32::from_black_alpha(14),
                accent: ui_acc,
                danger: palette.danger,
                warning: palette.warning,
                radius,
                box_radius,
            }
        }
    }
}

thread_local! {
    static FONT_WANTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether MUI's font was asked for: it is loaded only then.
pub(crate) fn font_wanted() -> bool {
    FONT_WANTED.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_font_wanted_for_tests() {
    FONT_WANTED.with(|flag| flag.set(false));
}

/// MUI's font at `size` pixels: the first installed family of
/// [`MUI_FONT`] once loaded and in egui's fonts in `ctx`, the app's face
/// until then. It locks `ctx`: never call it inside `ui.fonts_mut`.
pub(crate) fn font(ctx: &egui::Context, size: f32) -> FontId {
    FONT_WANTED.with(|flag| flag.set(true));
    match super::plugin_dom::element_font_id(MUI_FONT)
        .and_then(|id| super::plugin_dom::font_by_id(ctx, id, 400))
    {
        Some(family) => FontId::new(size, family),
        None => theme::regular(size),
    }
}

fn name_is(meta: &SettingsMeta, names: &[&str]) -> bool {
    meta.mui.as_deref().is_some_and(|n| names.contains(&n))
}

/// `LunaSettings`: its stack sits in a clean inset box honoring `mui.box_radius`.
pub(crate) fn is_settings_box(meta: &SettingsMeta) -> bool {
    name_is(meta, &["LunaSettings"])
}

pub(crate) fn settings_box(ui: &mut Ui, mui: &Mui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    let pad_x: i8 = if ui.available_width() < 420.0 { 12 } else { 16 };
    let stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, mui.border.gamma_multiply(0.45)));
    egui::Frame::new()
        .fill(mui.box_fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(mui.box_radius))
        .inner_margin(egui::Margin {
            left: pad_x,
            right: pad_x,
            top: 12,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
}

/// A `LunaTitle`: the title in `h8` over its description in `subtitle2`.
pub(crate) fn title_block(ui: &mut Ui, mui: &Mui, title: &str, desc: &str, width: f32) {
    let lines = title_lines(ui, mui, title, desc, width);
    let height = lines.iter().map(|(g, gap)| g.size().y + gap).sum::<f32>();
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    response.widget_info(|| {
        let text = if desc.is_empty() {
            title.to_owned()
        } else {
            format!("{title}\n{desc}")
        };
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text)
    });
    let mut y = rect.top();
    for (galley, gap) in lines {
        let h = galley.size().y;
        ui.painter().galley(pos2(rect.left(), y), galley, mui.text);
        y += h + gap;
    }
}

/// Renders inline clickable `SettingsLink` entries beneath a description.
pub(crate) fn inline_links(
    ui: &mut Ui,
    mui: &Mui,
    links: &[SettingsLink],
    clicked: &mut Vec<String>,
) {
    if links.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for link in links {
            let safe = link.href.starts_with("https://") || link.href.starts_with("http://");
            if !safe || link.text.trim().is_empty() {
                continue;
            }
            if theme::link(ui, &link.text, theme::regular(12.0), mui.accent)
                .on_hover_text(&link.href)
                .clicked()
            {
                clicked.push(link.href.clone());
            }
        }
    });
}

/// The title's and description's laid-out lines, each with the room under it.
fn title_lines(
    ui: &Ui,
    mui: &Mui,
    title: &str,
    desc: &str,
    width: f32,
) -> Vec<(std::sync::Arc<egui::Galley>, f32)> {
    let mut out = Vec::new();
    if !title.is_empty() {
        out.push((line(ui, title, 1.075 * REM, 1.5, mui.text, width), 0.0));
    }
    if !desc.is_empty() {
        out.push((
            line(ui, desc, 0.875 * REM, 1.5, mui.subtitle, width),
            0.25 * 0.875 * REM,
        ));
    }
    out
}

fn line(
    ui: &Ui,
    text: &str,
    size: f32,
    height: f32,
    colour: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: font(ui.ctx(), size),
            color: colour,
            line_height: Some(size * height),
            valign: Align::Center,
            ..Default::default()
        },
    );
    job.wrap.max_width = width.max(1.0);
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Computes `LunaSelectSetting` width from the widest option label, clamped to
/// `120..=320` points.
pub(crate) fn select_width(ui: &Ui, options: &[&str]) -> f32 {
    let face = font(ui.ctx(), REM);
    let max_label = ui.fonts_mut(|f| {
        options
            .iter()
            .map(|o| {
                f.layout_no_wrap((*o).to_owned(), face.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
    });
    (max_label + 14.0 + 32.0 + 18.0).clamp(120.0, 320.0)
}

/// Control sizing inside a uniform right-aligned `LunaSetting` row.
#[derive(Clone, Copy)]
pub(crate) enum Place {
    /// Fixed-width control right-aligned to the row's right edge (switches,
    /// steppers, sliders, swatches, keybinds).
    After { width: f32 },
    /// Field control right-aligned with target width `basis` (selects, text
    /// fields), shrinking gracefully when the card is narrow.
    Fill { basis: f32, height: f32 },
    /// Action button right-aligned to the row's right edge.
    Right { width: f32 },
}

/// A `LunaSetting` row: title, description, and optional links on the left,
/// with EVERY control uniformly right-aligned across full card width.
#[allow(clippy::too_many_arguments)]
pub(crate) fn row(
    ui: &mut Ui,
    mui: &Mui,
    title: &str,
    desc: &str,
    links: &[SettingsLink],
    clicked_links: &mut Vec<String>,
    place: Place,
    control: impl FnOnce(&mut Ui, f32),
) {
    let full = ui.available_width();
    let col_gap = if full < 420.0 { 14.0 } else { 20.0 };
    let control_w = match place {
        Place::After { width } => width.min((full * 0.58).max(136.0)).min(full),
        Place::Right { width } => width.min((full - col_gap).max(40.0)),
        Place::Fill { basis, .. } => {
            let max_fill = (full * 0.54).max(120.0).min((full - col_gap).max(60.0));
            basis.clamp(120.0, 320.0).min(max_fill)
        }
    };
    let text_w = (full - control_w - col_gap)
        .max(80.0)
        .min((full - control_w).max(0.0));
    let link_h = if links.is_empty() { 0.0 } else { 20.0 };
    let text_h: f32 = title_lines(ui, mui, title, desc, text_w)
        .iter()
        .map(|(g, gap)| g.size().y + gap)
        .sum::<f32>()
        + link_h;
    let control_h = match place {
        Place::After { width } if width < 100.0 => 38.0,
        Place::After { .. } => 37.0,
        Place::Fill { height, .. } => height,
        Place::Right { .. } => 40.0,
    };
    let row_h = text_h.max(control_h);
    ui.allocate_ui_with_layout(
        vec2(full, row_h),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(vec2(text_w, row_h), Layout::top_down(Align::Min), |ui| {
                let v_pad = ((row_h - text_h) * 0.5).max(0.0);
                if v_pad > 0.5 {
                    ui.add_space(v_pad);
                }
                title_block(ui, mui, title, desc, text_w);
                if !links.is_empty() {
                    inline_links(ui, mui, links, clicked_links);
                }
            });
            let spacer = (full - text_w - control_w).max(0.0);
            if spacer > 0.0 {
                ui.add_space(spacer);
            }
            ui.allocate_ui_with_layout(
                vec2(control_w, row_h),
                Layout::right_to_left(Align::Center),
                |ui| {
                    control(ui, control_w);
                },
            );
        },
    );
}

/// MUI's `Switch`: 58x38 hit box with 44x24 pill track and 16px thumb.
pub(crate) fn switch(ui: &mut Ui, mui: &Mui, label: &str, on: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(58.0, 38.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.15);
        let track = Rect::from_min_size(rect.min + vec2(7.0, 7.0), vec2(44.0, 24.0));
        let fill = lerp_colour(mui.track_off, mui.accent, t);
        let fill = if ui.is_enabled() {
            fill
        } else {
            fill.gamma_multiply(0.35)
        };
        let track_r = if mui.radius <= 0.5 { 0.0 } else { 12.0 };
        ui.painter().rect_filled(track, track_r, fill);
        let x = egui::lerp(rect.left() + 19.0..=rect.left() + 39.0, t);
        let thumb_color = lerp_colour(mui.thumb_off, mui.thumb_on, t);
        if mui.radius <= 0.5 {
            ui.painter().rect_filled(
                Rect::from_center_size(pos2(x, rect.top() + 19.0), vec2(14.0, 14.0)),
                0.0,
                thumb_color,
            );
        } else {
            ui.painter()
                .circle_filled(pos2(x, rect.top() + 19.0), 8.0, thumb_color);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn lerp_colour(a: Color32, b: Color32, t: f32) -> Color32 {
    Color32::from(egui::lerp(egui::Rgba::from(a)..=egui::Rgba::from(b), t))
}

/// An outlined field's frame honoring `mui.radius` and optional invalid error border.
fn outline(
    ui: &Ui,
    mui: &Mui,
    rect: Rect,
    hovered: bool,
    focused: bool,
    invalid: bool,
    notch: Option<(f32, f32)>,
) {
    let (width, colour) = if invalid {
        (if focused { 2.0 } else { 1.5 }, mui.danger)
    } else if focused {
        (2.0, mui.accent)
    } else if hovered && ui.is_enabled() {
        (1.0, mui.text)
    } else {
        (1.0, mui.border)
    };
    let stroke = Stroke::new(width, colour);
    let corner = mui.radius;
    match notch {
        None => {
            ui.painter()
                .rect_stroke(rect, corner, stroke, StrokeKind::Inside);
        }
        Some((from, to)) => {
            let r = rect.shrink(width / 2.0);
            let rad = (corner - width / 2.0).max(0.0);
            let mut points = vec![pos2(to, r.top())];
            let arc = |c: Pos2, a0: f32, points: &mut Vec<Pos2>| {
                if rad <= 0.25 {
                    points.push(c);
                    return;
                }
                for i in 0..=6 {
                    let a = a0 + std::f32::consts::FRAC_PI_2 * i as f32 / 6.0;
                    points.push(c + vec2(a.cos(), a.sin()) * rad);
                }
            };
            use std::f32::consts::{FRAC_PI_2, PI};
            arc(
                pos2(r.right() - rad, r.top() + rad),
                -FRAC_PI_2,
                &mut points,
            );
            arc(pos2(r.right() - rad, r.bottom() - rad), 0.0, &mut points);
            arc(
                pos2(r.left() + rad, r.bottom() - rad),
                FRAC_PI_2,
                &mut points,
            );
            arc(pos2(r.left() + rad, r.top() + rad), PI, &mut points);
            points.push(pos2(from, r.top()));
            ui.painter().add(egui::Shape::line(points, stroke));
        }
    }
}

/// One of MUI's icons (24 by 24 viewbox) drawn `size` pixels square.
#[derive(Clone, Copy)]
enum Icon {
    Remove,
    Add,
    ArrowDropDown,
}

fn icon(ui: &Ui, icon: Icon, rect: Rect, colour: Color32) {
    let s = rect.width() / 24.0;
    let at = |x: f32, y: f32| rect.min + vec2(x * s, y * s);
    let p = ui.painter();
    match icon {
        Icon::Remove => {
            p.rect_filled(
                Rect::from_min_max(at(5.0, 11.0), at(19.0, 13.0)),
                0.0,
                colour,
            );
        }
        Icon::Add => {
            p.rect_filled(
                Rect::from_min_max(at(5.0, 11.0), at(19.0, 13.0)),
                0.0,
                colour,
            );
            p.rect_filled(
                Rect::from_min_max(at(11.0, 5.0), at(13.0, 19.0)),
                0.0,
                colour,
            );
        }
        Icon::ArrowDropDown => {
            p.add(egui::Shape::convex_polygon(
                vec![at(7.0, 10.0), at(17.0, 10.0), at(12.0, 15.0)],
                colour,
                Stroke::NONE,
            ));
        }
    }
}

/// Classification of an in-progress `LunaNumberSetting` text draft.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NumberDraft {
    Valid(f64),
    OutOfRange(f64),
    Partial,
    Invalid,
}

pub(crate) fn clamp_number(n: f64, min: Option<f64>, max: Option<f64>) -> f64 {
    match (min, max) {
        // `min={1} max={list.length}` of an empty list: `clamp` would panic.
        (Some(lo), Some(hi)) => n.min(hi).max(lo),
        (Some(lo), None) => n.max(lo),
        (None, Some(hi)) => n.min(hi),
        (None, None) => n,
    }
}

pub(crate) fn parse_number_draft(raw: &str, min: Option<f64>, max: Option<f64>) -> NumberDraft {
    let s = raw.trim();
    if s.is_empty() || matches!(s, "-" | "+" | "." | "-." | "+.") {
        return NumberDraft::Partial;
    }
    if let Ok(n) = s.parse::<f64>()
        && n.is_finite()
    {
        let in_range = min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m);
        if in_range {
            NumberDraft::Valid(n)
        } else {
            NumberDraft::OutOfRange(n)
        }
    } else {
        NumberDraft::Invalid
    }
}

pub(crate) fn step_number(
    value: f64,
    dir: f64,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
) -> Option<f64> {
    let delta = step.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    let raw = ((value + dir * delta) * 1e9).round() / 1e9;
    let next = clamp_number(raw, min, max);
    ((next - value).abs() > 1e-12).then_some(next)
}

pub(crate) fn commit_number_draft(
    raw: &str,
    current: f64,
    min: Option<f64>,
    max: Option<f64>,
) -> Option<f64> {
    let next = match parse_number_draft(raw, min, max) {
        NumberDraft::Valid(n) => n,
        NumberDraft::OutOfRange(n) => clamp_number(n, min, max),
        NumberDraft::Partial => {
            if raw.trim().is_empty() {
                clamp_number(0.0, min, max)
            } else {
                current
            }
        }
        NumberDraft::Invalid => current,
    };
    ((next - current).abs() > 1e-12).then_some(next)
}

fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// `LunaNumber`: outlined stepper with `-`/`+` buttons honoring `step`,
/// allowing intermediate typing (`""`, `"-"`, `"-."`, `"0."`, partial digits
/// below `min`) while focused, live-committing valid in-range numbers, and
/// clamping/committing on blur or Enter.
#[allow(clippy::too_many_arguments)]
pub(crate) fn number(
    ui: &mut Ui,
    mui: &Mui,
    id: egui::Id,
    label: &str,
    value: f64,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
) -> Option<f64> {
    let size = vec2(136.0, 37.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let mut out = None;
    let enabled = ui.is_enabled();
    let icon_size = 1.5 * REM;
    let minus = Rect::from_min_size(
        pos2(rect.left() + 10.0, rect.center().y - icon_size / 2.0),
        Vec2::splat(icon_size),
    );
    let plus = Rect::from_min_size(
        pos2(
            rect.right() - 10.0 - icon_size,
            rect.center().y - icon_size / 2.0,
        ),
        Vec2::splat(icon_size),
    );
    let mut stepped = false;
    for (r, dir, which) in [(minus, -1.0, Icon::Remove), (plus, 1.0, Icon::Add)] {
        let can_step = step_number(value, dir, min, max, step).is_some();
        let b = ui.interact(r, id.with(which as u8), Sense::click());
        b.widget_info(|| {
            let sign = if dir < 0.0 { "-1" } else { "+1" };
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                enabled && can_step,
                format!("{label} {sign}"),
            )
        });
        let b = if enabled && can_step {
            b.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            b
        };
        let ic = if enabled && can_step {
            if b.hovered() { mui.text } else { mui.secondary }
        } else {
            mui.secondary.gamma_multiply(0.35)
        };
        icon(ui, which, r, ic);
        if enabled
            && b.clicked()
            && let Some(next) = step_number(value, dir, min, max, step)
        {
            out = Some(next);
            stepped = true;
        }
    }
    let draft_id = id.with("draft");
    let mut text: String = if stepped {
        format_number(out.unwrap_or(value))
    } else {
        ui.data(|d| d.get_temp(draft_id))
            .unwrap_or_else(|| format_number(value))
    };
    let field = Rect::from_min_max(
        pos2(minus.right() + 6.0, rect.top()),
        pos2(plus.left() - 6.0, rect.bottom()),
    );
    let edit = ui.put(
        line_rect(ui, field),
        egui::TextEdit::singleline(&mut text)
            .frame(egui::Frame::NONE)
            .font(font(ui.ctx(), REM))
            .text_color(mui.text)
            .margin(egui::Margin::ZERO)
            .desired_width(field.width()),
    );
    edit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, enabled, label));
    let state = parse_number_draft(&text, min, max);
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if edit.changed()
        && !stepped
        && let NumberDraft::Valid(n) = state
        && (n - value).abs() > 1e-12
    {
        out = Some(n);
    }
    if (edit.lost_focus() || enter) && !stepped {
        if let Some(committed) = commit_number_draft(&text, value, min, max) {
            out = Some(committed);
        }
        ui.data_mut(|d| d.remove_temp::<String>(draft_id));
    } else if edit.has_focus() {
        ui.data_mut(|d| d.insert_temp(draft_id, text));
    } else {
        ui.data_mut(|d| d.remove_temp::<String>(draft_id));
    }
    let invalid =
        edit.has_focus() && matches!(state, NumberDraft::OutOfRange(_) | NumberDraft::Invalid);
    outline(
        ui,
        mui,
        rect,
        response.hovered() || edit.hovered(),
        edit.has_focus(),
        invalid,
        None,
    );
    out
}

/// One line of 1 rem text across `field`, centred down it.
fn line_rect(ui: &Ui, field: Rect) -> Rect {
    let face = font(ui.ctx(), REM);
    let h = ui.fonts_mut(|f| f.row_height(&face));
    Rect::from_min_size(
        pos2(field.left(), field.center().y - h / 2.0),
        vec2(field.width(), h),
    )
}

/// What [`text_field`] shows inside its border.
pub(crate) enum FieldLabel<'a> {
    /// `TextField`'s `label`: inside while empty and unfocused, else shrunk
    /// to 75 % on the top border in a notch, with the `placeholder` inside
    /// while empty.
    Floating(&'a str, &'a str),
    /// `OutlinedInput`'s `placeholder`: muted while empty.
    Placeholder(&'a str),
}

/// MUI's outlined small text field, `width` wide and 37 high.
pub(crate) fn text_field(
    ui: &mut Ui,
    mui: &Mui,
    id: egui::Id,
    text: &mut String,
    label: FieldLabel,
    secure: bool,
    width: f32,
) -> egui::Response {
    let (rect, frame) = ui.allocate_exact_size(vec2(width.max(40.0), 37.0), Sense::hover());
    let show_id = id.with("show");
    let mut show: bool = ui.data(|d| d.get_temp(show_id)).unwrap_or(false);
    let eye = secure.then(|| {
        Rect::from_center_size(
            pos2(rect.right() - 14.0 - 12.0, rect.center().y),
            Vec2::splat(24.0),
        )
    });
    let right = eye.map_or(rect.right() - 14.0, |e| e.left() - 8.0);
    let field = Rect::from_min_max(
        pos2(rect.left() + 14.0, rect.top()),
        pos2(right, rect.bottom()),
    );
    let edit = ui.put(
        line_rect(ui, field),
        egui::TextEdit::singleline(text)
            .id(id)
            // Enter is the plugin's to hear; the user stays in the field.
            .return_key(None)
            .password(secure && !show)
            .frame(egui::Frame::NONE)
            .font(font(ui.ctx(), REM))
            .text_color(mui.text)
            .margin(egui::Margin::ZERO)
            .desired_width(field.width()),
    );
    if let Some(e) = eye {
        let b = ui.interact(e, id.with("eye"), Sense::click());
        if b.clicked() {
            show = !show;
            ui.data_mut(|d| d.insert_temp(show_id, show));
        }
        let c = e.center();
        let stroke = Stroke::new(1.6, mui.secondary);
        let lid = |sign: f32| {
            (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    let x = egui::lerp(-10.0..=10.0, t);
                    c + vec2(x, sign * 6.0 * (1.0 - (x / 10.0).powi(2)))
                })
                .collect::<Vec<_>>()
        };
        ui.painter().add(egui::Shape::line(lid(-1.0), stroke));
        ui.painter().add(egui::Shape::line(lid(1.0), stroke));
        ui.painter().circle_filled(c, 3.0, mui.secondary);
        if show {
            ui.painter()
                .line_segment([c + vec2(-9.0, -8.0), c + vec2(9.0, 8.0)], stroke);
        }
    }
    let focused = edit.has_focus();
    let empty = text.is_empty();
    let mut notch = None;
    let mut hint = "";
    match label {
        FieldLabel::Floating(l, p) if !l.is_empty() => {
            let colour = if focused { mui.accent } else { mui.secondary };
            if empty && !focused {
                let face = font(ui.ctx(), REM);
                let galley = ui.fonts_mut(|f| {
                    let mut job =
                        egui::text::LayoutJob::simple_singleline(l.to_owned(), face, colour);
                    job.wrap =
                        egui::text::TextWrapping::truncate_at_width((rect.width() - 28.0).max(1.0));
                    f.layout_job(job)
                });
                let at = pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0);
                ui.painter().galley(at, galley, colour);
            } else {
                let face = font(ui.ctx(), 0.75 * REM);
                let galley = ui.fonts_mut(|f| {
                    let mut job =
                        egui::text::LayoutJob::simple_singleline(l.to_owned(), face, colour);
                    job.wrap =
                        egui::text::TextWrapping::truncate_at_width((rect.width() - 38.0).max(1.0));
                    f.layout_job(job)
                });
                let w = galley.size().x;
                let at = pos2(rect.left() + 14.0, rect.top() - galley.size().y / 2.0);
                ui.painter().galley(at, galley, colour);
                notch = Some((rect.left() + 9.0, rect.left() + 14.0 + w + 5.0));
                hint = p;
            }
        }
        FieldLabel::Floating(_, p) | FieldLabel::Placeholder(p) => hint = p,
    }
    if empty && !hint.is_empty() {
        let face = font(ui.ctx(), REM);
        let colour = mui.text.gamma_multiply(0.42);
        let galley = ui.fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::simple_singleline(hint.to_owned(), face, colour);
            job.wrap =
                egui::text::TextWrapping::truncate_at_width((right - rect.left() - 14.0).max(1.0));
            f.layout_job(job)
        });
        let at = pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, colour);
    }
    outline(
        ui,
        mui,
        rect,
        frame.hovered() || edit.hovered(),
        focused,
        false,
        notch,
    );
    edit
}

/// What a [`select`] offers: its options' words, disabled flags, chosen index,
/// and the displayed label.
pub(crate) struct Choices<'a> {
    pub options: &'a [&'a str],
    pub disabled: &'a [bool],
    pub chosen: Option<usize>,
    pub shown: &'a str,
}

pub(crate) fn select(
    ui: &mut Ui,
    mui: &Mui,
    id: egui::Id,
    label: &str,
    choices: Choices,
    width: f32,
) -> Option<usize> {
    let Choices {
        options,
        disabled,
        chosen,
        shown,
    } = choices;
    let size = vec2(width.max(60.0), (REM * 1.4375 + 24.0).round());
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let open_id = id.with("open");
    let mut open: bool = ui.data(|d| d.get_temp(open_id)).unwrap_or(false);
    if response.clicked() {
        open = !open;
    }
    let fill_r = (mui.radius - 1.0).max(0.0);
    ui.painter()
        .rect_filled(rect.shrink(1.0), fill_r, mui.select_fill);
    let text_rect = Rect::from_min_max(
        pos2(rect.left() + 14.0, rect.top()),
        pos2(rect.right() - 32.0, rect.bottom()),
    );
    let face = font(ui.ctx(), REM);
    let galley = ui.fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(shown.to_owned(), face, mui.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width().max(1.0));
        f.layout_job(job)
    });
    ui.painter().galley(
        pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        mui.text,
    );
    let icon_size = 1.5 * REM;
    icon(
        ui,
        Icon::ArrowDropDown,
        Rect::from_min_size(
            pos2(
                rect.right() - 7.0 - icon_size,
                rect.center().y - icon_size / 2.0,
            ),
            Vec2::splat(icon_size),
        ),
        if response.hovered() || open {
            mui.text
        } else {
            mui.arrow
        },
    );
    outline(ui, mui, rect, response.hovered(), open, false, None);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), label)
    });
    let mut picked = None;
    if open {
        let screen = ui.ctx().content_rect();
        let item_h = 12.0 + REM * 1.5;
        let full = options.len() as f32 * item_h + 16.0;
        let height = full.min(screen.height() - 32.0).max(item_h + 16.0);
        let top = rect
            .bottom()
            .min(screen.bottom() - 16.0 - height)
            .max(screen.top() + 16.0);
        let menu_r = CornerRadius::same(mui.radius.round() as u8);
        let area = egui::Area::new(id.with("menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(rect.left(), top))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(mui.paper)
                    .stroke(Stroke::new(1.0, mui.border))
                    .corner_radius(menu_r)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 5],
                        blur: 16,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .inner_margin(egui::Margin::symmetric(0, 6))
                    .show(ui, |ui| {
                        ui.set_width(rect.width());
                        egui::ScrollArea::vertical()
                            .max_height(height - 12.0)
                            .min_scrolled_height(height - 12.0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for (i, option) in options.iter().enumerate() {
                                    let off = disabled.get(i) == Some(&true);
                                    let (r, item) = ui.allocate_exact_size(
                                        vec2(rect.width(), item_h),
                                        if off { Sense::hover() } else { Sense::click() },
                                    );
                                    let on = chosen == Some(i);
                                    let fill = match (on, item.hovered() && !off) {
                                        (true, true) => mui.accent.gamma_multiply(0.22),
                                        (true, false) => mui.accent.gamma_multiply(0.14),
                                        (false, true) => mui.hover_wash,
                                        (false, false) => Color32::TRANSPARENT,
                                    };
                                    ui.painter().rect_filled(r, 0.0, fill);
                                    ui.painter().text(
                                        pos2(r.left() + 16.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        *option,
                                        font(ui.ctx(), REM),
                                        if off {
                                            mui.text.gamma_multiply(0.38)
                                        } else {
                                            mui.text
                                        },
                                    );
                                    if on {
                                        let first = ui
                                            .data(|d| d.get_temp::<bool>(open_id.with("scrolled")))
                                            .is_none();
                                        if first {
                                            item.scroll_to_me(Some(Align::Center));
                                        }
                                    }
                                    if item.clicked() {
                                        picked = Some(i);
                                    }
                                }
                                ui.data_mut(|d| d.insert_temp(open_id.with("scrolled"), true));
                            });
                    });
            });
        ui.ctx().move_to_top(area.response.layer_id);
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|d| {
            d.insert_temp(egui::Id::new("luna-select-open-pass"), pass);
        });
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if picked.is_some() || escape || (area.response.clicked_elsewhere() && !response.clicked())
        {
            open = false;
        }
    }
    if !open {
        ui.data_mut(|d| d.remove_temp::<bool>(open_id.with("scrolled")));
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    picked
}

/// MUI's `Button` in `variant` (`contained`, `outlined`, `text`), with optional
/// inline loading spinner.
pub(crate) fn button(
    ui: &mut Ui,
    mui: &Mui,
    label: &str,
    variant: &str,
    height: Option<f32>,
    loading: bool,
) -> egui::Response {
    let size = 0.875 * REM;
    let text = label.to_uppercase();
    let words_colour = match variant {
        "contained" => mui.button_text,
        _ => mui.text,
    };
    let active = ui.is_enabled() && !loading;
    let colour = if active {
        words_colour
    } else {
        words_colour.gamma_multiply(0.45)
    };
    let words = egui::RichText::new(text)
        .font(font(ui.ctx(), size))
        .color(colour)
        .extra_letter_spacing(0.02857 * size);
    let galley = egui::WidgetText::from(words).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let pad = if variant == "text" { 8.0 } else { 16.0 };
    let spin_w = if loading { 20.0 } else { 0.0 };
    let h = height.unwrap_or((size * 1.75 + 12.0).round());
    let (rect, response) = ui.allocate_exact_size(
        vec2(galley.size().x + spin_w + 2.0 * pad, h),
        if active {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = response.hovered() && active;
    let r = mui.radius;
    let cr = CornerRadius::same(r.round() as u8);
    match variant {
        "contained" => {
            let shadow = egui::epaint::Shadow {
                offset: [0, if hovered { 3 } else { 2 }],
                blur: if hovered { 8 } else { 5 },
                spread: 0,
                color: Color32::from_black_alpha(60),
            };
            ui.painter().add(shadow.as_shape(rect, cr));
            ui.painter().rect_filled(
                rect,
                r,
                if hovered {
                    mui.button_hover
                } else {
                    mui.button
                },
            );
        }
        "outlined" => {
            if hovered {
                ui.painter().rect_filled(rect, r, mui.hover_wash);
            }
            ui.painter()
                .rect_stroke(rect, r, Stroke::new(1.0, mui.border), StrokeKind::Inside);
        }
        _ => {
            if hovered {
                ui.painter().rect_filled(rect, r, mui.hover_wash);
            }
        }
    }
    let text_x = rect.center().x - (galley.size().x + spin_w) * 0.5 + spin_w;
    if loading {
        let spin_rect =
            Rect::from_center_size(pos2(text_x - 11.0, rect.center().y), Vec2::splat(14.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
        theme::spinner(&mut child, 14.0, colour);
    }
    ui.painter().galley(
        pos2(text_x, rect.center().y - galley.size().y / 2.0),
        galley,
        colour,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, active, label));
    if active {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Renders an empty button carrying `meta.bg_color` as a crisp color swatch chip.
pub(crate) fn swatch_button(ui: &mut Ui, mui: &Mui, color: Color32, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 26.0), Sense::click());
    let r = mui.radius.min(6.0);
    ui.painter().rect_filled(rect, r, color);
    let border_col = if response.hovered() && ui.is_enabled() {
        mui.text
    } else {
        mui.border
    };
    ui.painter().rect_stroke(
        rect,
        r,
        Stroke::new(if response.hovered() { 1.5 } else { 1.0 }, border_col),
        StrokeKind::Inside,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Parses a CSS hex (`#rgb`, `#rrggbb`, `#rrggbbaa`) or `rgb()`/`rgba()` color.
pub(crate) fn parse_swatch_color(raw: &str) -> Option<Color32> {
    let s = raw.trim();
    if let Some(c) = crate::native_theme::schema::parse_hex_color(s) {
        return Some(c);
    }
    let lower = s.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0).round() as u8;
    let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0).round() as u8;
    let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0).round() as u8;
    let a = if let Some(a_str) = parts.get(3) {
        let v = a_str.parse::<f32>().ok()?;
        if v <= 1.0 {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            v.clamp(0.0, 255.0).round() as u8
        }
    } else {
        255
    };
    Some(Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// Renders an `Alert` container tinted by `severity` (`error`, `warning`,
/// `success`, `info`).
pub(crate) fn alert_box(ui: &mut Ui, mui: &Mui, severity: &str, add: impl FnOnce(&mut Ui)) {
    let (accent, icon) = match severity.to_ascii_lowercase().as_str() {
        "error" => (mui.danger, theme::Icon::CircleX),
        "warning" => (mui.warning, theme::Icon::CircleAlert),
        "success" => (
            Color32::from_rgb(0x4c, 0xaf, 0x50),
            theme::Icon::CircleCheck,
        ),
        _ => (mui.accent, theme::Icon::Info),
    };
    egui::Frame::new()
        .fill(accent.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(mui.radius.round() as u8))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                icon.image(accent, 16.0)
                    .paint_at(ui, Rect::from_center_size(ir.center(), vec2(16.0, 16.0)));
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    add(ui);
                });
            });
        });
}

/// Renders compact MUI `Tabs` / `ToggleButtonGroup` (`<= 5` options) as
/// horizontal tonal segmented pills matching Tidalfast's segmented controls.
pub(crate) fn segmented_tabs(
    ui: &mut Ui,
    palette: &Palette,
    mui: &Mui,
    options: &[&str],
    disabled: &[bool],
    chosen: Option<usize>,
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let track_r = super::plugins::pill_track_radius();
    let tile_r = super::plugins::pill_tile_radius();
    let track_fill = super::plugins::pill_track_fill(palette);
    let tile_fill = super::plugins::pill_active_fill(palette);
    let hover_fill = super::plugins::pill_hover_fill(palette);
    let measured: Vec<_> = options
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let selected = chosen == Some(i);
            let off = disabled.get(i).copied().unwrap_or(false);
            let col = if off {
                mui.text.gamma_multiply(0.38)
            } else if selected {
                mui.text
            } else {
                mui.secondary
            };
            let font = if selected {
                theme::semibold(12.0)
            } else {
                theme::medium(12.0)
            };
            let galley = ui.painter().layout_no_wrap((*label).to_string(), font, col);
            let w = galley.size().x + 20.0;
            (i, *label, selected, off, col, galley, w)
        })
        .collect();
    let inner_w: f32 =
        measured.iter().map(|m| m.6).sum::<f32>() + 2.0 * (measured.len().saturating_sub(1) as f32);
    let mut picked = None;
    egui::Frame::new()
        .fill(track_fill)
        .stroke(Stroke::new(1.0, mui.border.gamma_multiply(0.6)))
        .corner_radius(track_r)
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w.min(ui.available_width().max(80.0)), 26.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (i, label, selected, off, col, galley, w) in measured {
                        let sense = if off { Sense::hover() } else { Sense::click() };
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), sense);
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    StrokeKind::Inside,
                                );
                            }
                        } else if !off && resp.hovered() {
                            ui.painter().rect_filled(rect, tile_r, hover_fill);
                        }
                        ui.painter().galley(
                            pos2(
                                rect.center().x - galley.size().x * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            col,
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                !off,
                                selected,
                                label,
                            )
                        });
                        if !off && resp.clicked() && !selected {
                            picked = Some(i);
                        }
                        if !off {
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        }
                    }
                },
            );
        });
    picked
}

/// The width [`button`] takes for `label`.
pub(crate) fn button_width(ui: &Ui, label: &str, variant: &str, loading: bool) -> f32 {
    let size = 0.875 * REM;
    let galley = egui::WidgetText::from(
        egui::RichText::new(label.to_uppercase())
            .font(font(ui.ctx(), size))
            .extra_letter_spacing(0.02857 * size),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let spin_w = if loading { 20.0 } else { 0.0 };
    galley.size().x + spin_w + if variant == "text" { 16.0 } else { 32.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_draft_allows_negative_partial_and_out_of_range_and_commits_clamped() {
        // Intermediate partial typing is never rejected while focused.
        assert_eq!(
            parse_number_draft("", Some(10.0), Some(100.0)),
            NumberDraft::Partial
        );
        assert_eq!(
            parse_number_draft("-", Some(-50.0), Some(50.0)),
            NumberDraft::Partial
        );
        assert_eq!(
            parse_number_draft("-.", Some(-50.0), Some(50.0)),
            NumberDraft::Partial
        );
        assert_eq!(
            parse_number_draft("0.", Some(0.0), Some(10.0)),
            NumberDraft::Valid(0.0)
        );
        // Partial digit below min > 9 stays OutOfRange (editable, not wiped!) and clamps on commit.
        assert_eq!(
            parse_number_draft("1", Some(10.0), Some(100.0)),
            NumberDraft::OutOfRange(1.0)
        );
        assert_eq!(
            commit_number_draft("1", 50.0, Some(10.0), Some(100.0)),
            Some(10.0)
        );
        assert_eq!(
            commit_number_draft("250", 50.0, Some(10.0), Some(100.0)),
            Some(100.0)
        );
        assert_eq!(
            commit_number_draft("-12.5", 0.0, Some(-20.0), Some(20.0)),
            Some(-12.5)
        );
        assert_eq!(parse_number_draft("abc", None, None), NumberDraft::Invalid);
        assert_eq!(commit_number_draft("abc", 42.0, None, None), None);
    }

    #[test]
    fn step_number_respects_custom_step_and_bounds() {
        assert_eq!(
            step_number(10.0, 1.0, Some(0.0), Some(100.0), Some(5.0)),
            Some(15.0)
        );
        assert_eq!(
            step_number(10.0, -1.0, Some(0.0), Some(100.0), Some(5.0)),
            Some(5.0)
        );
        assert_eq!(
            step_number(0.1, 1.0, Some(0.0), Some(1.0), Some(0.2)),
            Some(0.3)
        );
        assert_eq!(
            step_number(10.0, 1.0, Some(1.0), Some(11.0), Some(5.0)),
            Some(11.0)
        );
        assert_eq!(
            step_number(11.0, 1.0, Some(1.0), Some(11.0), Some(5.0)),
            None
        );
        assert_eq!(
            step_number(1.0, -1.0, Some(1.0), Some(11.0), Some(5.0)),
            None
        );
        // `min={1} max={list.length}` while the list is empty.
        assert_eq!(step_number(1.0, 1.0, Some(1.0), Some(0.0), None), None);
        assert_eq!(
            commit_number_draft("5", 3.0, Some(1.0), Some(0.0)),
            Some(1.0)
        );
    }

    #[test]
    fn mui_dark_palette_has_visible_borders_arrows_and_off_tracks() {
        let dark = Palette::dark();
        let mui = Mui::new(&dark);
        let bg = dark.surface;
        assert!(mui.border.a() > 0 && mui.border != Color32::BLACK);
        assert!(
            crate::native_theme::contrast_ratio(
                crate::native_theme::resolve::composite_over(mui.arrow, bg),
                bg
            ) >= 3.0
        );
        assert!(
            crate::native_theme::contrast_ratio(
                crate::native_theme::resolve::composite_over(mui.text, mui.paper),
                mui.paper
            ) >= 4.5
        );
        assert_ne!(mui.track_off, Color32::BLACK);
        assert_eq!(
            parse_swatch_color("#16D8A7"),
            Some(Color32::from_rgb(0x16, 0xD8, 0xA7))
        );
        assert_eq!(
            parse_swatch_color("rgba(255, 100, 50, 0.5)"),
            Some(Color32::from_rgba_unmultiplied(255, 100, 50, 128))
        );
        // Stock Default Dark uses calm neutral white-grey instead of loud HiFi cyan.
        assert_eq!(mui.accent, Color32::from_rgb(228, 228, 231));
        assert_ne!(mui.accent, dark.accent);
        // Custom themed palettes keep their explicit accent color.
        let mut custom = dark;
        custom.themed = true;
        custom.accent = Color32::from_rgb(0xFF, 0x66, 0xCC);
        assert_eq!(Mui::new(&custom).accent, custom.accent);
    }
}
