//! TIDAL 2.49.0 Studio hub (`Page::Studio`): 3-card creator dashboard
//! combining Profile, Upload, and Insights.

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::api::tidal::studio::{StudioHome, parse_hex_rgb};
use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::model::{Action, Page};
use crate::studio::{DEFAULT_PROFILE_BG, StudioAction};
use crate::theme::{self, Icon, Palette};
use crate::uploads::UploadAction;
use crate::util;

use super::{uploads, widgets};

const CARD_HEIGHT: f32 = 232.0;
const CARD_RADIUS: f32 = 16.0;
const CARD_GAP: f32 = 16.0;
const CARD_PAD: f32 = 22.0;
const CIRCLE_BTN: f32 = 36.0;
const AVATAR_SIZE: f32 = 84.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(super::collection::HERO_TOP);
    let (heading, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let title = "Studio";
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
            p.studio = Some(crate::luna::dom_anchors::StudioPage {
                title: Some((title.to_string(), noted_title)),
                ..Default::default()
            });
        }
    });
    ui.add_space(20.0);

    let home = app.studio.home.get().cloned();
    let avail = ui.available_width().max(260.0);
    let wide = avail >= 820.0;
    if wide {
        let card_w = ((avail - CARD_GAP * 2.0) / 3.0).max(240.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            profile_card(app, ui, card_w, home.as_ref());
            upload_card(app, ui, card_w, home.as_ref());
            insights_card(app, ui, card_w, home.as_ref());
        });
    } else {
        ui.spacing_mut().item_spacing.y = CARD_GAP;
        profile_card(app, ui, avail, home.as_ref());
        upload_card(app, ui, avail, home.as_ref());
        insights_card(app, ui, avail, home.as_ref());
    }
    let page_rect = Rect::from_min_max(heading.min, pos2(heading.right(), ui.cursor().top()));
    let noted_page = super::plugin_dom::rect(page_rect);
    super::plugin_dom::note(|f| {
        if let Some(s) = f.page.as_mut().and_then(|p| p.studio.as_mut()) {
            s.rect = noted_page;
        }
    });
}

fn card_surface(palette: &Palette) -> Color32 {
    if palette.tidal_dark() {
        Color32::from_rgb(0x14, 0x14, 0x14)
    } else {
        palette.panel
    }
}

fn studio_card_radius() -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(CARD_RADIUS as u8), |nt| {
        CornerRadius::same(nt.corners.card.clamp(0.0, 255.0).round() as u8)
    })
}

fn paint_card_border(ui: &egui::Ui, rect: Rect, radius: CornerRadius) {
    if let Some(stroke) = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
    {
        ui.painter()
            .rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    }
}

fn profile_tint(palette: &Palette, home: Option<&StudioHome>) -> (Color32, Color32) {
    let hex = home
        .and_then(|h| h.background_color.as_deref())
        .unwrap_or(DEFAULT_PROFILE_BG);
    let bg = parse_hex_rgb(hex)
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or_else(|| {
            if palette.dark {
                Color32::from_rgb(0x58, 0x47, 0x52)
            } else {
                palette.surface_hover
            }
        });
    let fg = home
        .and_then(|h| h.foreground_color.as_deref())
        .and_then(parse_hex_rgb)
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or_else(|| {
            let luma = 0.2126 * f32::from(bg.r())
                + 0.7152 * f32::from(bg.g())
                + 0.0722 * f32::from(bg.b());
            if luma > 155.0 {
                Color32::BLACK
            } else {
                Color32::WHITE
            }
        });
    (bg, fg)
}

fn circle_icon_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    icon: Icon,
    icon_color: Color32,
    fills: (Color32, Color32),
    label: &str,
) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let bg = if response.hovered() { fills.1 } else { fills.0 };
        ui.painter()
            .circle_filled(rect.center(), rect.width() / 2.0, bg);
        theme::paint_icon(ui, icon, rect, 16.0, icon_color);
    }
    theme::focus_ring(ui, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn record_dot_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    fill: Color32,
    hover_fill: Color32,
) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Record"));
    if ui.is_rect_visible(rect) {
        let bg = if response.hovered() { hover_fill } else { fill };
        ui.painter()
            .circle_filled(rect.center(), rect.width() / 2.0, bg);
        ui.painter()
            .circle_filled(rect.center(), 4.5, Color32::from_rgb(0xE5, 0x39, 0x35));
    }
    theme::focus_ring(ui, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn profile_card(app: &mut App, ui: &mut egui::Ui, width: f32, home: Option<&StudioHome>) {
    let palette = app.palette;
    // The profile's colour and counts wait for TIDAL's answer rather than
    // standing in as a colour and zeros it would then replace.
    let (bg, fg) = match home {
        Some(_) => profile_tint(&palette, home),
        None => (card_surface(&palette), palette.text),
    };
    let secondary = fg.gamma_multiply(0.75);
    let (rect, card_resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    card_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Profile"));

    let edit_rect = Rect::from_min_size(
        pos2(
            rect.right() - CARD_PAD - CIRCLE_BTN * 2.0 - 8.0,
            rect.top() + CARD_PAD,
        ),
        Vec2::splat(CIRCLE_BTN),
    );
    let open_rect = Rect::from_min_size(
        pos2(rect.right() - CARD_PAD - CIRCLE_BTN, rect.top() + CARD_PAD),
        Vec2::splat(CIRCLE_BTN),
    );

    let avatar_rect = Rect::from_min_size(
        pos2(rect.left() + CARD_PAD, rect.top() + CARD_PAD),
        Vec2::splat(AVATAR_SIZE),
    );
    let avatar_url = home.and_then(|h| h.avatar_url.clone()).or_else(|| {
        app.user
            .as_ref()
            .and_then(|u| pick_image(&u.images, app.art_px(AVATAR_SIZE)).map(str::to_string))
    });
    let name = home
        .map(|h| h.display_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| app.user_display_name());
    let noted_theme = super::plugin_dom::rect(rect);
    let noted_avatar = super::plugin_dom::rect(avatar_rect);
    let noted_open = super::plugin_dom::rect(open_rect);
    super::plugin_dom::note(|f| {
        if let Some(s) = f.page.as_mut().and_then(|p| p.studio.as_mut()) {
            s.theme_rect = noted_theme;
            s.avatar = Some((avatar_url.clone(), noted_avatar));
            s.view_profile = Some((name.clone(), noted_open));
        }
    });

    if ui.is_rect_visible(rect) {
        let hover_bg = if card_resp.hovered() {
            crate::motion::blend(bg, fg, 0.05)
        } else {
            bg
        };
        let radius = studio_card_radius();
        ui.painter().rect_filled(rect, radius, hover_bg);
        paint_card_border(ui, rect, radius);

        widgets::paint_cover(
            ui,
            &palette,
            avatar_url.as_deref(),
            avatar_rect,
            AVATAR_SIZE / 2.0,
            Icon::User,
            Some(app.backend.art()),
        );

        let counts = home.map(|h| (h.followers, h.following)).or_else(|| {
            app.user_id()
                .and_then(|id| app.profiles.get(id))
                .and_then(|p| p.get())
                .map(|p| {
                    (
                        u64::from(p.followers.unwrap_or(0)),
                        u64::from(p.following.unwrap_or(0)),
                    )
                })
        });
        let subtitle = counts.map_or_else(String::new, |(followers, following)| {
            format!(
                "{} · {} following",
                ngettext(
                    app.locale,
                    "{count} follower",
                    "{count} followers",
                    u32::try_from(followers).unwrap_or(u32::MAX)
                )
                .replace("{count}", &util::format_compact_count(followers)),
                util::format_compact_count(following),
            )
        });
        let text_w = (rect.width() - CARD_PAD * 2.0).max(40.0);
        let name_galley = widgets::ellipsized(ui, &name, theme::bold(17.0), fg, text_w, 1);
        let sub_galley =
            widgets::ellipsized(ui, &subtitle, theme::regular(13.0), secondary, text_w, 1);
        let sub_y = rect.bottom() - CARD_PAD - sub_galley.size().y;
        let name_y = sub_y - 4.0 - name_galley.size().y;
        ui.painter()
            .galley(pos2(rect.left() + CARD_PAD, name_y), name_galley, fg);
        ui.painter()
            .galley(pos2(rect.left() + CARD_PAD, sub_y), sub_galley, secondary);
    }

    let btn_fill = Color32::from_black_alpha(64);
    let btn_hover = Color32::from_black_alpha(110);
    let edit_resp = circle_icon_button(
        ui,
        edit_rect,
        ui.id().with("studio-profile-edit"),
        Icon::Pencil,
        fg,
        (btn_fill, btn_hover),
        "Edit profile",
    );
    let open_resp = circle_icon_button(
        ui,
        open_rect,
        ui.id().with("studio-profile-open"),
        Icon::ArrowRight,
        fg,
        (btn_fill, btn_hover),
        "View profile",
    );

    if edit_resp.clicked() {
        app.actions.push(Action::OpenEditProfile);
    } else if open_resp.clicked() || card_resp.clicked() {
        if let Some(artist_id) = home.map(|h| h.artist_id).filter(|&id| id > 0) {
            app.actions
                .push(Action::Open(Page::Artist(artist_id.to_string())));
        } else if let Some(user_id) = app.user_id().map(str::to_string) {
            app.actions.push(Action::Open(Page::Profile(user_id)));
        }
    }
}

fn upload_card(app: &mut App, ui: &mut egui::Ui, width: f32, home: Option<&StudioHome>) {
    let palette = app.palette;
    let bg = card_surface(&palette);
    let (rect, card_resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    card_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Upload"));
    let noted_uploads = super::plugin_dom::rect(rect);
    super::plugin_dom::note(|f| {
        if let Some(s) = f.page.as_mut().and_then(|p| p.studio.as_mut()) {
            s.uploads_tile = noted_uploads;
        }
    });

    let rec_rect = Rect::from_min_size(
        pos2(
            rect.right() - CARD_PAD - CIRCLE_BTN * 2.0 - 8.0,
            rect.top() + CARD_PAD,
        ),
        Vec2::splat(CIRCLE_BTN),
    );
    let add_rect = Rect::from_min_size(
        pos2(rect.right() - CARD_PAD - CIRCLE_BTN, rect.top() + CARD_PAD),
        Vec2::splat(CIRCLE_BTN),
    );

    let album_count = home
        .map(|h| h.upload_album_count)
        .filter(|&n| n > 0)
        .unwrap_or_else(|| app.uploads.cards().len() as u64);
    let folder_count = app
        .studio
        .root_listing
        .get()
        .map_or(0, |listing| listing.folders.len());
    let album_part = ngettext(
        app.locale,
        "{count} album",
        "{count} albums",
        u32::try_from(album_count).unwrap_or(u32::MAX),
    )
    .replace("{count}", &album_count.to_string());
    let subtitle = if folder_count > 0 {
        let folder_word = if folder_count == 1 {
            "folder"
        } else {
            "folders"
        };
        format!("{folder_count} {folder_word} · {album_part}")
    } else {
        album_part
    };

    let mut covers: Vec<Option<String>> = home
        .map(|h| {
            h.upload_preview_covers
                .iter()
                .take(4)
                .map(|url| Some(url.clone()))
                .collect()
        })
        .unwrap_or_default();
    if covers.is_empty() {
        covers = app
            .uploads
            .cards()
            .into_iter()
            .take(4)
            .map(|c| c.cover)
            .collect();
    }

    if ui.is_rect_visible(rect) {
        let fill = if card_resp.hovered() {
            palette.surface_hover
        } else {
            bg
        };
        let radius = studio_card_radius();
        ui.painter().rect_filled(rect, radius, fill);
        paint_card_border(ui, rect, radius);

        let title_galley = ui.painter().layout_no_wrap(
            gettext(app.locale, "Upload").into_owned(),
            theme::bold(17.0),
            palette.text,
        );
        let sub_galley =
            ui.painter()
                .layout_no_wrap(subtitle, theme::regular(13.0), palette.secondary);
        ui.painter().galley(
            pos2(rect.left() + CARD_PAD, rect.top() + CARD_PAD),
            title_galley,
            palette.text,
        );
        ui.painter().galley(
            pos2(rect.left() + CARD_PAD, rect.top() + CARD_PAD + 22.0),
            sub_galley,
            palette.secondary,
        );

        let tile_gap = 10.0;
        let inner_w = (rect.width() - CARD_PAD * 2.0).max(80.0);
        let max_tiles: usize = if inner_w < 400.0 { 3 } else { 4 };
        let max_tile = if max_tiles == 3 { 112.0 } else { 96.0 };
        let tile = ((inner_w - tile_gap * (max_tiles - 1) as f32) / max_tiles as f32)
            .clamp(48.0, max_tile);
        let row_y = rect.bottom() - CARD_PAD - tile;
        for (i, cover) in covers.iter().take(max_tiles).enumerate() {
            let x = rect.left() + CARD_PAD + i as f32 * (tile + tile_gap);
            let tile_rect = Rect::from_min_size(pos2(x, row_y), Vec2::splat(tile));
            match cover.as_deref() {
                Some(url) if !url.is_empty() => widgets::paint_cover(
                    ui,
                    &palette,
                    Some(url),
                    tile_rect,
                    6.0,
                    Icon::Disc,
                    Some(app.backend.art()),
                ),
                _ => uploads::paint_placeholder(ui, tile_rect, false),
            }
        }
    }

    let btn_fill = if palette.tidal_dark() {
        Color32::from_white_alpha(20)
    } else {
        palette.surface_active
    };
    let btn_hover = if palette.tidal_dark() {
        Color32::from_white_alpha(38)
    } else {
        palette.outline
    };
    let rec_resp = record_dot_button(
        ui,
        rec_rect,
        ui.id().with("studio-upload-record"),
        btn_fill,
        btn_hover,
    );
    let add_resp = circle_icon_button(
        ui,
        add_rect,
        ui.id().with("studio-upload-add"),
        Icon::Plus,
        palette.text,
        (btn_fill, btn_hover),
        "Add",
    );

    widgets::menu_popup(&add_resp)
        .frame(widgets::menu_frame(&palette))
        .align(egui::RectAlign::BOTTOM_END)
        .gap(6.0)
        .show(|ui| {
            ui.set_width(180.0);
            if widgets::menu_item(ui, &palette, Some(Icon::FolderPlus), "Create folder") {
                app.actions
                    .push(Action::Studio(StudioAction::CreateRootFolder));
            }
            if widgets::menu_item(
                ui,
                &palette,
                Some(Icon::ArrowUp),
                &gettext(app.locale, "Upload"),
            ) {
                app.actions.push(Action::Upload(UploadAction::Pick));
            }
        });

    if rec_resp.clicked() {
        app.actions.push(Action::Studio(StudioAction::OpenRecord));
    } else if card_resp.clicked() && !add_resp.hovered() && !rec_resp.hovered() {
        app.actions.push(Action::Open(Page::Uploads));
    }
}

fn insights_card(app: &mut App, ui: &mut egui::Ui, width: f32, home: Option<&StudioHome>) {
    let palette = app.palette;
    let bg = card_surface(&palette);
    let (rect, card_resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    card_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Insights"));
    let noted_stats = super::plugin_dom::rect(rect);
    super::plugin_dom::note(|f| {
        if let Some(s) = f.page.as_mut().and_then(|p| p.studio.as_mut()) {
            s.stats_card = noted_stats;
        }
    });

    let open_rect = Rect::from_min_size(
        pos2(rect.right() - CARD_PAD - CIRCLE_BTN, rect.top() + CARD_PAD),
        Vec2::splat(CIRCLE_BTN),
    );
    let subtitle = home.map_or_else(String::new, |h| {
        format!(
            "{} streams in the last 28 days",
            util::format_compact_count(h.streams_28d)
        )
    });

    if ui.is_rect_visible(rect) {
        let fill = if card_resp.hovered() {
            palette.surface_hover
        } else {
            bg
        };
        let radius = studio_card_radius();
        ui.painter().rect_filled(rect, radius, fill);
        paint_card_border(ui, rect, radius);

        let title_galley =
            ui.painter()
                .layout_no_wrap("Insights".into(), theme::bold(17.0), palette.text);
        let sub_galley =
            ui.painter()
                .layout_no_wrap(subtitle, theme::regular(13.0), palette.secondary);
        ui.painter().galley(
            pos2(rect.left() + CARD_PAD, rect.top() + CARD_PAD),
            title_galley,
            palette.text,
        );
        ui.painter().galley(
            pos2(rect.left() + CARD_PAD, rect.top() + CARD_PAD + 22.0),
            sub_galley,
            palette.secondary,
        );

        let chart_rect = Rect::from_min_max(
            pos2(rect.left() + 4.0, rect.bottom() - 78.0),
            pos2(rect.right() - 4.0, rect.bottom() - 10.0),
        );
        if let Some(home) = home {
            paint_sparkline(
                ui.painter(),
                chart_rect,
                &home.streams_28d_series,
                palette.text,
            );
        }
    }

    let btn_fill = if palette.tidal_dark() {
        Color32::from_white_alpha(20)
    } else {
        palette.surface_active
    };
    let btn_hover = if palette.tidal_dark() {
        Color32::from_white_alpha(38)
    } else {
        palette.outline
    };
    let open_resp = circle_icon_button(
        ui,
        open_rect,
        ui.id().with("studio-insights-open"),
        Icon::ArrowRight,
        palette.text,
        (btn_fill, btn_hover),
        "View insights",
    );

    if open_resp.clicked() || card_resp.clicked() {
        app.actions.push(Action::Open(Page::Insights));
    }
}

pub(crate) fn paint_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    series: &[crate::api::tidal::studio::InsightPoint],
    color: Color32,
) {
    let max_plays = series.iter().map(|p| p.plays).max().unwrap_or(0);
    if series.len() < 2 || max_plays == 0 {
        painter.line_segment(
            [
                pos2(rect.left(), rect.bottom()),
                pos2(rect.right(), rect.bottom()),
            ],
            Stroke::new(1.5, color),
        );
        return;
    }
    let step = rect.width() / (series.len() - 1) as f32;
    let pts: Vec<egui::Pos2> = series
        .iter()
        .enumerate()
        .map(|(i, point)| {
            let x = rect.left() + i as f32 * step;
            let t = point.plays as f32 / max_plays as f32;
            let y = rect.bottom() - t * (rect.height() - 4.0);
            pos2(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.5, color)));
}
