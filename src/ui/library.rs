//! Full-page library grids: albums, artists, playlists (and folders), mixes.

use crate::api::models::{Playlist, PlaylistFolder, join_names, pick_image};
use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::luna::dom_anchors::CardKind;
use crate::model::{Action, Dialog, DragContext, DragEntry, Loadable, Page};
use crate::settings::PageSort;
use crate::theme::{self, Icon};
use crate::util;

use super::page_options;
use super::skeleton;
use super::widgets;

const FOLDER_PAGE_PREFIX: &str = "playlist-folder:";

/// Page route representing an opened playlist folder inside My Collection.
pub fn folder_page(folder_id: &str) -> Page {
    Page::Shelf(format!("{FOLDER_PAGE_PREFIX}{folder_id}"))
}

/// Extracts the playlist folder ID when `path` is a folder route.
pub fn folder_page_id(path: &str) -> Option<&str> {
    path.strip_prefix(FOLDER_PAGE_PREFIX)
}

/// The text under a My Collection card: title, subtitle, meta line.
const CARD_TEXT: f32 = 102.0;
/// An artist's card: the name alone.
const ARTIST_TEXT: f32 = 74.0;
/// A mix's card: the title and up to two subtitle lines.
const MIX_TEXT: f32 = 111.0;

/// TIDAL's My Collection pages: the 27-point title 24 under the header,
/// a filter field 32 under it (not on Mixes & Radio), then a grid of
/// 232-point cards.
pub fn show(app: &mut App, ui: &mut egui::Ui, page: Page) {
    let palette = app.palette;
    let locale = app.locale;
    let (title, empty_title, empty_body, placeholder) = match page {
        Page::Albums => (
            gettext(locale, "Albums"),
            gettext(locale, "No saved albums"),
            gettext(locale, "Saved albums appear here."),
            Some(gettext(locale, "Filter albums")),
        ),
        Page::Artists => (
            gettext(locale, "Profiles"),
            gettext(locale, "No followed artists"),
            gettext(locale, "Followed artists appear here."),
            Some(gettext(locale, "Filter profiles")),
        ),
        Page::Playlists => (
            gettext(locale, "Playlists"),
            gettext(locale, "Playlists"),
            gettext(locale, "Create a playlist"),
            Some(gettext(locale, "Filter playlists")),
        ),
        _ => (
            gettext(locale, "Mixes & Radio"),
            gettext(locale, "No mixes yet"),
            gettext(
                locale,
                "Mixes and radios you add to your collection appear here.",
            ),
            None,
        ),
    };
    ui.add_space(super::collection::HERO_TOP);
    let (heading, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
    let title_color = super::plugin_dom::headline_color(palette.text);
    let title_galley = super::plugin_dom::headline_galley(
        ui,
        super::plugin_dom::page_title_text(title.as_ref()).into_owned(),
        super::plugin_dom::headline_font(27.0),
        title_color,
    );
    let title_rect =
        egui::Align2::LEFT_CENTER.anchor_size(heading.left_center(), title_galley.size());
    ui.painter()
        .galley(title_rect.min, title_galley, title_color);
    let title_end = super::plugin_dom::page_title(ui, title.as_ref(), title_rect, true);
    // TIDAL's "..." beside the title (after what plugins put there): sort
    // (and, on Playlists, create).
    page_options::options_button(app, ui, &page, heading, title_rect.with_max_x(title_end));
    let sort = page_options::shelf_of(&page)
        .map_or(PageSort::Added, |shelf| page_options::selected(app, shelf));
    ui.add_space(32.0);
    let filter_id = egui::Id::new(("collection-grid-filter", page.encode()));
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    if let Some(placeholder) = &placeholder {
        super::collection::filter_field(app, ui, &page.encode(), &mut filter, placeholder);
        ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
        ui.add_space(36.0);
    }
    let needle = filter.trim().to_lowercase();
    let order_id = egui::Id::new(("collection-order", page.encode()));
    match page {
        Page::Albums => {
            let list = &app.library.albums.items;
            let key = order_key(
                sort,
                &needle,
                list.len(),
                list.first().map(|saved| saved.album.uri.as_str()),
                list.last().map(|saved| saved.album.uri.as_str()),
            );
            let visible = page_options::cached(ui, order_id, key, || {
                page_options::album_view(list, &needle, sort).into()
            });
            widgets::virtual_collection_cards(ui, visible.len(), CARD_TEXT, |ui, index| {
                let album = app.library.albums.items[visible[index]].album.clone();
                let id = album.id.clone();
                let uri = album.uri.clone();
                let subtitle = join_names(album.artists.iter().map(|artist| artist.name.as_str()));
                let context_here = app.playing_context_is(uri.as_str());
                let playing_here = context_here && app.believed_playing();
                let card_art = app.art_px(widgets::COLLECTION_CARD_MIN);
                let more_id = widgets::menu_id(ui, "library-album-more", &album.uri);
                super::plugin_dom::next_card(cell_item(CardKind::Album, &id, &album.artists));
                let card = widgets::collection_card(
                    ui,
                    app,
                    pick_image(&album.images, card_art),
                    &album.name,
                    &subtitle,
                    1,
                    album.year().unwrap_or_default(),
                    widgets::CardCover {
                        mark: crate::api::models::CardMark::of_album(&album),
                        heart: Some(app.is_saved(&uri)),
                        more_menu: Some(more_id),
                        ..widgets::CardCover::square(playing_here)
                    },
                );
                super::plugin_dom::drop_next_card();
                if card.heart {
                    app.actions.push(Action::ToggleSaved(uri.clone()));
                }
                play_or_open(app, &card, context_here, uri, Page::Album(id));
                widgets::context_drag_source(
                    ui,
                    &card.response,
                    &album.uri,
                    &album.name,
                    pick_image(&album.images, 64),
                );
                if let Some(more) = &card.more {
                    widgets::show_menu_popup(more, Some(more_id), palette, |ui| {
                        widgets::album_menu(ui, app, &album);
                    });
                }
                widgets::show_context_menu(
                    &card.response,
                    Some(widgets::menu_id(ui, "library-album-menu", &album.uri)),
                    palette,
                    |ui| widgets::album_menu(ui, app, &album),
                );
            });
            let list = &app.library.albums;
            if visible.is_empty() && !list.items.is_empty() && !needle.is_empty() {
                theme::subtle(ui, &palette, &gettext(locale, "No matching albums"));
            }
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            load_for_sort(app, &page, sort, can_load, loading);
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                &empty_title,
                &empty_body,
                Icon::Disc,
            );
        }
        Page::Artists => {
            let list = &app.library.artists.items;
            let key = order_key(
                sort,
                &needle,
                list.len(),
                list.first().map(|artist| artist.uri.as_str()),
                list.last().map(|artist| artist.uri.as_str()),
            );
            let visible = page_options::cached(ui, order_id, key, || {
                page_options::artist_view(list, &needle, sort).into()
            });
            widgets::virtual_collection_cards(ui, visible.len(), ARTIST_TEXT, |ui, index| {
                let artist = app.library.artists.items[visible[index]].clone();
                let id = artist.id.clone();
                let uri = artist.uri.clone();
                let context_here = app.playing_context_is(uri.as_str());
                let playing_here = context_here && app.believed_playing();
                let card_art = app.art_px(widgets::COLLECTION_CARD_MIN);
                super::plugin_dom::next_card(cell_item(CardKind::Artist, &id, &[]));
                let card = widgets::collection_card(
                    ui,
                    app,
                    pick_image(&artist.images, card_art),
                    &artist.name,
                    "",
                    1,
                    "",
                    widgets::CardCover::portrait(playing_here),
                );
                super::plugin_dom::drop_next_card();
                play_or_open(app, &card, context_here, uri, Page::Artist(id));
                widgets::context_drag_source(
                    ui,
                    &card.response,
                    &artist.uri,
                    &artist.name,
                    pick_image(&artist.images, 64),
                );
                widgets::show_context_menu(
                    &card.response,
                    Some(widgets::menu_id(ui, "library-artist-menu", &artist.uri)),
                    palette,
                    |ui| widgets::artist_menu(ui, app, &artist),
                );
            });
            let list = &app.library.artists;
            if visible.is_empty() && !list.items.is_empty() && !needle.is_empty() {
                theme::subtle(ui, &palette, &gettext(locale, "No matching profiles"));
            }
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            load_for_sort(app, &page, sort, can_load, loading);
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                &empty_title,
                &empty_body,
                Icon::Users,
            );
        }
        Page::Playlists => {
            let user_id = app.user_id().unwrap_or("").to_string();
            let all = app.library.playlists.get().map_or(&[][..], Vec::as_slice);
            let in_folder: std::collections::HashSet<&str> = app
                .library
                .folders
                .iter()
                .flat_map(|folder| folder.playlist_ids.iter().map(String::as_str))
                .collect();
            let mut folders: Vec<PlaylistFolder> = app
                .library
                .folders
                .iter()
                .filter(|folder| folder.parent_id.is_none())
                .filter(|folder| needle.is_empty() || folder.name.to_lowercase().contains(&needle))
                .cloned()
                .collect();
            if sort == PageSort::Name {
                folders.sort_by_key(|a| a.name.to_lowercase());
            }
            let key = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (sort, &needle, in_folder.len()).hash(&mut hasher);
                for folder in &app.library.folders {
                    (&folder.id, folder.playlist_ids.len()).hash(&mut hasher);
                }
                for playlist in all {
                    (&playlist.uri, &playlist.name, &playlist.snapshot_id).hash(&mut hasher);
                }
                hasher.finish()
            };
            let playlists = page_options::cached(ui, order_id, key, || {
                page_options::playlist_view(all, &needle, sort)
                    .into_iter()
                    .map(|index| all[index].clone())
                    .filter(|playlist| {
                        // When unfiltered, foldered playlists live inside their
                        // folder card; when searching by text, match all playlists.
                        !needle.is_empty() || !in_folder.contains(playlist.id.as_str())
                    })
                    .collect::<Vec<_>>()
                    .into()
            });
            let total_cards = folders.len() + playlists.len();
            widgets::virtual_collection_cards(ui, total_cards, CARD_TEXT, |ui, index| {
                if index < folders.len() {
                    folder_card(app, ui, &folders[index]);
                } else {
                    render_playlist_card(app, ui, &playlists[index - folders.len()], &user_id);
                }
            });
            // The page showed nothing while the list was not loaded, had
            // failed, or was empty: every state needs a word.
            match &app.library.playlists {
                Loadable::Loaded(all)
                    if total_cards == 0 && (!all.is_empty() || !app.library.folders.is_empty()) =>
                {
                    theme::subtle(ui, &palette, &gettext(locale, "No matching playlists"));
                }
                Loadable::Loaded(all) if all.is_empty() && app.library.folders.is_empty() => {
                    if !app.network_reachable {
                        widgets::empty_state(
                            ui,
                            &palette,
                            Icon::WifiOff,
                            &gettext(locale, "You're offline"),
                            &gettext(
                                locale,
                                "Tidalfast will reconnect automatically when your connection returns.",
                            ),
                        );
                    } else if !app.library.playlists_loading_since.is_some() {
                        widgets::empty_state(
                            ui,
                            &palette,
                            Icon::ListMusic,
                            &empty_title,
                            &empty_body,
                        );
                    }
                }
                Loadable::Loaded(_) => {}
                Loadable::Failed(error) => {
                    let error = error.clone();
                    widgets::error_row(ui, app, &error, Some(Page::Playlists));
                }
                Loadable::Loading | Loadable::NotLoaded => {
                    skeleton::collection_grid(ui, &palette, 1, CARD_TEXT, false);
                }
            }
        }
        _ => {
            let list = &app.library.mixes.items;
            let key = order_key(
                sort,
                "",
                list.len(),
                list.first().map(|mix| mix.uri.as_str()),
                list.last().map(|mix| mix.uri.as_str()),
            );
            let visible = page_options::cached(ui, order_id, key, || {
                page_options::mix_view(list, sort).into()
            });
            widgets::virtual_collection_cards(ui, visible.len(), MIX_TEXT, |ui, index| {
                let mix = app.library.mixes.items[visible[index]].clone();
                let card_art = app.art_px(widgets::COLLECTION_CARD_MIN);
                let context_here = app.playing_context_is(mix.uri.as_str());
                let playing_here = context_here && app.believed_playing();
                let more_id = widgets::menu_id(ui, "library-mix-more", &mix.uri);
                super::plugin_dom::next_card(cell_item(CardKind::Mix, &mix.id, &[]));
                let card = widgets::collection_card(
                    ui,
                    app,
                    pick_image(&mix.images, card_art),
                    &mix.name,
                    mix.subtitle.as_deref().unwrap_or_default(),
                    2,
                    "",
                    widgets::CardCover {
                        heart: Some(app.is_saved(&mix.uri)),
                        more_menu: Some(more_id),
                        ..widgets::CardCover::square(playing_here)
                    },
                );
                super::plugin_dom::drop_next_card();
                if card.heart {
                    app.actions.push(Action::ToggleSaved(mix.uri.clone()));
                }
                play_or_open(
                    app,
                    &card,
                    context_here,
                    mix.uri.clone(),
                    Page::Mix(mix.id.clone()),
                );
                widgets::context_drag_source(
                    ui,
                    &card.response,
                    &mix.uri,
                    &mix.name,
                    pick_image(&mix.images, 64),
                );
                if let Some(more) = &card.more {
                    widgets::show_menu_popup(more, Some(more_id), palette, |ui| {
                        widgets::mix_menu(ui, app, &mix);
                    });
                }
                widgets::show_context_menu(
                    &card.response,
                    Some(widgets::menu_id(ui, "library-mix-menu", &mix.uri)),
                    palette,
                    |ui| widgets::mix_menu(ui, app, &mix),
                );
            });
            let list = &app.library.mixes;
            let (loading, error, can_load, empty) = (
                list.loading,
                list.error.clone(),
                list.can_load_more(),
                list.items.is_empty() && list.loaded_once,
            );
            load_for_sort(app, &page, sort, can_load, loading);
            footer(
                app,
                ui,
                page,
                loading,
                error,
                can_load,
                empty,
                &empty_title,
                &empty_body,
                Icon::Radio,
            );
        }
    }
}

/// What a card list's order depends on, short of its contents: the sort, the
/// filter and the list's length and ends. The pages only ever add to the
/// list's end or take a card out, so those tell when it changed.
fn order_key(
    sort: PageSort,
    needle: &str,
    len: usize,
    first: Option<&str>,
    last: Option<&str>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (sort, needle, len, first, last).hash(&mut hasher);
    hasher.finish()
}

/// A sort needs every card, so the pages not yet loaded are asked for now
/// instead of when the list is scrolled to its end.
fn load_for_sort(app: &mut App, page: &Page, sort: PageSort, can_load: bool, loading: bool) {
    if page_options::needs_whole_list(sort) && can_load && !loading {
        app.actions.push(Action::LoadMore(page.clone()));
    }
}

/// A card's play button plays (or pauses) its context; the card opens it.
pub(super) fn play_or_open(
    app: &mut App,
    card: &widgets::CardResponse,
    context_here: bool,
    uri: String,
    page: Page,
) {
    if card.play {
        if context_here {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri,
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    if card.clicked {
        app.actions.push(Action::Open(page));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn footer(
    app: &mut App,
    ui: &mut egui::Ui,
    page: Page,
    loading: bool,
    error: Option<String>,
    can_load: bool,
    empty: bool,
    empty_title: &str,
    empty_body: &str,
    icon: Icon,
) {
    let palette = app.palette;
    if !app.network_reachable && empty {
        widgets::empty_state(
            ui,
            &palette,
            Icon::WifiOff,
            &gettext(app.locale, "You're offline"),
            &gettext(
                app.locale,
                "Tidalfast will reconnect automatically when your connection returns.",
            ),
        );
        return;
    }
    if loading {
        skeleton::collection_grid(ui, &palette, 1, CARD_TEXT, false);
    }
    if let Some(error) = error {
        widgets::error_row(ui, app, &error, Some(page.clone()));
    }
    if empty && !loading {
        widgets::empty_state(ui, &palette, icon, empty_title, empty_body);
    }
    widgets::load_more_when_near_end(ui, app, page, can_load && !loading);
}

/// Renders one playlist card in the My Collection Playlists or Folder grid.
fn render_playlist_card(app: &mut App, ui: &mut egui::Ui, playlist: &Playlist, user_id: &str) {
    let palette = app.palette;
    let uri = playlist.uri.clone();
    let context_here = app.playing_context_is(uri.as_str());
    let playing_here = context_here && app.believed_playing();
    let card_art = app.art_px(widgets::COLLECTION_CARD_MIN);
    // TIDAL: the creator, then the track count in capitals.
    let creator = if playlist.owned_by(user_id) {
        app.user
            .as_ref()
            .and_then(|user| user.safe_name().map(str::to_string))
            .unwrap_or_else(|| app.creator_subtitle(playlist))
    } else {
        app.creator_subtitle(playlist)
    };
    let count = playlist
        .items_count
        .as_ref()
        .or(playlist.tracks.as_ref())
        .map(|count| super::collection::tracks_and_time(app.locale, count.total, None))
        .unwrap_or_default();
    let owned = !user_id.is_empty() && playlist.owned_by(user_id);
    let more_id = widgets::menu_id(ui, "library-playlist-more", &playlist.uri);
    super::plugin_dom::next_card(cell_item(CardKind::Playlist, &playlist.id, &[]));
    let card = widgets::collection_card(
        ui,
        app,
        pick_image(&playlist.images, card_art),
        &playlist.name,
        &creator,
        1,
        &count,
        widgets::CardCover {
            heart: (!owned).then(|| app.is_saved(&uri)),
            more_menu: Some(more_id),
            ..widgets::CardCover::square(playing_here)
        },
    );
    super::plugin_dom::drop_next_card();
    if card.heart {
        app.actions.push(Action::ToggleSaved(uri.clone()));
    }
    play_or_open(
        app,
        &card,
        context_here,
        uri,
        Page::Playlist(playlist.id.clone()),
    );
    widgets::context_drag_source(
        ui,
        &card.response,
        &playlist.uri,
        &playlist.name,
        pick_image(&playlist.images, 64),
    );
    if let Some(more) = &card.more {
        widgets::show_menu_popup(more, Some(more_id), palette, |ui| {
            widgets::playlist_menu(ui, app, playlist);
        });
    }
    widgets::show_context_menu(
        &card.response,
        Some(widgets::menu_id(ui, "library-playlist-menu", &playlist.uri)),
        palette,
        |ui| widgets::playlist_menu(ui, app, playlist),
    );
}

fn dragged_playlist_id(ctx: &egui::Context) -> Option<String> {
    if let Some(drag) = egui::DragAndDrop::payload::<DragContext>(ctx)
        && util::uri_kind(&drag.uri) == Some("playlist")
    {
        return util::uri_id(&drag.uri).map(str::to_string);
    }
    if let Some(drag) = egui::DragAndDrop::payload::<DragEntry>(ctx)
        && util::uri_kind(&drag.uri) == Some("playlist")
    {
        return util::uri_id(&drag.uri).map(str::to_string);
    }
    None
}

/// Renders a playlist folder card in the Playlists grid with drop-to-move support.
fn folder_card(app: &mut App, ui: &mut egui::Ui, folder: &PlaylistFolder) {
    let palette = app.palette;
    let locale = app.locale;
    let width = widgets::card_width(ui);
    let height = width + CARD_TEXT;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, folder.name.as_str())
    });
    let dragging_playlist = dragged_playlist_id(ui.ctx());
    let drop_hover = dragging_playlist.is_some() && ui.rect_contains_pointer(rect);
    if ui.is_rect_visible(rect) {
        let cover = egui::Rect::from_min_size(rect.min, egui::vec2(width, width));
        let radius = 4.0;
        let corner = egui::CornerRadius::same(radius as u8);
        let tile_fill = if response.hovered() || drop_hover {
            palette.surface_hover
        } else {
            palette.surface
        };
        ui.painter().rect_filled(cover, corner, tile_fill);
        let art_px = app.art_px(widgets::COLLECTION_CARD_MIN / 2.0);
        let covers: Vec<Option<&str>> = app
            .library
            .playlists
            .get()
            .map(|all| {
                folder
                    .playlist_ids
                    .iter()
                    .filter_map(|pid| all.iter().find(|p| p.id == *pid))
                    .filter_map(|p| pick_image(&p.images, art_px))
                    .take(4)
                    .map(Some)
                    .collect()
            })
            .unwrap_or_default();
        if covers.len() >= 4 {
            let half = width / 2.0;
            for (idx, url) in covers.iter().take(4).enumerate() {
                let col = (idx % 2) as f32;
                let row = (idx / 2) as f32;
                let cell = egui::Rect::from_min_size(
                    egui::pos2(cover.left() + col * half, cover.top() + row * half),
                    egui::vec2(half, half),
                );
                widgets::paint_cover(
                    ui,
                    &palette,
                    *url,
                    cell,
                    0.0,
                    Icon::ListMusic,
                    Some(app.backend.art()),
                );
            }
            ui.painter()
                .rect_filled(cover, corner, egui::Color32::from_black_alpha(45));
        } else if let Some(Some(url)) = covers.first() {
            widgets::paint_cover(
                ui,
                &palette,
                Some(*url),
                cover,
                radius,
                Icon::Folder,
                Some(app.backend.art()),
            );
            ui.painter()
                .rect_filled(cover, corner, egui::Color32::from_black_alpha(55));
        }
        let icon_size = if covers.is_empty() { 48.0 } else { 28.0 };
        let icon_rect = if covers.is_empty() {
            cover
        } else {
            egui::Rect::from_min_size(
                egui::pos2(cover.left() + 10.0, cover.top() + 10.0),
                egui::vec2(32.0, 32.0),
            )
        };
        if !covers.is_empty() {
            ui.painter().rect_filled(
                icon_rect,
                egui::CornerRadius::same(6),
                egui::Color32::from_black_alpha(150),
            );
        }
        theme::paint_icon(
            ui,
            Icon::Folder,
            icon_rect,
            icon_size,
            if covers.is_empty() {
                palette.secondary
            } else {
                egui::Color32::WHITE
            },
        );
        if drop_hover {
            ui.painter().rect_stroke(
                cover,
                corner,
                egui::Stroke::new(2.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        let secondary = if palette.dark {
            egui::Color32::from_rgb(0xaf, 0xaf, 0xb6)
        } else {
            palette.secondary
        };
        let top = cover.bottom() + 12.0;
        let title = widgets::ellipsized(
            ui,
            &folder.name,
            theme::semibold(14.0),
            palette.text,
            width,
            1,
        );
        ui.painter()
            .galley(egui::pos2(rect.left(), top), title, palette.text);
        let count = folder.playlist_ids.len() as u32;
        let sub_text = ngettext(locale, "{count} playlist", "{count} playlists", count)
            .replace("{count}", &count.to_string());
        let subtitle =
            widgets::ellipsized(ui, &sub_text, theme::regular(13.0), secondary, width, 1);
        ui.painter()
            .galley(egui::pos2(rect.left(), top + 22.0), subtitle, secondary);
    }
    if drop_hover {
        let released = response
            .dnd_release_payload::<DragContext>()
            .and_then(|d| {
                (util::uri_kind(&d.uri) == Some("playlist"))
                    .then(|| util::uri_id(&d.uri).map(str::to_string))
                    .flatten()
            })
            .or_else(|| {
                response.dnd_release_payload::<DragEntry>().and_then(|d| {
                    (util::uri_kind(&d.uri) == Some("playlist"))
                        .then(|| util::uri_id(&d.uri).map(str::to_string))
                        .flatten()
                })
            });
        if let Some(playlist_id) = released {
            app.actions.push(Action::MoveToFolder {
                playlist_id,
                folder_id: Some(folder.id.clone()),
            });
        }
    }
    theme::focus_ring(ui, &response);
    if response.clicked() {
        app.actions.push(Action::Open(folder_page(&folder.id)));
    }
    widgets::show_context_menu(
        &response,
        Some(widgets::menu_id(ui, "library-folder-menu", &folder.id)),
        palette,
        |ui| folder_menu_items(ui, app, folder),
    );
}

fn folder_menu_items(ui: &mut egui::Ui, app: &mut App, folder: &PlaylistFolder) {
    let palette = app.palette;
    let locale = app.locale;
    super::menus::fixed_width(ui, super::menus::MENU_WIDTH);
    if widgets::menu_item(
        ui,
        &palette,
        Some(Icon::Folder),
        &gettext(locale, "Open folder"),
    ) {
        app.actions.push(Action::Open(folder_page(&folder.id)));
    }
    if widgets::menu_item(ui, &palette, Some(Icon::Pencil), &gettext(locale, "Rename")) {
        app.actions.push(Action::ShowDialog(Dialog::FolderName {
            id: Some(folder.id.clone()),
            name: folder.name.clone(),
            move_playlist: None,
        }));
    }
    if widgets::menu_item(
        ui,
        &palette,
        Some(Icon::Trash),
        &gettext(locale, "Delete folder"),
    ) {
        app.actions.push(Action::DeleteFolder(folder.id.clone()));
    }
}

/// Shows the playlists belonging to one playlist folder inside My Collection.
pub fn show_folder(app: &mut App, ui: &mut egui::Ui, folder_id: &str) {
    let palette = app.palette;
    let locale = app.locale;
    let folder = app
        .library
        .folders
        .iter()
        .find(|folder| folder.id == folder_id)
        .cloned();
    ui.add_space(super::collection::HERO_TOP);
    ui.horizontal(|ui| {
        if theme::link(
            ui,
            gettext(locale, "Playlists"),
            theme::semibold(13.0),
            palette.secondary,
        )
        .clicked()
        {
            app.actions.push(Action::Open(Page::Playlists));
        }
    });
    ui.add_space(6.0);
    let Some(folder) = folder else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Folder,
            &gettext(locale, "Folder not found"),
            &gettext(locale, "This folder may have been deleted."),
        );
        return;
    };
    let (heading, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
    let title_color = super::plugin_dom::headline_color(palette.text);
    let title_galley = super::plugin_dom::headline_galley(
        ui,
        folder.name.clone(),
        super::plugin_dom::headline_font(27.0),
        title_color,
    );
    let title_rect =
        egui::Align2::LEFT_CENTER.anchor_size(heading.left_center(), title_galley.size());
    ui.painter()
        .galley(title_rect.min, title_galley, title_color);
    let more_rect = egui::Rect::from_center_size(
        egui::pos2(title_rect.right() + 28.0, heading.center().y),
        egui::vec2(24.0, 24.0),
    );
    let more = ui
        .interact(
            more_rect,
            ui.id().with(("folder-page-options", folder_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    theme::paint_icon(
        ui,
        Icon::Ellipsis,
        more_rect,
        24.0,
        if more.hovered() {
            palette.text
        } else {
            palette.text.gamma_multiply(0.6)
        },
    );
    widgets::show_menu_popup(&more, None, palette, |ui| {
        folder_menu_items(ui, app, &folder);
    });
    ui.add_space(28.0);
    let filter_key = format!("folder:{folder_id}");
    let filter_id = egui::Id::new(("collection-grid-filter", &filter_key));
    let mut filter = ui
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    let placeholder = gettext(locale, "Filter playlists");
    super::collection::filter_field(app, ui, &filter_key, &mut filter, &placeholder);
    ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    ui.add_space(28.0);
    let needle = filter.trim().to_lowercase();
    let user_id = app.user_id().unwrap_or("").to_string();
    let member_set: std::collections::HashSet<&str> =
        folder.playlist_ids.iter().map(String::as_str).collect();
    let mut member_count = 0usize;
    let visible: Vec<usize> = app
        .library
        .playlists
        .get()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
        .filter_map(|(idx, playlist)| {
            if !member_set.contains(playlist.id.as_str()) {
                return None;
            }
            member_count += 1;
            (needle.is_empty() || playlist.name.to_lowercase().contains(&needle)).then_some(idx)
        })
        .collect();
    widgets::virtual_collection_cards(ui, visible.len(), CARD_TEXT, |ui, index| {
        if let Some(playlist) = app
            .library
            .playlists
            .get()
            .and_then(|all| all.get(visible[index]))
            .cloned()
        {
            render_playlist_card(app, ui, &playlist, &user_id);
        }
    });
    if visible.is_empty() {
        if member_count > 0 {
            theme::subtle(ui, &palette, &gettext(locale, "No matching playlists"));
        } else {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Folder,
                &gettext(locale, "No playlists in this folder"),
                &gettext(
                    locale,
                    "Drag a playlist onto this folder or choose Move to folder.",
                ),
            );
        }
    }
}

/// What a collection cell shows, for its anchor: TIDAL's `grid-item-<kind>`
/// with the item's id, and a link for each artist its words name. Everything
/// here is in the collection.
fn cell_item(
    kind: CardKind,
    id: &str,
    artists: &[crate::api::models::ArtistRef],
) -> crate::luna::dom_anchors::CardItem {
    crate::luna::dom_anchors::CardItem {
        kind,
        id: id.to_string(),
        artists: artists
            .iter()
            .map(|a| (a.id.clone().unwrap_or_default(), a.name.clone()))
            .collect(),
        saved: Some(true),
    }
}
