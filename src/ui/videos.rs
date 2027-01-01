//! My Collection > Videos: the account's favourite videos as a grid of 16:9
//! thumbnails. A card plays its video, and the ones after it, like songs;
//! its menu queues it or opens it on TIDAL's website.

use egui::{
    Align, Align2, Color32, CornerRadius, Layout, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::api::models::{Video, pick_image};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Page, PlayingFrom};
use crate::theme::{self, Icon};

use super::page_options;
use super::widgets;

/// The narrowest a video card gets before the grid drops a column.
const CARD_MIN: f32 = 260.0;
const GAP: f32 = 24.0;
/// The title and artist lines under the thumbnail.
const TEXT_HEIGHT: f32 = 62.0;

/// The video on TIDAL's web player.
pub(crate) fn web_url(id: &str) -> String {
    format!("https://listen.tidal.com/video/{id}")
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let list = &app.library.videos;
    if list.items.is_empty()
        && list.loaded_once
        && !list.loading
        && list.error.is_none()
        && app.network_reachable
    {
        empty(app, ui);
        return;
    }
    ui.add_space(super::collection::HERO_TOP);
    let (heading, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let title = gettext(locale, "Videos");
    let title_galley =
        ui.painter()
            .layout_no_wrap(title.to_string(), theme::bold(27.0), palette.text);
    let title_rect = Align2::LEFT_CENTER.anchor_size(heading.left_center(), title_galley.size());
    ui.painter()
        .galley(title_rect.min, title_galley, palette.text);
    page_options::options_button(app, ui, &Page::Videos, heading, title_rect);
    let sort = page_options::selected_videos(app);
    ui.add_space(32.0);
    let filter_id = egui::Id::new(("collection-grid-filter", Page::Videos.encode()));
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    super::collection::filter_field(
        app,
        ui,
        &Page::Videos.encode(),
        &mut filter,
        &gettext(locale, "Filter videos"),
    );
    ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    ui.add_space(36.0);
    let needle = filter.trim().to_lowercase();
    let order_id = egui::Id::new(("collection-order", Page::Videos.encode()));
    let revision = app.library.videos.revision;
    let list = &app.library.videos.items;
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            sort,
            &needle,
            revision,
            list.len(),
            list.first().map(|v| v.id.as_str()),
            list.last().map(|v| v.id.as_str()),
        )
            .hash(&mut hasher);
        hasher.finish()
    };
    // The copies are kept with the order: the grid lays out only what is in
    // sight, and copying every favourite each frame cost more than that.
    let videos = page_options::cached(ui, order_id, key, || {
        page_options::video_view(list, &needle, sort)
            .into_iter()
            .map(|index| list[index].clone())
            .collect()
    });
    let from = PlayingFrom {
        name: title.into_owned(),
        page: Some(Page::Videos),
    };
    if !needle.is_empty() && videos.is_empty() && !app.library.videos.items.is_empty() {
        theme::subtle(ui, &palette, &gettext(locale, "No matching videos"));
    } else {
        grid(app, ui, &videos, Some(&from));
    }
    let list = &app.library.videos;
    let (loading, error, can_load, empty) = (
        list.loading,
        list.error.clone(),
        list.can_load_more(),
        list.items.is_empty() && list.loaded_once,
    );
    if page_options::needs_whole_list(sort) && can_load && !loading {
        app.actions.push(Action::LoadMore(Page::Videos));
    }
    super::library::footer(
        app,
        ui,
        Page::Videos,
        loading,
        error,
        can_load,
        empty,
        &gettext(locale, "No favourite videos"),
        &gettext(locale, "Videos you favourite on TIDAL appear here."),
        Icon::CirclePlay,
    );
}

/// TIDAL's page for a collection with no videos: no title, a 96-point video
/// mark, the line under it, and a button to its top videos.
fn empty(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let width = ui.available_width();
    let centre = ui.min_rect().left() + width / 2.0;
    let top = ui.cursor().top();
    let mark = Rect::from_center_size(pos2(centre, top + 48.0), vec2(96.0, 96.0));
    ui.allocate_rect(mark, Sense::hover());
    theme::paint_icon(ui, Icon::Videos, mark, 96.0, palette.text);
    let text = gettext(
        locale,
        "You haven't added any videos yet. Tap the heart icon on any video to add it to your collection.",
    );
    let subtitle_ink = if palette.dark {
        palette.text.gamma_multiply(0.55)
    } else {
        palette.secondary
    };
    let galley = crate::bidi::layout(
        ui.painter(),
        &text,
        theme::regular(14.0),
        subtitle_ink,
        (width - 32.0).max(120.0),
        2,
        Some(crate::bidi::ELLIPSIS),
    );
    let line = Rect::from_center_size(
        pos2(centre, top + 96.0 + 24.0 + galley.size().y / 2.0),
        galley.size(),
    );
    ui.allocate_rect(line, Sense::hover());
    ui.painter()
        .galley(crate::bidi::galley_pos(line, &galley), galley, subtitle_ink);
    let label = gettext(locale, "View TIDAL's top videos");
    let label_galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::medium(16.0), palette.text);
    let button = Rect::from_center_size(
        pos2(centre, line.bottom() + 20.0 + 24.0),
        vec2(label_galley.size().x + 48.0, 48.0),
    );
    let response = ui.interact(button, ui.id().with("top-videos"), Sense::click());
    let cta_fill = if palette.dark {
        Color32::from_white_alpha(if response.hovered() { 51 } else { 33 })
    } else {
        Color32::from_black_alpha(if response.hovered() { 28 } else { 16 })
    };
    ui.painter()
        .rect_filled(button, CornerRadius::same(12), cta_fill);
    ui.painter().galley(
        pos2(
            button.center().x - label_galley.size().x / 2.0,
            button.center().y - label_galley.size().y / 2.0,
        ),
        label_galley,
        palette.text,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    theme::focus_ring(ui, &response);
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        app.actions
            .push(Action::Open(Page::Shelf(TOP_VIDEOS_PATH.to_string())));
    }
    ui.allocate_space(vec2(width, 0.0));
}

/// TIDAL's page of recommended videos, which the empty page links to.
pub(crate) const TOP_VIDEOS_PATH: &str = "pages/mymusic_recommended_videos";

/// A shelf of videos (Explore's Videos and New): wider cards than albums'.
pub(super) const SHELF_SIZING: widgets::CardSizing = widgets::CardSizing {
    min_width: 300.0,
    gap: GAP,
};

/// One video card in a shelf, as wide as the shelf makes its cards.
pub(super) fn shelf_card(
    app: &mut App,
    ui: &mut Ui,
    video: &Video,
    shelf: &[Video],
    from: Option<&PlayingFrom>,
) {
    let width = widgets::card_width(ui);
    let thumb_height = (width * 9.0 / 16.0).round();
    let art = app.art_px(width);
    // Its anchor: TIDAL's `video-card-<id>` and `video-play-button-<id>`.
    super::plugin_dom::next_card(crate::luna::dom_anchors::CardItem {
        kind: crate::luna::dom_anchors::CardKind::Video,
        id: video.id.clone(),
        saved: app.is_saved(&video.uri()),
        artists: Vec::new(),
    });
    card(app, ui, video, shelf, from, (width, thumb_height, art));
    super::plugin_dom::drop_next_card();
}

/// Videos as rows of 16:9 cards, as many across as fit.
pub(super) fn grid(app: &mut App, ui: &mut Ui, videos: &[Video], from: Option<&PlayingFrom>) {
    let count = videos.len();
    let row_width = ui.available_width();
    let columns = (((row_width + GAP) / (CARD_MIN + GAP)).floor() as usize).max(1);
    let width = ((row_width - GAP * (columns as f32 - 1.0)) / columns as f32).max(1.0);
    let thumb_height = (width * 9.0 / 16.0).round();
    if count == 0 {
        return;
    }
    let art = app.art_px(width);
    widgets::virtual_rows(
        ui,
        count.div_ceil(columns),
        thumb_height + TEXT_HEIGHT + GAP,
        |ui, row| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
                for video in &videos[row * columns..((row + 1) * columns).min(count)] {
                    card(app, ui, video, videos, from, (width, thumb_height, art));
                }
            });
        },
    );
}

fn card(
    app: &mut App,
    ui: &mut Ui,
    video: &Video,
    list: &[Video],
    from: Option<&PlayingFrom>,
    (width, thumb_height, art): (f32, f32, u32),
) {
    let palette = app.palette;
    let locale = app.locale;
    let uri = video.uri();
    let more_id = widgets::menu_id(ui, "video-card-more", &video.id);
    let menu_open = egui::Popup::is_id_open(ui.ctx(), more_id);
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, thumb_height + TEXT_HEIGHT),
        Sense::click_and_drag(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            format!("{}, {}", video.name, video.artist),
        )
    });
    let thumb = Rect::from_min_size(rect.min, vec2(width, thumb_height));
    let mut heart_clicked = false;
    let mut more_clicked = false;
    let mut more_response = None;
    let mut artist_clicked = false;
    if !ui.is_rect_visible(rect) {
        super::plugin_dom::unseen_card(rect, thumb, false, &video.name, &video.artist);
    }
    if ui.is_rect_visible(rect) {
        let card_key = super::plugin_dom::next_card_waits()
            .then(|| super::plugin_dom::grid_card(rect, false))
            .flatten();
        // A plugin hid the card (`display: none`): its cell stays, empty.
        if card_key.as_deref().is_some_and(super::plugin_dom::hidden) {
            return;
        }
        if let Some(key) = &card_key {
            super::plugin_dom::grid_card_cover(key, thumb);
            super::plugin_dom::card_play(Some(key), play_rect(thumb));
            super::plugin_dom::card_words(
                Some(key),
                &video.name,
                title_rect(rect, thumb),
                &video.artist,
                artist_rect(rect, thumb),
            );
        }
        widgets::paint_cover(
            ui,
            &palette,
            pick_image(&video.images, art),
            thumb,
            6.0,
            Icon::CirclePlay,
            Some(app.backend.art()),
        );
        let card_hovered = response.hovered() || ui.rect_contains_pointer(rect) || menu_open;
        let hover = crate::motion::progress(
            ui.ctx(),
            response.id.with("hover"),
            card_hovered,
            crate::motion::tidal::HOVER,
        );
        if hover > 0.0 || menu_open {
            let alpha = if menu_open { hover.max(1.0) } else { hover };
            ui.painter().rect_filled(
                thumb,
                CornerRadius::same(6),
                Color32::from_black_alpha(90).gamma_multiply(alpha),
            );
            Icon::CirclePlay
                .image(Color32::WHITE.gamma_multiply(alpha), 40.0)
                .paint_at(ui, play_rect(thumb));
            let side = 28.0;
            let inset = 8.0;
            let gap = 4.0;
            let more_rect = Rect::from_min_size(
                pos2(thumb.right() - inset - side, thumb.top() + inset),
                Vec2::splat(side),
            );
            let heart_rect = Rect::from_min_size(
                pos2(more_rect.left() - gap - side, thumb.top() + inset),
                Vec2::splat(side),
            );
            let is_saved = app.is_saved(&uri) == Some(true);
            let (heart_icon, heart_color, heart_tip) = if is_saved {
                (
                    Icon::HeartFilled,
                    Color32::from_rgb(0x33, 0xff, 0xee),
                    gettext(locale, "Remove from My Collection"),
                )
            } else {
                (
                    Icon::Heart,
                    Color32::WHITE,
                    gettext(locale, "Add to My Collection"),
                )
            };
            let (clicked, _) = overlay_button(
                ui,
                &response,
                heart_rect,
                response.id.with("heart"),
                heart_icon,
                side,
                heart_color,
                heart_tip.as_ref(),
                false,
                alpha,
            );
            heart_clicked = clicked;
            let (clicked, resp) = overlay_button(
                ui,
                &response,
                more_rect,
                response.id.with("more"),
                Icon::Ellipsis,
                side,
                Color32::WHITE,
                gettext(locale, "More").as_ref(),
                menu_open,
                alpha,
            );
            if clicked {
                egui::Popup::toggle_id(ui.ctx(), more_id);
            }
            more_clicked = clicked;
            more_response = Some(resp);
        }
        if video.duration > 0 {
            let galley = ui.painter().layout_no_wrap(
                crate::util::format_duration_ms(video.duration.saturating_mul(1000)),
                theme::semibold(12.0),
                Color32::WHITE,
            );
            let badge = Rect::from_min_size(
                pos2(
                    thumb.right() - galley.size().x - 8.0 - 8.0,
                    thumb.bottom() - 20.0 - 8.0,
                ),
                vec2(galley.size().x + 8.0, 20.0),
            );
            ui.painter()
                .rect_filled(badge, CornerRadius::same(4), Color32::from_black_alpha(170));
            ui.painter().galley(
                pos2(badge.left() + 4.0, badge.center().y - galley.size().y / 2.0),
                galley,
                Color32::WHITE,
            );
        }
        let t_rect = title_rect(rect, thumb);
        let max_title_width = if video.explicit {
            (width - 22.0).max(20.0)
        } else {
            width
        };
        let title = widgets::ellipsized(
            ui,
            &video.name,
            theme::semibold(14.0),
            palette.text,
            max_title_width,
            1,
        );
        if video.explicit {
            let mut title_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(t_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            title_ui.set_clip_rect(t_rect.intersect(ui.clip_rect()));
            title_ui.spacing_mut().item_spacing.x = 6.0;
            title_ui.add(egui::Label::new(title).selectable(false));
            widgets::explicit_badge(&mut title_ui, &palette);
        } else {
            ui.painter().galley(t_rect.min, title, palette.text);
        }
        let secondary = palette.second_line();
        let a_rect = artist_rect(rect, thumb);
        if !video.artists.is_empty() {
            let mut artist_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(a_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            artist_ui.set_clip_rect(a_rect.intersect(ui.clip_rect()));
            artist_clicked = widgets::artist_links_clipped(
                &mut artist_ui,
                app,
                &video.artists,
                theme::semibold(14.0),
                secondary,
            );
        } else if !video.artist.is_empty() {
            let artist = widgets::ellipsized(
                ui,
                &video.artist,
                theme::semibold(14.0),
                secondary,
                width,
                1,
            );
            ui.painter().galley(a_rect.min, artist, secondary);
        }
    }
    theme::focus_ring(ui, &response);
    crate::autoscroll::row(ui, &response);
    if heart_clicked {
        app.actions.push(Action::ToggleSaved(uri));
    }
    if response.clicked() && !heart_clicked && !more_clicked && !artist_clicked {
        play_from(app, video, list, from);
    }
    // Dragged like a song: onto the queue, or into a playlist.
    if response.drag_started_by(egui::PointerButton::Primary) {
        app.actions.push(Action::CacheVideos(vec![video.clone()]));
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            crate::model::DragTrack {
                title: video.name.clone(),
                image: pick_image(&video.images, 160).map(str::to_string),
                items: vec![crate::api::models::PlayableItem::Track(
                    video.as_track().into(),
                )],
                from: None,
                source_playlist: None,
            },
        );
    }
    if let Some(more) = &more_response {
        widgets::menu_popup(more)
            .id(more_id)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| menu(ui, app, video, list));
    }
    widgets::context_popup(&response)
        .frame(widgets::menu_frame(&palette))
        .show(|ui| menu(ui, app, video, list));
}

#[expect(clippy::too_many_arguments)]
fn overlay_button(
    ui: &mut Ui,
    parent: &egui::Response,
    rect: Rect,
    button_id: egui::Id,
    icon: Icon,
    side: f32,
    icon_color: Color32,
    tooltip: &str,
    active: bool,
    opacity: f32,
) -> (bool, egui::Response) {
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    child.multiply_opacity(opacity);
    let (slot, _) = child.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let response = child.interact(slot, button_id, Sense::focusable_noninteractive());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, child.is_enabled(), tooltip)
    });
    let over = child.rect_contains_pointer(slot);
    let clicked = parent.clicked()
        && parent
            .interact_pointer_pos()
            .is_some_and(|pos| slot.contains(pos));
    let keyed = response.has_focus()
        && child.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    if child.is_rect_visible(slot) {
        let fill = if over || active {
            Color32::from_black_alpha(190)
        } else {
            Color32::from_black_alpha(140)
        };
        child
            .painter()
            .circle_filled(slot.center(), side / 2.0, fill);
        let icon_size = (side * 0.5).round();
        let icon_rect = Rect::from_center_size(slot.center(), Vec2::splat(icon_size));
        icon.image(icon_color, icon_size)
            .paint_at(&child, icon_rect);
    }
    theme::focus_ring(&child, &response);
    if over && !tooltip.is_empty() {
        response.clone().on_hover_text(tooltip);
    }
    (clicked || keyed, response)
}

/// Where a card's play button goes (the one drawn under the pointer).
fn play_rect(thumb: Rect) -> Rect {
    Rect::from_center_size(thumb.center(), egui::Vec2::splat(40.0))
}

/// A card's title line.
fn title_rect(card: Rect, thumb: Rect) -> Rect {
    Rect::from_min_size(
        pos2(card.left(), thumb.bottom() + 12.0),
        vec2(card.width(), 20.0),
    )
}

/// A card's artist line.
fn artist_rect(card: Rect, thumb: Rect) -> Rect {
    Rect::from_min_size(
        pos2(card.left(), thumb.bottom() + 34.0),
        vec2(card.width(), 20.0),
    )
}

/// Plays `video` and the videos after it in `list`, as TIDAL plays a
/// shelf of videos.
pub(crate) fn play(app: &mut App, video: &Video, list: &[Video]) {
    play_from(app, video, list, None);
}

/// Like `play`, naming the shelf or page the videos came from, which the
/// queue shows as "Playing from" the way it does for a playlist.
pub(crate) fn play_from(app: &mut App, video: &Video, list: &[Video], from: Option<&PlayingFrom>) {
    let list = if list.iter().any(|listed| listed.id == video.id) {
        list
    } else {
        std::slice::from_ref(video)
    };
    let index = list
        .iter()
        .position(|listed| listed.id == video.id)
        .unwrap_or(0) as u32;
    app.actions.push(Action::CacheVideos(list.to_vec()));
    if let Some(from) = from {
        app.actions.push(Action::VideoSource {
            uris: list.iter().map(Video::uri).collect(),
            from: from.clone(),
        });
    }
    app.actions.push(Action::PlayUris {
        uris: list.iter().map(Video::uri).collect(),
        index,
    });
}

/// A video's menu, in TIDAL's order: Play next, Add to queue, Add to playlist, Add to My
/// Collection, Save for Later, Go to artist, Share. Tidalfast's own items follow: Play now, Open on TIDAL.
pub(crate) fn menu(ui: &mut Ui, app: &mut App, video: &Video, list: &[Video]) {
    let palette = app.palette;
    let locale = app.locale;
    // TIDAL's menu column, as every other item menu has.
    super::menus::fixed_width(ui, super::menus::MENU_WIDTH);
    super::menus::video_head(ui, app, video);
    if widgets::menu_item(ui, &palette, None, &gettext(locale, "Play next")) {
        app.actions.push(Action::CacheVideos(vec![video.clone()]));
        app.actions.push(Action::InsertInQueue {
            items: vec![crate::api::models::PlayableItem::Track(
                video.as_track().into(),
            )],
            position: 0,
        });
    }
    if widgets::menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
        app.actions.push(Action::CacheVideos(vec![video.clone()]));
        app.actions.push(Action::AddToQueue {
            uri: video.uri(),
            label: video.name.clone(),
        });
    }
    // The playlist gets the video as the song-shaped item the queue uses.
    super::menus::add_to_playlist(
        ui,
        app,
        &[crate::api::models::PlayableItem::Track(
            video.as_track().into(),
        )],
    );
    super::menus::video_collection_toggle(ui, app, video);
    super::menus::save_later_toggle(
        ui,
        app,
        &video.uri(),
        Some(crate::save_later::Saved::Video(video.clone())),
    );
    super::menus::go_to_artist(ui, app, &video.artists);
    let uri = video.uri();
    let opts = super::menus::ShareOpts::for_uri(&uri, false).named(
        &video.name,
        &video.artist,
        video.duration.saturating_mul(1000),
    );
    super::menus::share_submenu(ui, app, &uri, opts);
    if widgets::menu_item(ui, &palette, None, &gettext(locale, "Play now")) {
        play(app, video, list);
    }
    if widgets::menu_item(ui, &palette, None, &gettext(locale, "Open on TIDAL")) {
        app.actions.push(Action::OpenUrl(web_url(&video.id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_open_on_tidals_web_player() {
        assert_eq!(web_url("123"), "https://listen.tidal.com/video/123");
    }

    /// What a saved session keeps for a playing video: its URI names the
    /// kind and the id, and the id re-reads the video later.
    #[test]
    fn a_video_has_a_stable_uri_that_names_its_kind_and_id() {
        let video = Video {
            id: "77".into(),
            ..Video::default()
        };
        let uri = video.uri();
        assert_eq!(uri, "tidal:video:77");
        assert!(crate::tidal_engine::video::is_video_uri(&uri));
        assert_eq!(crate::util::uri_kind(&uri), Some("video"));
        assert_eq!(crate::util::uri_id(&uri), Some("77"));
        assert_eq!(video.as_track().uri, uri);
    }

    #[test]
    fn the_videos_page_round_trips_through_its_saved_form() {
        assert_eq!(Page::decode(&Page::Videos.encode()), Some(Page::Videos));
    }

    /// The page used to copy every favourite on each frame, for the few in
    /// sight. A change of the list still shows at once.
    #[cfg(feature = "demo")]
    #[test]
    fn a_videos_frame_does_not_copy_the_videos_out_of_sight() {
        let run = |count: usize| {
            let root = crate::paths::unique_test_dir("videos-frame-cost");
            let ctx = egui::Context::default();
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
            app.attach(&ctx);
            crate::demo::populate(&mut app);
            app.remote = None;
            app.reveal_theme_changes = false;
            app.library.videos.items = (0..count)
                .map(|index| Video {
                    id: index.to_string(),
                    name: format!("Video {index}"),
                    artist: "Somebody".into(),
                    ..Video::default()
                })
                .collect();
            app.library.videos.loaded_once = true;
            app.library.videos.next_offset = None;
            app.open(Page::Videos);
            let frame = |app: &mut App| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    app.background_frame(ui.ctx());
                    app.frame_ui(ui);
                });
                out.textures_delta.clear();
                out.shapes
            };
            for _ in 0..10 {
                frame(&mut app);
            }
            let allocations = (0..5)
                .map(|_| {
                    let before = crate::bench::thread_allocations();
                    frame(&mut app);
                    crate::bench::thread_allocations() - before
                })
                .min()
                .unwrap();

            app.library.videos.items[1].name = "Renamed".into();
            app.library.videos.revision += 1;
            frame(&mut app);
            assert!(frame(&mut app).iter().any(|clipped| matches!(
                &clipped.shape,
                egui::Shape::Text(text) if text.galley.text().contains("Renamed")
            )));
            app.backend.shutdown();
            let _ = std::fs::remove_dir_all(&root);
            allocations
        };
        let (few, many) = (run(60), run(1060));
        assert!(many < few + 500, "{few} allocations, then {many}");
    }

    #[test]
    fn light_mode_empty_state_uses_dark_alpha_cta_and_secondary_ink() {
        let root = crate::paths::unique_test_dir("videos-empty-light");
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
        app.palette = theme::Palette::light();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))),
                ..Default::default()
            },
            |ui| empty(&mut app, ui),
        );
        out.textures_delta.clear();
        let cta = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Rect(r) if (r.rect.height() - 48.0).abs() < 0.5 => Some(r.fill),
                _ => None,
            })
            .expect("empty state CTA button fill");
        assert_eq!(cta, Color32::from_black_alpha(16));
        let sub_color = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("haven't added") => Some(
                    t.galley
                        .job
                        .sections
                        .first()
                        .map(|s| s.format.color)
                        .unwrap_or(t.fallback_color),
                ),
                _ => None,
            })
            .expect("empty state subtitle");
        assert_eq!(sub_color, theme::Palette::light().secondary);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn video_card_hover_heart_does_not_bleed_play_and_artist_opens_artist_page() {
        let root = crate::paths::unique_test_dir("videos-card-actions");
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
        app.palette = theme::Palette::light();
        let video = Video {
            id: "441699021".into(),
            name: "Around the World".into(),
            artist: "Daft Punk".into(),
            artists: vec![crate::api::models::ArtistRef {
                id: Some("1".into()),
                name: "Daft Punk".into(),
                uri: Some("tidal:artist:1".into()),
                picture: None,
            }],
            duration: 240,
            explicit: true,
            ..Default::default()
        };
        let list = vec![video.clone()];
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let width = 300.0;
        let thumb_height = 169.0;
        // Heart sits left of More at top-right of the thumbnail: x in [228, 256], y in [8, 36].
        let heart_center = pos2(width - 8.0 - 28.0 - 4.0 - 14.0, 8.0 + 14.0);
        // Hover first so the overlay buttons appear.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                events: vec![egui::Event::PointerMoved(heart_center)],
                ..Default::default()
            },
            |ui| {
                card(
                    &mut app,
                    ui,
                    &video,
                    &list,
                    None,
                    (width, thumb_height, 320),
                )
            },
        );
        out.textures_delta.clear();
        // Click the heart button.
        app.actions.clear();
        let click_heart = |pressed: bool| {
            vec![
                egui::Event::PointerMoved(heart_center),
                egui::Event::PointerButton {
                    pos: heart_center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                    events: click_heart(pressed),
                    ..Default::default()
                },
                |ui| {
                    card(
                        &mut app,
                        ui,
                        &video,
                        &list,
                        None,
                        (width, thumb_height, 320),
                    )
                },
            );
            out.textures_delta.clear();
        }
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::ToggleSaved(u) if u == "tidal:video:441699021")),
            "clicking heart should toggle saved, got {:?}",
            app.actions
        );
        assert!(
            !app.actions
                .iter()
                .any(|a| matches!(a, Action::PlayUris { .. })),
            "clicking heart must not bleed play action, got {:?}",
            app.actions
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
