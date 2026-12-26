//! TIDAL 2.49.0 Edit Profile modal (`Dialog::EditProfile`: Main, Color theme
//! HSV picker, and Social media sub-views) and Report Profile modal
//! (`Dialog::ReportProfile`).

mod color;

use egui::{Align2, Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::tidal::studio::ProfileMediaKind;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;
use crate::studio::{BIO_MAX_CHARS, EditProfileSubView, ProfileEditDraft, StudioAction};
use crate::theme::{self, Icon, Palette};

use super::dialogs::{buttons, card_header, confirm_pill, field_outline, save_button};
use super::widgets;

const CARD_DARK: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x10);
const PILL_DARK: Color32 = Color32::from_rgb(0x24, 0x24, 0x29);
pub(super) const DANGER_TEXT: Color32 = Color32::from_rgb(0xFF, 0x52, 0x52);

const REPORT_REASONS: [(&str, &str); 4] = [
    ("INAPPROPRIATE_CONTENT", "Inappropriate content"),
    ("IMPERSONATION", "Impersonation"),
    ("SPAM", "Spam"),
    ("COPYRIGHT", "Copyright"),
];

pub fn dialog(app: &mut App, ui: &mut egui::Ui) {
    let Some(mut draft) = app.studio.edit_draft.take() else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    match draft.sub_view {
        EditProfileSubView::Main => main_view(app, ui, &mut draft),
        EditProfileSubView::ColorTheme => color::view(app, ui, &mut draft),
        EditProfileSubView::SocialMedia => social_media_view(app, ui, &mut draft),
    }
    app.studio.edit_draft = Some(draft);
}

pub(super) fn inset_fill(palette: &Palette) -> Color32 {
    if palette.dark {
        CARD_DARK
    } else {
        palette.surface
    }
}

pub(super) fn subview_header(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    show_back: bool,
) -> (bool, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let mut back_clicked = false;
    let mut title_x = rect.left();
    if show_back {
        let r = Rect::from_min_size(pos2(rect.left(), rect.center().y - 14.0), Vec2::splat(28.0));
        let back = ui
            .interact(r, ui.id().with("edit-profile-back"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        back.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Back"));
        let ink = if back.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        theme::paint_icon(ui, Icon::ChevronLeft, r, 18.0, ink);
        back_clicked = back.clicked();
        title_x += 34.0;
    }
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), theme::bold(17.0), palette.text);
    ui.painter().galley(
        pos2(title_x, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.text,
    );
    let close_r = Rect::from_min_size(
        pos2(rect.right() - 28.0, rect.center().y - 14.0),
        Vec2::splat(28.0),
    );
    let close = ui
        .interact(close_r, ui.id().with("edit-profile-close"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    close.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close"));
    let close_ink = if close.hovered() {
        palette.text
    } else {
        palette.text.gamma_multiply(0.8)
    };
    theme::paint_icon(ui, Icon::X, close_r, 16.0, close_ink);
    (back_clicked, close.clicked())
}

fn main_view(app: &mut App, ui: &mut egui::Ui, draft: &mut ProfileEditDraft) {
    let palette = app.palette;
    if subview_header(ui, &palette, "Edit profile", false).1 {
        app.actions.push(Action::CloseDialog);
    }
    ui.add_space(12.0);
    let max_h = (ui.ctx().content_rect().height() * 0.68).clamp(240.0, 560.0);
    egui::ScrollArea::vertical()
        .id_salt("edit-profile-main-scroll")
        .max_height(max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            color_theme_card(ui, &palette, draft);
            ui.add_space(12.0);
            media_card(app, ui, &palette, draft);
            ui.add_space(18.0);
            basic_info_section(ui, &palette, draft);
            if let Some(error) = &draft.error {
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(error)
                            .font(theme::regular(12.5))
                            .color(DANGER_TEXT),
                    )
                    .wrap(),
                );
            }
            ui.add_space(8.0);
        });
    ui.add_space(14.0);
    let can_save = draft.is_dirty()
        && draft.valid_username()
        && draft.has_valid_contrast()
        && !draft.saving
        && !draft.name.trim().is_empty();
    let label = if draft.saving { "Saving…" } else { "Save" };
    buttons(ui, |ui| {
        if save_button(ui, &palette, label, can_save) {
            app.actions.push(Action::Studio(StudioAction::SaveProfile));
        }
    });
}

fn color_theme_card(ui: &mut egui::Ui, palette: &Palette, draft: &mut ProfileEditDraft) {
    Frame::new()
        .fill(inset_fill(palette))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    theme::text(ui, "Color theme", theme::semibold(14.0), palette.text);
                    theme::text(
                        ui,
                        "Customize the look of your profile",
                        theme::regular(12.5),
                        palette.secondary,
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if small_pill(ui, palette, "Edit").clicked() {
                        draft.sub_view = EditProfileSubView::ColorTheme;
                    }
                });
            });
        });
}

fn media_card(app: &mut App, ui: &mut egui::Ui, palette: &Palette, draft: &mut ProfileEditDraft) {
    let rows = [
        (
            ProfileMediaKind::Avatar,
            "Avatar",
            "Image · Up to 8 MB",
            true,
        ),
        (
            ProfileMediaKind::Banner,
            "Banner",
            "Image · Up to 8 MB",
            false,
        ),
        (ProfileMediaKind::Logo, "Logo", "PNG · Up to 8 MB", false),
    ];
    Frame::new()
        .fill(inset_fill(palette))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (index, (kind, title, subtitle, round)) in rows.into_iter().enumerate() {
                if index > 0 {
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            pos2(line.left(), line.center().y),
                            pos2(line.right(), line.center().y),
                        ],
                        Stroke::new(1.0, palette.outline),
                    );
                }
                let preview = draft.effective_media_url(kind).map(str::to_string);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        theme::text(ui, title, theme::semibold(14.0), palette.text);
                        theme::text(ui, subtitle, theme::regular(12.0), palette.secondary);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (slot, resp) =
                            ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                        });
                        paint_media_preview(app, ui, palette, preview.as_deref(), slot, round);
                        if resp.clicked() {
                            app.actions
                                .push(Action::Studio(StudioAction::PickProfileMedia(kind)));
                        }
                        if preview.is_some() {
                            ui.add_space(6.0);
                            if small_pill(ui, palette, "Remove").clicked() {
                                app.actions
                                    .push(Action::Studio(StudioAction::RemoveProfileMedia(kind)));
                            }
                        }
                    });
                });
                ui.add_space(8.0);
            }
        });
}

fn paint_media_preview(
    app: &App,
    ui: &egui::Ui,
    palette: &Palette,
    url: Option<&str>,
    rect: Rect,
    round: bool,
) {
    let radius = if round { rect.width() / 2.0 } else { 8.0 };
    let icon = if round { Icon::User } else { Icon::Plus };
    match url {
        Some(uri) if uri.starts_with("bytes://") => {
            egui::Image::new(uri.to_string())
                .corner_radius(CornerRadius::same(radius.round() as u8))
                .paint_at(ui, rect);
        }
        Some(http) if !http.is_empty() => widgets::paint_cover(
            ui,
            palette,
            Some(http),
            rect,
            radius,
            icon,
            Some(app.backend.art()),
        ),
        _ => {
            let fill = if palette.dark {
                PILL_DARK
            } else {
                palette.surface_active
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(radius.round() as u8), fill);
            theme::paint_icon(ui, icon, rect, 18.0, palette.secondary);
        }
    }
}

fn basic_info_section(ui: &mut egui::Ui, palette: &Palette, draft: &mut ProfileEditDraft) {
    theme::text(ui, "Basic info", theme::bold(15.0), palette.text);
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(
                "Information you add to your profile will be visible to everyone on and off TIDAL.",
            )
            .font(theme::regular(12.5))
            .color(palette.secondary),
        )
        .wrap(),
    );
    ui.add_space(12.0);
    input_field(ui, palette, "Name", &mut draft.name, "Display name");
    ui.add_space(10.0);
    input_field(ui, palette, "Username", &mut draft.username, "username");
    ui.add_space(4.0);
    let user_color = if draft.valid_username() {
        palette.secondary
    } else {
        DANGER_TEXT
    };
    theme::text(
        ui,
        "Use only the letters a-z, numbers 0-9 and underscores.",
        theme::regular(11.5),
        user_color,
    );
    ui.add_space(10.0);
    input_field(ui, palette, "Link", &mut draft.link, "https://...");
    ui.add_space(10.0);

    Frame::new()
        .fill(inset_fill(palette))
        .stroke(field_outline(palette))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::text(ui, "Bio", theme::regular(11.5), palette.secondary);
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::multiline(&mut draft.bio)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.5))
                    .text_color(palette.text)
                    .hint_text("Tell people about yourself"),
            );
            if draft.bio.chars().count() > BIO_MAX_CHARS {
                draft.bio = draft.bio.chars().take(BIO_MAX_CHARS).collect();
            }
        });
    ui.add_space(4.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        theme::text(
            ui,
            format!("{} characters remaining", draft.bio_remaining()),
            theme::regular(11.5),
            palette.secondary,
        );
    });
    ui.add_space(12.0);

    let (row_rect, row_resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let row_resp = row_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    row_resp
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Social media"));
    if ui.is_rect_visible(row_rect) {
        let bg = if row_resp.hovered() {
            palette.surface_hover
        } else {
            inset_fill(palette)
        };
        ui.painter()
            .rect_filled(row_rect, CornerRadius::same(10), bg);
        ui.painter().rect_stroke(
            row_rect,
            CornerRadius::same(10),
            field_outline(palette),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            pos2(row_rect.left() + 14.0, row_rect.center().y),
            Align2::LEFT_CENTER,
            "Social media",
            theme::semibold(13.5),
            palette.text,
        );
        let chev = Rect::from_center_size(
            pos2(row_rect.right() - 20.0, row_rect.center().y),
            Vec2::splat(16.0),
        );
        theme::paint_icon(ui, Icon::ChevronRight, chev, 16.0, palette.secondary);
    }
    if row_resp.clicked() {
        draft.sub_view = EditProfileSubView::SocialMedia;
    }
}

fn social_media_view(app: &mut App, ui: &mut egui::Ui, draft: &mut ProfileEditDraft) {
    let palette = app.palette;
    let (back, close) = subview_header(ui, &palette, "Social media", true);
    if close {
        app.actions.push(Action::CloseDialog);
        return;
    }
    if back {
        draft.sub_view = EditProfileSubView::Main;
        return;
    }
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(
                "Your public profile will show links to social media accounts you add here.",
            )
            .font(theme::regular(13.0))
            .color(palette.secondary),
        )
        .wrap(),
    );
    ui.add_space(14.0);
    for (label, value, hint) in [
        (
            "Instagram",
            &mut draft.socials.instagram,
            "https://instagram.com/...",
        ),
        (
            "TikTok",
            &mut draft.socials.tiktok,
            "https://tiktok.com/@...",
        ),
        (
            "Facebook",
            &mut draft.socials.facebook,
            "https://facebook.com/...",
        ),
        ("X", &mut draft.socials.twitter, "https://x.com/..."),
        (
            "Snapchat",
            &mut draft.socials.snapchat,
            "https://snapchat.com/add/...",
        ),
    ] {
        input_field(ui, &palette, label, value, hint);
        ui.add_space(10.0);
    }
    ui.add_space(8.0);
    let can_save = draft.is_dirty() && !draft.saving;
    let label = if draft.saving { "Saving…" } else { "Save" };
    buttons(ui, |ui| {
        if save_button(ui, &palette, label, can_save) {
            app.actions.push(Action::Studio(StudioAction::SaveProfile));
        }
    });
}

pub fn report_dialog(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(mut draft) = app.studio.report_draft.take() else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    if card_header(ui, &palette, locale, "Report profile", false, true) {
        app.actions.push(Action::CloseDialog);
    }
    if !draft.entity_name.is_empty() {
        theme::text(
            ui,
            format!("Report {}", draft.entity_name),
            theme::regular(13.5),
            palette.secondary,
        );
        ui.add_space(14.0);
    }
    for (code, label) in REPORT_REASONS {
        let selected = draft.reason == code;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if ui.is_rect_visible(rect) {
            if resp.hovered() {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(8), palette.surface_hover);
            }
            let c = pos2(rect.left() + 14.0, rect.center().y);
            let ring = if selected {
                palette.text
            } else {
                palette.secondary
            };
            ui.painter().circle_stroke(c, 8.0, Stroke::new(1.5, ring));
            if selected {
                ui.painter().circle_filled(c, 4.0, palette.text);
            }
            ui.painter().text(
                pos2(rect.left() + 32.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                theme::medium(13.5),
                palette.text,
            );
        }
        if resp.clicked() {
            draft.reason = code.to_string();
        }
    }
    ui.add_space(12.0);
    Frame::new()
        .fill(inset_fill(&palette))
        .stroke(field_outline(&palette))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::TextEdit::multiline(&mut draft.description)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.5))
                    .text_color(palette.text)
                    .hint_text("Additional details (optional)"),
            );
        });
    if let Some(error) = &draft.error {
        ui.add_space(8.0);
        theme::text(ui, error.clone(), theme::regular(12.5), DANGER_TEXT);
    }
    ui.add_space(18.0);
    buttons(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let label = if draft.submitting {
            "Submitting…"
        } else {
            "Submit"
        };
        if save_button(ui, &palette, label, !draft.submitting) {
            app.actions.push(Action::Studio(StudioAction::SubmitReport));
        }
        if confirm_pill(ui, &palette, &gettext(locale, "Cancel"), false).clicked() {
            app.actions.push(Action::CloseDialog);
        }
    });
    app.studio.report_draft = Some(draft);
}

fn input_field(ui: &mut egui::Ui, palette: &Palette, label: &str, value: &mut String, hint: &str) {
    Frame::new()
        .fill(inset_fill(palette))
        .stroke(field_outline(palette))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::text(ui, label, theme::regular(11.5), palette.secondary);
            ui.add_space(2.0);
            ui.add(
                egui::TextEdit::singleline(value)
                    .desired_width(f32::INFINITY)
                    .frame(Frame::NONE)
                    .font(theme::regular(13.5))
                    .text_color(palette.text)
                    .hint_text(hint),
            );
        });
}

fn small_pill(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::semibold(12.5), palette.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let base = if palette.dark {
            PILL_DARK
        } else {
            palette.surface_active
        };
        let fill = if resp.hovered() {
            base.gamma_multiply(1.25)
        } else {
            base
        };
        ui.painter().rect_filled(rect, CornerRadius::same(15), fill);
        ui.painter().galley(
            pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            palette.text,
        );
    }
    resp
}
