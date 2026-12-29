//! Interactive Color theme sub-view for `Dialog::EditProfile`: live Theme
//! preview card, Background/Foreground segmented toggle, 2D HSV saturation-value
//! square, horizontal rainbow Hue slider, HEX input, and WCAG contrast check.

use egui::{Align2, Color32, CornerRadius, Frame, Margin, Mesh, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::tidal::studio::parse_hex_rgb;
use crate::app::App;
use crate::model::Action;
use crate::studio::{
    ColorTarget, EditProfileSubView, MIN_PROFILE_CONTRAST, ProfileEditDraft, StudioAction,
};
use crate::theme::{self, Palette};

use super::{DANGER_TEXT, inset_fill, subview_header};
use crate::ui::dialogs::field_outline;

pub(super) fn view(app: &mut App, ui: &mut egui::Ui, draft: &mut ProfileEditDraft) {
    let palette = app.palette;
    let (back, close) = subview_header(ui, &palette, "Color theme", true);
    if close {
        app.actions.push(Action::CloseDialog);
        return;
    }
    if back {
        draft.sub_view = EditProfileSubView::Main;
        return;
    }
    ui.add_space(12.0);

    let bg = parse_hex_rgb(&draft.bg_color)
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or(Color32::from_rgb(0x58, 0x47, 0x52));
    let fg = parse_hex_rgb(&draft.fg_color)
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or(Color32::WHITE);

    let card_radius = crate::native_theme::active().map_or(CornerRadius::same(12), |nt| {
        CornerRadius::same(nt.corners.card.clamp(0.0, 255.0).round() as u8)
    });
    // Live Theme preview card matching TIDAL 2.49.0.
    Frame::new()
        .fill(bg)
        .corner_radius(card_radius)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::text(ui, "Theme preview", theme::bold(17.0), fg);
            ui.add_space(4.0);
            theme::text(
                ui,
                "Some subtitle text",
                theme::regular(13.0),
                fg.gamma_multiply(0.78),
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                preview_pill(ui, "Button", fg, bg);
                preview_pill(ui, "Button", fg.gamma_multiply(0.18), fg);
            });
        });
    ui.add_space(14.0);

    color_target_toggle(ui, &palette, &mut draft.color_target);
    ui.add_space(14.0);

    let active_hex = match draft.color_target {
        ColorTarget::Background => &mut draft.bg_color,
        ColorTarget::Foreground => &mut draft.fg_color,
    };
    let hue_id = ui
        .id()
        .with(("profile-color-hue", draft.color_target as u8));
    let (parsed_h, mut s, mut v) = parse_hex_rgb(active_hex)
        .map(|(r, g, b)| rgb_to_hsv(r, g, b))
        .unwrap_or((320.0, 0.2, 0.35));
    let mut h = if s < 0.01 {
        ui.data(|d| d.get_temp::<f32>(hue_id)).unwrap_or(parsed_h)
    } else {
        parsed_h
    };

    let mut hsv_changed = sv_square(ui, h, &mut s, &mut v);
    ui.add_space(12.0);
    hsv_changed |= hue_slider(ui, &mut h);
    ui.data_mut(|d| d.insert_temp(hue_id, h));
    if hsv_changed {
        let (r, g, b) = hsv_to_rgb(h, s, v);
        *active_hex = format!("#{r:02X}{g:02X}{b:02X}");
    }
    ui.add_space(12.0);

    // Swatch + HEX input box.
    let swatch_color = parse_hex_rgb(active_hex)
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or(Color32::GRAY);
    Frame::new()
        .fill(inset_fill(&palette))
        .stroke(field_outline(&palette))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (swatch, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                ui.painter()
                    .rect_filled(swatch, CornerRadius::same(5), swatch_color);
                ui.painter().rect_stroke(
                    swatch,
                    CornerRadius::same(5),
                    Stroke::new(1.0, palette.outline),
                    egui::StrokeKind::Inside,
                );
                ui.add_space(4.0);
                let hex_w = (ui.available_width() - 40.0).max(80.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(active_hex)
                        .desired_width(hex_w)
                        .frame(Frame::NONE)
                        .font(theme::medium(13.5))
                        .text_color(palette.text),
                );
                if resp.changed()
                    && let Some((r, g, b)) = parse_hex_rgb(active_hex)
                {
                    let (nh, ns, _) = rgb_to_hsv(r, g, b);
                    if ns >= 0.01 {
                        ui.data_mut(|d| d.insert_temp(hue_id, nh));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    theme::text(ui, "HEX", theme::semibold(11.5), palette.secondary);
                });
            });
        });

    if let Some(ratio) = draft.contrast()
        && ratio < MIN_PROFILE_CONTRAST
    {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Contrast ratio ({ratio:.1}:1) is too low. Choose colors with at least {MIN_PROFILE_CONTRAST:.0}:1 contrast."
                ))
                .font(theme::regular(12.0))
                .color(DANGER_TEXT),
            )
            .wrap(),
        );
    }

    ui.add_space(16.0);
    let can_save = draft.is_color_dirty() && draft.has_valid_contrast() && !draft.saving;
    let label = if draft.saving { "Saving…" } else { "Save" };
    if full_width_save_button(ui, &palette, label, can_save) {
        app.actions.push(Action::Studio(StudioAction::SaveProfile));
    }
}

fn preview_pill(ui: &mut egui::Ui, label: &str, fill: Color32, ink: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(13.0), ink);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(16), fill);
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        ink,
    );
}

fn color_target_toggle(ui: &mut egui::Ui, palette: &Palette, target: &mut ColorTarget) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    let track = if palette.tidal_dark() {
        Color32::from_rgb(0x1A, 0x1A, 0x1E)
    } else {
        palette.surface
    };
    let active_pill = if palette.tidal_dark() {
        Color32::from_rgb(0x3E, 0x3E, 0x44)
    } else {
        palette.surface_active
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(19), track);
    let half = (rect.width() - 6.0) / 2.0;
    for (idx, (choice, label)) in [
        (ColorTarget::Background, "Background"),
        (ColorTarget::Foreground, "Foreground"),
    ]
    .into_iter()
    .enumerate()
    {
        let pill = egui::Rect::from_min_size(
            pos2(rect.left() + 3.0 + idx as f32 * half, rect.top() + 3.0),
            vec2(half, rect.height() - 6.0),
        );
        let resp = ui
            .interact(pill, ui.id().with(("color-target", idx)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = *target == choice;
        if active {
            ui.painter()
                .rect_filled(pill, CornerRadius::same(16), active_pill);
        }
        ui.painter().text(
            pill.center(),
            Align2::CENTER_CENTER,
            label,
            theme::semibold(13.0),
            if active {
                palette.text
            } else {
                palette.secondary
            },
        );
        if resp.clicked() {
            *target = choice;
        }
    }
}

fn full_width_save_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    enabled: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, ink) = if enabled {
        let base = palette.text;
        let fill = if resp.hovered() {
            base.gamma_multiply(0.86)
        } else {
            base
        };
        (fill, palette.on_primary())
    } else if palette.tidal_dark() {
        (
            Color32::from_rgb(0x3A, 0x3A, 0x40),
            Color32::from_rgb(0x78, 0x78, 0x84),
        )
    } else {
        (palette.surface_active, palette.dim)
    };
    let btn_radius = crate::native_theme::active().map_or(CornerRadius::same(10), |nt| {
        CornerRadius::same(nt.corners.button.clamp(0.0, 255.0).round() as u8)
    });
    ui.painter().rect_filled(rect, btn_radius, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::semibold(13.5),
        ink,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &resp);
    enabled && resp.clicked()
}

fn sv_square(ui: &mut egui::Ui, h: f32, s: &mut f32, v: &mut f32) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 172.0), Sense::click_and_drag());
    let mut changed = false;
    if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        *s = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        *v = (1.0 - (pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        changed = true;
    }
    if ui.is_rect_visible(rect) {
        const N: usize = 16;
        let mut mesh = Mesh::default();
        for iy in 0..=N {
            let tv = 1.0 - iy as f32 / N as f32;
            let y = rect.top() + (iy as f32 / N as f32) * rect.height();
            for ix in 0..=N {
                let ts = ix as f32 / N as f32;
                let x = rect.left() + ts * rect.width();
                let (r, g, b) = hsv_to_rgb(h, ts, tv);
                mesh.colored_vertex(pos2(x, y), Color32::from_rgb(r, g, b));
            }
        }
        let stride = N + 1;
        for iy in 0..N {
            for ix in 0..N {
                let i = (iy * stride + ix) as u32;
                let down = i + stride as u32;
                mesh.add_triangle(i, i + 1, down + 1);
                mesh.add_triangle(i, down + 1, down);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        let handle = pos2(
            rect.left() + (*s).clamp(0.0, 1.0) * rect.width(),
            rect.top() + (1.0 - (*v).clamp(0.0, 1.0)) * rect.height(),
        );
        let (r, g, b) = hsv_to_rgb(h, *s, *v);
        ui.painter()
            .circle_filled(handle, 7.0, Color32::from_rgb(r, g, b));
        ui.painter()
            .circle_stroke(handle, 7.5, Stroke::new(2.0, Color32::WHITE));
    }
    changed
}

fn hue_slider(ui: &mut egui::Ui, h: &mut f32) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::click_and_drag());
    let mut changed = false;
    if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        *h = (((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)) * 360.0;
        changed = true;
    }
    if ui.is_rect_visible(rect) {
        let stops = [
            Color32::from_rgb(255, 0, 0),
            Color32::from_rgb(255, 255, 0),
            Color32::from_rgb(0, 255, 0),
            Color32::from_rgb(0, 255, 255),
            Color32::from_rgb(0, 0, 255),
            Color32::from_rgb(255, 0, 255),
            Color32::from_rgb(255, 0, 0),
        ];
        let mut mesh = Mesh::default();
        for (i, &color) in stops.iter().enumerate() {
            let x = rect.left() + (i as f32 / (stops.len() - 1) as f32) * rect.width();
            mesh.colored_vertex(pos2(x, rect.top()), color);
            mesh.colored_vertex(pos2(x, rect.bottom()), color);
        }
        for i in 0..(stops.len() - 1) {
            let base = (i * 2) as u32;
            mesh.add_triangle(base, base + 2, base + 3);
            mesh.add_triangle(base, base + 3, base + 1);
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        let hx = rect.left() + ((*h).clamp(0.0, 360.0) / 360.0) * rect.width();
        let (r, g, b) = hsv_to_rgb(*h, 1.0, 1.0);
        let center = pos2(hx, rect.center().y);
        ui.painter()
            .circle_filled(center, 8.0, Color32::from_rgb(r, g, b));
        ui.painter()
            .circle_stroke(center, 8.5, Stroke::new(2.0, Color32::WHITE));
    }
    changed
}

pub(crate) fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0);
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

pub(crate) fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (rf, gf, bf) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let mut h = if delta <= 1e-6 {
        0.0
    } else if (max - rf).abs() <= 1e-6 {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max - gf).abs() <= 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_roundtrip_preserves_colors() {
        for (r, g, b) in [
            (0x58, 0x47, 0x52),
            (0xFF, 0x33, 0x66),
            (0x12, 0xC4, 0x9A),
            (255, 255, 255),
            (0, 0, 0),
        ] {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            let (r2, g2, b2) = hsv_to_rgb(h, s, v);
            assert!((i16::from(r) - i16::from(r2)).abs() <= 1);
            assert!((i16::from(g) - i16::from(g2)).abs() <= 1);
            assert!((i16::from(b) - i16::from(b2)).abs() <= 1);
        }
    }
}
