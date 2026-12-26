//! The Home page.

use std::sync::Arc;

use egui::{CornerRadius, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{PlayableItem, Playlist, ShelfItem, ShelfLayout, pick_image};
use crate::app::App;
use crate::i18n::gettext;
use crate::luna::dom_anchors::TileKind;
use crate::model::{Action, Loadable, Page, RowContext};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets::{self, TrackRow};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    if !app.network_reachable {
        let space = ((ui.available_height() - 160.0) / 2.0).max(48.0);
        ui.add_space(space);
        ui.vertical_centered(|ui| {
            theme::icon(ui, Icon::WifiOff, 54.0, palette.dim);
            ui.add_space(16.0);
            theme::text(
                ui,
                super::downloads::offline_title(app),
                theme::bold(28.0),
                palette.text,
            );
            ui.add_space(8.0);
            theme::text(
                ui,
                super::downloads::offline_hint(app),
                theme::regular(14.0),
                palette.secondary,
            );
        });
        return;
    }
    // TIDAL's feed: a column at most 1500 wide (1540 with its 20-point
    // padding) and at most 92 % of the window less the sidebar, centred in
    // the page, 40 points between blocks.
    let sidebar = if app.settings.sidebar_visible {
        240.0
    } else {
        super::sidebar::RAIL_WIDTH
    };
    let mut cap = widgets::home_feed_cap(ui.ctx().content_rect().width(), sidebar);
    // A theme's card round the feed (the cotton candy family's glass box):
    // the feed as wide as its `max-width`, the card its padding beyond it.
    let card = super::plugin_dom::feed_card();
    if let Some(width) = card.and_then(|c| c.width) {
        cap = cap.min(width);
    }
    widgets::feed_column_capped(ui, cap, |ui| {
        let top = ui.cursor().top();
        let height_id = egui::Id::new("home-feed-card-height");
        if let Some(card) = card {
            // As tall as the feed was last frame (the page's visible
            // height on the first), painted under it.
            let height = ui
                .ctx()
                .data(|d| d.get_temp::<f32>(height_id))
                .unwrap_or_else(|| (ui.clip_rect().bottom() - top).max(0.0));
            let [pad_top, pad_right, pad_bottom, pad_left] = card.padding;
            let column = ui.max_rect();
            super::plugin_dom::paint_feed_card(
                ui,
                Rect::from_min_max(
                    pos2(column.left() - pad_left, top - pad_top),
                    pos2(column.right() + pad_right, top + height + pad_bottom),
                ),
            );
        }
        feed(app, ui);
        if card.is_some() {
            let previous = ui.ctx().data(|d| d.get_temp::<f32>(height_id));
            let height = ui.min_rect().bottom() - top;
            ui.ctx().data_mut(|d| d.insert_temp(height_id, height));
            if previous.is_none_or(|prev| (prev - height).abs() > 0.5) {
                ui.ctx().request_repaint();
            }
        }
    });
}

/// Home's feed: its tabs, then the shortcuts and shelves of the tab shown.
fn feed(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    // The Uploads tab, hidden in the settings, is not left open.
    if app.settings.hide_uploads_tab && app.home_tab == Some("uploads") {
        app.home_tab = None;
    }
    tabs(app, ui);
    ui.add_space(32.0);
    if super::plugin_dom::on()
        && super::plugin_slots::inline(
            ui,
            crate::luna::dom_anchors::keys::PAGE,
            crate::luna::dom::Position::Prepend,
        )
    {
        ui.add_space(24.0);
    }
    if let Some(feed) = app.home_tab {
        super::home_feeds::show(app, ui, feed);
    } else {
        quick_access(app, ui);
        ui.add_space(40.0);
        if app.settings.home.made_for_you.visible {
            tidal_shelves(app, ui);
        }
        recently_played(app, ui);
        top_artists(app, ui);
        top_tracks(app, ui);
        if app.settings.home.recommendations.visible {
            recommendations(app, ui);
        }
    }
    if super::plugin_dom::on() {
        super::plugin_slots::inline(
            ui,
            crate::luna::dom_anchors::keys::PAGE,
            crate::luna::dom::Position::Append,
        );
    }
}

/// The row of feed tabs over Home: For you, Staff Picks and Uploads, 14/22
/// medium, 16 apart, the active one white over a 2-point underline, the
/// others grey, a hairline under the row.
fn tabs(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let feeds: Vec<Option<&'static str>> =
        super::home_feeds::visible_tabs(app.settings.hide_uploads_tab).collect();
    let labels: Vec<String> = feeds
        .iter()
        .map(|tab| super::home_feeds::label(app, *tab))
        .collect();
    let active = feeds
        .iter()
        .position(|tab| app.home_tab == *tab)
        .unwrap_or(usize::MAX);
    // TIDAL's names for the tabs (`div[data-test=vibe-tab-<name>]`).
    let names: Vec<&str> = feeds.iter().map(|tab| tab.unwrap_or("static")).collect();
    if let Some(index) = super::widgets::underline_tabs_named(
        ui, &palette, app.locale, "home-tab", &labels, active, &names,
    ) {
        app.home_tab = feeds[index];
    }
}

struct Tile {
    image: Option<String>,
    name: String,
    subtitle: String,
    page: Page,
    uri: Option<String>,
    owned_playlist: Option<Playlist>,
    /// An artist's cover is a circle.
    round: bool,
    /// What the tile opens, for TIDAL's link class and id.
    kind: TileKind,
}

/// The height of a shortcut tile.
const TILE_HEIGHT: f32 = 60.0;
/// The cover inside a shortcut tile.
const TILE_ART: f32 = 44.0;

/// TIDAL's shortcuts: the feed's `SHORTCUT_LIST` module (playlists, mixes,
/// albums, artists) in a three-column grid. Without one (the feed failed or
/// has none), the six most recent playlists of the library. While the feed
/// is still loading nothing is drawn, so the grid never swaps its tiles.
fn quick_access_tiles(app: &App) -> Vec<Tile> {
    let tile_art = app.art_px(TILE_ART);
    let user_id = app.user_id().unwrap_or("");
    let mut tiles = Vec::new();
    match &app.home.shelves {
        Loadable::Loading | Loadable::NotLoaded => return tiles,
        Loadable::Loaded(shelves) => {
            if let Some(shelf) = shelves
                .iter()
                .find(|shelf| shelf.layout == ShelfLayout::Shortcuts && !shelf.items.is_empty())
            {
                tiles.extend(
                    shelf
                        .items
                        .iter()
                        .filter_map(|item| shortcut_tile(app, item, tile_art, user_id)),
                );
                if !tiles.is_empty() {
                    return tiles;
                }
            }
        }
        Loadable::Failed(_) => {}
    }
    if let Some(playlists) = app.library.playlists.get() {
        for playlist in playlists.iter().take(6) {
            tiles.push(playlist_tile(app, playlist, tile_art, user_id));
        }
    }
    tiles
}

fn playlist_tile(app: &App, playlist: &Playlist, tile_art: u32, user_id: &str) -> Tile {
    let owned = playlist.owned_by(user_id);
    Tile {
        image: pick_image(&playlist.images, tile_art).map(str::to_string),
        name: playlist.name.clone(),
        subtitle: if owned {
            gettext(app.locale, "Created by me").into_owned()
        } else {
            match app.creator_of(playlist) {
                // Translators: {owner} is the name of the playlist's creator.
                crate::user_names::Creator::Named(name) => {
                    gettext(app.locale, "Created by {owner}").replace("{owner}", &name)
                }
                // The lookup is under way: nothing, never the id.
                crate::user_names::Creator::Pending => String::new(),
                // No public profile: TIDAL's plain kind.
                crate::user_names::Creator::Unavailable => {
                    gettext(app.locale, "Playlist").into_owned()
                }
            }
        },
        page: Page::Playlist(playlist.id.clone()),
        uri: Some(playlist.uri.clone()),
        owned_playlist: owned.then(|| playlist.clone()),
        round: false,
        kind: TileKind::Playlist,
    }
}

/// One card of TIDAL's shortcut module as a tile; videos have no page here.
fn shortcut_tile(app: &App, item: &ShelfItem, tile_art: u32, user_id: &str) -> Option<Tile> {
    Some(match item {
        ShelfItem::Playlist(playlist) => playlist_tile(app, playlist, tile_art, user_id),
        ShelfItem::Mix(mix) => Tile {
            image: pick_image(&mix.images, tile_art).map(str::to_string),
            name: mix.name.clone(),
            subtitle: mix.subtitle.clone().unwrap_or_default(),
            page: Page::Mix(mix.id.clone()),
            uri: Some(mix.uri.clone()),
            owned_playlist: None,
            round: false,
            kind: TileKind::Mix,
        },
        ShelfItem::Album(album) => Tile {
            image: pick_image(&album.images, tile_art).map(str::to_string),
            name: album.name.clone(),
            subtitle: crate::api::models::join_names(
                album.artists.iter().map(|artist| artist.name.as_str()),
            ),
            page: Page::Album(album.id.clone()),
            uri: Some(album.uri.clone()),
            owned_playlist: None,
            round: false,
            kind: TileKind::Album,
        },
        ShelfItem::Artist(artist) => Tile {
            image: pick_image(&artist.images, tile_art).map(str::to_string),
            name: artist.name.clone(),
            subtitle: gettext(app.locale, "Artist").into_owned(),
            page: Page::Artist(artist.id.clone()),
            uri: Some(artist.uri.clone()),
            owned_playlist: None,
            round: true,
            kind: TileKind::Artist,
        },
        ShelfItem::Track(track) => {
            let album = track.album.as_ref().filter(|album| !album.id.is_empty())?;
            Tile {
                image: pick_image(&album.images, tile_art).map(str::to_string),
                name: track.name.clone(),
                subtitle: crate::api::models::join_names(
                    track.artists.iter().map(|artist| artist.name.as_str()),
                ),
                page: Page::Album(album.id.clone()),
                uri: Some(track.uri.clone()),
                owned_playlist: None,
                round: false,
                kind: TileKind::Album,
            }
        }
        ShelfItem::Video(_) => return None,
    })
}

fn quick_access_columns(width: f32) -> usize {
    if width >= 720.0 {
        3
    } else if width >= 440.0 {
        2
    } else {
        1
    }
}

fn quick_access(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let tiles = quick_access_tiles(app);
    let available = ui.available_width();
    let columns = quick_access_columns(available);
    let gap = 8.0;
    let tile_width = (available - gap * (columns as f32 - 1.0)) / columns as f32;
    let rows = tiles.len().div_ceil(columns);
    for row in 0..rows {
        if row > 0 {
            ui.add_space(gap);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for column in 0..columns {
                let Some(Tile {
                    image,
                    name,
                    subtitle,
                    page,
                    uri,
                    owned_playlist,
                    round,
                    kind,
                }) = tiles.get(row * columns + column)
                else {
                    break;
                };
                let tile_height = super::plugin_dom::home_tile_height(TILE_HEIGHT);
                let (rect, response) =
                    ui.allocate_exact_size(vec2(tile_width, tile_height), Sense::click());
                let mut played = false;
                if ui.is_rect_visible(rect) {
                    let hovered = ui.rect_contains_pointer(rect);
                    // TIDAL: `background-color .2s`; the play button fades
                    // like a card's.
                    let tile_hover = if palette.tidal_dark() {
                        egui::Color32::from_rgb(0x1c, 0x1c, 0x1c)
                    } else {
                        palette.surface_hover
                    };
                    let fill = crate::motion::color(
                        ui.ctx(),
                        response.id.with("fill"),
                        hovered,
                        palette.nav_hover(),
                        tile_hover,
                        crate::motion::tidal::HOVER,
                    );
                    let overlay = widgets::card_overlay(ui, &response, hovered);
                    let cover = Rect::from_min_size(
                        pos2(rect.left() + 8.0, rect.center().y - TILE_ART / 2.0),
                        Vec2::splat(TILE_ART),
                    );
                    // A theme's box for the tile (the cotton candy family's
                    // gradient tiles) replaces the grey one.
                    let themed = super::plugin_dom::home_tile(
                        rect,
                        cover,
                        owned_playlist.is_some(),
                        *kind,
                        name,
                        subtitle,
                    );
                    // A plugin hid the tile (`display: none`): its cell stays, empty.
                    if themed.as_deref().is_some_and(super::plugin_dom::hidden) {
                        continue;
                    }
                    let themed_style = themed
                        .as_deref()
                        .and_then(super::plugin_dom::grid_card_style);
                    let tile_corners = themed
                        .as_deref()
                        .and_then(super::plugin_dom::corners)
                        .unwrap_or(CornerRadius::same(6));
                    if let Some(style) = themed_style {
                        if let Some(fill) = style.fill {
                            if let Some(key) = &themed {
                                super::plugin_dom::claim_fill_of(key);
                            }
                            ui.painter().rect_filled(rect, tile_corners, fill);
                        }
                    } else if !themed
                        .as_deref()
                        .is_some_and(super::plugin_dom::clears_fill)
                    {
                        if let Some(key) = &themed {
                            super::plugin_dom::claim_fill_of(key);
                        }
                        ui.painter().rect_filled(rect, tile_corners, fill);
                    }
                    if let Some(key) = &themed {
                        super::plugin_dom::paint_host_layers_rounded(
                            ui,
                            key,
                            rect,
                            Some(tile_corners),
                        );
                    }
                    // A picture a plugin put in the tile's `img` is the
                    // one shown.
                    let plugin_image = themed.as_deref().and_then(super::plugin_dom::tile_picture);
                    widgets::paint_cover(
                        ui,
                        &palette,
                        plugin_image.as_deref().or(image.as_deref()),
                        cover,
                        if *round { TILE_ART / 2.0 } else { 2.0 },
                        Icon::Music,
                        Some(app.backend.art()),
                    );
                    let play_room = if hovered && uri.is_some() { 48.0 } else { 12.0 };
                    let text_rect = Rect::from_min_max(
                        pos2(cover.right() + 12.0, rect.top()),
                        pos2(rect.right() - play_room, rect.bottom()),
                    );
                    let painter = ui.painter().with_clip_rect(text_rect);
                    // Words a theme colours (white on the cotton candy tiles).
                    let themed_ink = themed
                        .as_deref()
                        .and_then(super::plugin_dom::home_tile_text_color);
                    let tile_index = themed
                        .as_deref()
                        .and_then(|k| k.strip_prefix("tile-item:")?.parse::<usize>().ok());
                    let title_ink = tile_index
                        .and_then(|i| {
                            let title_key = if *kind == crate::luna::dom_anchors::TileKind::Artist {
                                crate::luna::dom_anchors::keys::tile_text(i)
                            } else {
                                crate::luna::dom_anchors::keys::tile_title(i)
                            };
                            super::plugin_dom::anchor_look(&title_key).map(|l| {
                                super::plugin_dom::look_text(
                                    &title_key,
                                    Some(&l),
                                    themed_ink.unwrap_or(palette.text),
                                )
                            })
                        })
                        .or(themed_ink)
                        .unwrap_or(palette.text);
                    let subtitle_ink = tile_index
                        .and_then(|i| {
                            let sub_key = crate::luna::dom_anchors::keys::tile_subtitle(i);
                            let artist_key = format!("{sub_key}:artist");
                            let base = themed_ink.unwrap_or(palette.secondary);
                            let from_sub = super::plugin_dom::anchor_look(&sub_key)
                                .map(|l| super::plugin_dom::look_text(&sub_key, Some(&l), base))
                                .unwrap_or(base);
                            super::plugin_dom::anchor_look(&artist_key)
                                .map(|l| {
                                    super::plugin_dom::look_text(&artist_key, Some(&l), from_sub)
                                })
                                .or(Some(from_sub))
                        })
                        .or(themed_ink)
                        .unwrap_or(palette.secondary);
                    let (title_y, subtitle_y) = if subtitle.is_empty() {
                        (rect.center().y, rect.center().y)
                    } else {
                        (rect.center().y - 9.0, rect.center().y + 9.0)
                    };
                    let (title_rect, subtitle_rect) = if subtitle.is_empty() {
                        (text_rect, None)
                    } else {
                        (
                            Rect::from_min_max(
                                text_rect.min,
                                pos2(text_rect.right(), rect.center().y),
                            ),
                            Some(Rect::from_min_max(
                                pos2(text_rect.left(), rect.center().y),
                                text_rect.max,
                            )),
                        )
                    };
                    super::plugin_dom::tile_rects(themed.as_deref(), title_rect, subtitle_rect);
                    // The words a plugin left in the tile's elements.
                    let (shown_name, shown_subtitle) =
                        super::plugin_dom::tile_words(themed.as_deref(), *kind, name, subtitle);
                    if let Some(shown) = shown_name {
                        crate::bidi::paint_line(
                            &painter,
                            text_rect.left(),
                            text_rect.right(),
                            title_y,
                            &shown,
                            theme::semibold(12.0),
                            title_ink,
                        );
                    }
                    if let Some(shown) = shown_subtitle.filter(|s| !s.is_empty()) {
                        crate::bidi::paint_line(
                            &painter,
                            text_rect.left(),
                            text_rect.right(),
                            subtitle_y,
                            &shown,
                            theme::regular(12.0),
                            subtitle_ink,
                        );
                    }
                    let play_rect = Rect::from_center_size(
                        pos2(rect.right() - 12.0 - 16.0, rect.center().y),
                        Vec2::splat(32.0),
                    );
                    let play_shown =
                        uri.is_some() && super::plugin_dom::tile_play(themed.as_deref(), play_rect);
                    if overlay > 0.0
                        && play_shown
                        && let Some(uri) = uri
                    {
                        let context_here = app.playing_context_is(uri.as_str());
                        let playing_here = context_here && app.believed_playing();
                        played = widgets::themed_play_circle_button(
                            ui,
                            &response,
                            play_rect,
                            32.0,
                            tile_index.map(crate::luna::dom_anchors::keys::tile_play),
                            playing_here,
                            overlay,
                            app.locale,
                            None,
                        );
                        if played {
                            if context_here {
                                app.actions.push(Action::TogglePlay);
                            } else {
                                app.actions.push(Action::PlayContext {
                                    uri: uri.clone(),
                                    offset_uri: None,
                                    offset_index: None,
                                });
                            }
                        }
                    }
                }
                if response.clicked() && !played {
                    app.actions.push(Action::Open(page.clone()));
                }
                if let Some(uri) = uri {
                    egui::Popup::context_menu(&response)
                        .id(widgets::menu_id(ui, "quick-access-menu", uri))
                        .frame(widgets::menu_frame(&palette))
                        .show(|ui| {
                            widgets::context_menu_items(
                                ui,
                                app,
                                uri,
                                name,
                                owned_playlist.as_ref(),
                            );
                        });
                }
            }
        });
    }
}

/// TIDAL's Home page: each of its shelves as a row of cards.
fn tidal_shelves(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let shelves = match &app.home.shelves {
        Loadable::Loaded(shelves) => shelves.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            // The shelves' places, until TIDAL says what they are.
            for index in 0..3 {
                skeleton::loading(ui, format!("tidal-shelf-{index}"));
                skeleton::shelf(ui, &palette, None, false);
            }
            return;
        }
        Loadable::Failed(message) => {
            let message = message.clone();
            widgets::shelf(
                ui,
                &palette,
                "tidal-home",
                &gettext(app.locale, "For you"),
                |ui| {
                    widgets::error_row(ui, app, &message, Some(Page::Home));
                },
            );
            return;
        }
    };
    for (index, shelf) in shelves.iter().enumerate() {
        let id = format!("tidal-shelf-{index}");
        // The shortcut module is the tile grid at the top, not a shelf.
        if shelf.layout == ShelfLayout::Shortcuts {
            continue;
        }
        if shelf.items.is_empty() && shelf.promos.is_empty() {
            // A shelf whose cards are still on their way holds its place.
            if shelf.pending {
                skeleton::loading(ui, &id);
                skeleton::shelf(ui, &palette, Some(&shelf.title), false);
            }
            continue;
        }
        if !shelf.promos.is_empty() {
            let more = ui
                .scope(|ui| {
                    skeleton::fade_in(ui, &id);
                    super::home_feeds::featured(
                        app,
                        ui,
                        &id,
                        shelf,
                        super::home_feeds::FeaturedRow::Feed,
                    )
                })
                .inner;
            if more && let Some(path) = &shelf.more {
                super::explore::open(app, path, &shelf.title);
            }
            continue;
        }
        if shelf.layout == ShelfLayout::Compact {
            let more = ui
                .scope(|ui| {
                    skeleton::fade_in(ui, &id);
                    compact_shelf(app, ui, &id, shelf)
                })
                .inner;
            if more && let Some(path) = &shelf.more {
                super::explore::open(app, path, &shelf.title);
            }
            continue;
        }
        let view_all = gettext(app.locale, "View all");
        super::plugin_dom::shelf_module(&shelf.module_id);
        let more = ui
            .scope(|ui| {
                skeleton::fade_in(ui, &id);
                widgets::shelf_more(
                    ui,
                    &palette,
                    &id,
                    &shelf.title,
                    shelf.more.as_ref().map(|_| view_all.as_ref()),
                    |ui| {
                        for (item_index, item) in shelf.items.iter().enumerate() {
                            let mark = shelf.marks.get(item_index).copied().unwrap_or_default();
                            tidal_card_marked(app, ui, item, false, mark);
                        }
                    },
                )
            })
            .inner;
        if more && let Some(path) = &shelf.more {
            super::explore::open(app, path, &shelf.title);
        }
    }
}

/// The text a [`tidal_card`] in the detailed style adds under the subtitle:
/// a playlist's track count, an album's year.
fn card_meta(app: &App, item: &ShelfItem) -> String {
    match item {
        ShelfItem::Playlist(playlist) => playlist
            .items_count
            .as_ref()
            .or(playlist.tracks.as_ref())
            .map(|count| super::collection::tracks_and_time(app.locale, count.total, None))
            .unwrap_or_default(),
        ShelfItem::Album(album) => album.year().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// The page a [`tidal_card`] opens.
fn card_page(item: &ShelfItem) -> Option<Page> {
    match item {
        ShelfItem::Album(album) => Some(Page::Album(album.id.clone())),
        ShelfItem::Playlist(playlist) => Some(Page::Playlist(playlist.id.clone())),
        ShelfItem::Mix(mix) => Some(Page::Mix(mix.id.clone())),
        ShelfItem::Artist(artist) => Some(Page::Artist(artist.id.clone())),
        ShelfItem::Track(track) => track
            .album
            .as_ref()
            .filter(|album| !album.id.is_empty())
            .map(|album| Page::Album(album.id.clone())),
        ShelfItem::Video(_) => None,
    }
}

/// What a [`tidal_card`] shows, as its anchor carries it.
fn card_item(item: &ShelfItem) -> crate::luna::dom_anchors::CardItem {
    use crate::luna::dom_anchors::{CardItem, CardKind};
    let artists = |list: &[crate::api::models::ArtistRef]| -> Vec<(String, String)> {
        list.iter()
            .map(|a| (a.id.clone().unwrap_or_default(), a.name.clone()))
            .collect()
    };
    let (kind, id, artists) = match item {
        ShelfItem::Album(album) => (CardKind::Album, album.id.clone(), artists(&album.artists)),
        ShelfItem::Playlist(playlist) => (CardKind::Playlist, playlist.id.clone(), Vec::new()),
        ShelfItem::Mix(mix) => (CardKind::Mix, mix.id.clone(), Vec::new()),
        ShelfItem::Artist(artist) => (CardKind::Artist, artist.id.clone(), Vec::new()),
        ShelfItem::Track(track) => (
            CardKind::Track,
            track.id.clone().unwrap_or_default(),
            artists(&track.artists),
        ),
        ShelfItem::Video(video) => (CardKind::Video, video.id.clone(), Vec::new()),
    };
    CardItem {
        kind,
        id,
        artists,
        saved: None,
    }
}

/// The height of a detailed card's text: title, subtitle and meta lines.
pub(super) const DETAILED_CARD_TEXT: f32 = 102.0;

/// One card of a TIDAL page: Home's (title and subtitle) or, `detailed`,
/// a genre page's (title, subtitle and a meta line in capitals).
pub(super) fn tidal_card(app: &mut App, ui: &mut egui::Ui, item: &ShelfItem, detailed: bool) {
    tidal_card_marked(app, ui, item, detailed, Default::default());
}

/// A [`tidal_card`] with badges after its title (an upload, a purchase).
pub(super) fn tidal_card_marked<'a>(
    app: &mut App,
    ui: &mut egui::Ui,
    item: &'a ShelfItem,
    detailed: bool,
    mark: crate::api::models::CardMark,
) {
    if let ShelfItem::Video(video) = item {
        super::videos::shelf_card(app, ui, video, std::slice::from_ref(video), None);
        return;
    }
    let palette = app.palette;
    let card_art = app.art_px(widgets::CARD_ART);
    let meta = if detailed {
        card_meta(app, item)
    } else {
        String::new()
    };
    // Borrowed from the item: a shelf's cards are drawn every pass.
    let names = |artists: &'a [crate::api::models::ArtistRef]| -> std::borrow::Cow<'a, str> {
        match artists {
            [only] => std::borrow::Cow::Borrowed(only.name.as_str()),
            _ => crate::api::models::join_names(artists.iter().map(|a| a.name.as_str())).into(),
        }
    };
    let (uri, title, subtitle, image, circular): (&str, &str, std::borrow::Cow<'_, str>, _, _) =
        match item {
            ShelfItem::Album(album) => (
                &album.uri,
                &album.name,
                names(&album.artists),
                pick_image(&album.images, card_art),
                false,
            ),
            ShelfItem::Playlist(playlist) => (
                &playlist.uri,
                &playlist.name,
                // TIDAL's cards name the playlist's creator.
                app.creator_subtitle(playlist).into(),
                pick_image(&playlist.images, card_art),
                false,
            ),
            ShelfItem::Mix(mix) => (
                &mix.uri,
                &mix.name,
                mix.subtitle.as_deref().unwrap_or_default().into(),
                pick_image(&mix.images, card_art),
                false,
            ),
            ShelfItem::Artist(artist) => (
                &artist.uri,
                &artist.name,
                "".into(),
                pick_image(&artist.images, card_art),
                true,
            ),
            ShelfItem::Track(track) => (
                &track.uri,
                &track.name,
                names(&track.artists),
                track
                    .album
                    .as_ref()
                    .and_then(|album| pick_image(&album.images, card_art)),
                false,
            ),
            ShelfItem::Video(_) => return,
        };
    let context_here = app.playing_context_is(uri);
    let playing_here = context_here && app.believed_playing();
    let mut cover = if circular {
        widgets::CardCover::portrait(playing_here)
    } else {
        widgets::CardCover::square(playing_here)
    };
    cover.mark = match item {
        ShelfItem::Album(album) => mark.with_album(album),
        _ => mark,
    };
    let more_id = widgets::menu_id(ui, "home-tidal-more", uri);
    let actions_on_cover = !circular && !matches!(item, ShelfItem::Video(_));
    cover.heart = actions_on_cover.then(|| app.is_saved(uri));
    cover.more_menu = actions_on_cover.then_some(more_id);
    // What the card shows, for its anchor: TIDAL's card id, the links in
    // its subtitle and whether it is in the collection.
    if super::plugin_dom::on() {
        let mut shown = card_item(item);
        shown.saved = app.is_saved(uri);
        super::plugin_dom::next_card(shown);
    }
    let card = if detailed {
        let width = widgets::card_width(ui);
        let height = width
            + if circular {
                DETAILED_CARD_TEXT - 28.0
            } else {
                DETAILED_CARD_TEXT
            };
        ui.allocate_ui(vec2(width, height), |ui| {
            ui.set_width(width);
            ui.set_height(height);
            widgets::collection_card(ui, app, image, title, &subtitle, 1, &meta, cover)
        })
        .inner
    } else {
        widgets::card(ui, app, image, title, &subtitle, cover)
    };
    // A card not drawn (scrolled out of its shelf) took nothing.
    super::plugin_dom::drop_next_card();
    if card.play {
        if context_here {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri: uri.to_string(),
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    if card.heart {
        app.actions.push(Action::ToggleSaved(uri.to_string()));
    }
    if card.clicked
        && let Some(page) = card_page(item)
    {
        app.actions.push(Action::Open(page));
    }
    shelf_item_drag_source(ui, app, &card.response, item, uri, title, image);
    // A menu is made only while it is open or opens now: a page holds dozens
    // of cards, drawn every pass.
    if let Some(more) = &card.more
        && (more.clicked() || egui::Popup::is_id_open(ui.ctx(), more_id))
    {
        widgets::menu_popup(more)
            .id(more_id)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| shelf_item_menu(ui, app, item));
    }
    let menu_id = widgets::menu_id(ui, "home-tidal-menu", uri);
    if card.response.secondary_clicked() || egui::Popup::is_id_open(ui.ctx(), menu_id) {
        egui::Popup::context_menu(&card.response)
            .id(menu_id)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| shelf_item_menu(ui, app, item));
    }
}

pub(super) fn shelf_item_menu(ui: &mut egui::Ui, app: &mut App, item: &ShelfItem) {
    match item {
        ShelfItem::Album(album) => widgets::album_menu(ui, app, album),
        ShelfItem::Playlist(playlist) => widgets::playlist_menu(ui, app, playlist),
        ShelfItem::Track(track) => {
            widgets::item_menu(ui, app, &PlayableItem::Track(track.clone()), None, None);
        }
        ShelfItem::Mix(mix) => widgets::mix_menu(ui, app, mix),
        ShelfItem::Artist(artist) => widgets::artist_menu(ui, app, artist),
        ShelfItem::Video(video) => {
            super::videos::menu(ui, app, video, std::slice::from_ref(video));
        }
    }
}

pub(super) fn shelf_item_drag_source(
    ui: &egui::Ui,
    app: &mut App,
    response: &egui::Response,
    item: &ShelfItem,
    uri: &str,
    title: &str,
    image: Option<&str>,
) {
    match item {
        ShelfItem::Track(track) => {
            if ui.is_enabled() && response.drag_started_by(egui::PointerButton::Primary) {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    crate::model::DragTrack {
                        title: track.name.clone(),
                        image: image.map(str::to_string),
                        items: vec![PlayableItem::Track(track.clone())],
                        from: None,
                        source_playlist: None,
                    },
                );
            }
        }
        ShelfItem::Video(video) => {
            if ui.is_enabled() && response.drag_started_by(egui::PointerButton::Primary) {
                app.actions.push(Action::CacheVideos(vec![video.clone()]));
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    crate::model::DragTrack {
                        title: video.name.clone(),
                        image: pick_image(&video.images, 160).map(str::to_string),
                        items: vec![PlayableItem::Track(video.as_track())],
                        from: None,
                        source_playlist: None,
                    },
                );
            }
        }
        _ => widgets::context_drag_source(ui, response, uri, title, image),
    }
}

const COMPACT_COVER: f32 = 56.0;
const COMPACT_ROW_GAP: f32 = 16.0;
const COMPACT_ROW_PITCH: f32 = COMPACT_COVER + COMPACT_ROW_GAP;
const COMPACT_COLUMNS: usize = 3;
const COMPACT_COLUMN_MIN: f32 = 200.0;
const COMPACT_COL_GAP: f32 = 32.0;
const COMPACT_ROWS: usize = 3;

fn compact_columns(width: f32) -> usize {
    (((width + COMPACT_COL_GAP) / (COMPACT_COLUMN_MIN + COMPACT_COL_GAP)).floor() as usize)
        .clamp(1, COMPACT_COLUMNS)
}

pub(super) fn compact_shelf(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    shelf: &crate::api::models::Shelf,
) -> bool {
    let palette = app.palette;
    let view_all = gettext(app.locale, "View all");
    let more_label = shelf.more.as_ref().map(|_| view_all.as_ref());
    super::plugin_dom::shelf_module(&shelf.module_id);
    let more = widgets::section_header_link(ui, &palette, &shelf.title, more_label);
    ui.add_space(16.0);
    let width = ui.available_width();
    let columns = compact_columns(width);
    let col_w = ((width - COMPACT_COL_GAP * (columns - 1) as f32) / columns as f32).max(1.0);
    let shown = shelf.items.len().min(columns * COMPACT_ROWS);
    let rows = shown.div_ceil(columns).clamp(1, COMPACT_ROWS);
    let total_h = rows as f32 * COMPACT_COVER + (rows.saturating_sub(1)) as f32 * COMPACT_ROW_GAP;
    let (area, _) = ui.allocate_exact_size(vec2(width, total_h), Sense::hover());
    for (position, item) in shelf.items.iter().take(shown).enumerate() {
        let col = position / rows;
        let row = position % rows;
        let rect = Rect::from_min_size(
            pos2(
                area.left() + col as f32 * (col_w + COMPACT_COL_GAP),
                area.top() + row as f32 * COMPACT_ROW_PITCH,
            ),
            vec2(col_w, COMPACT_COVER),
        );
        let mark = shelf.marks.get(position).copied().unwrap_or_default();
        compact_item(app, ui, (id, position), rect, item, mark);
    }
    ui.add_space(40.0);
    more
}

fn compact_item<'a>(
    app: &mut App,
    ui: &mut egui::Ui,
    id: (&str, usize),
    rect: Rect,
    item: &'a ShelfItem,
    mark: crate::api::models::CardMark,
) {
    let palette = app.palette;
    let cover_art = app.art_px(COMPACT_COVER);
    let names = |artists: &'a [crate::api::models::ArtistRef]| -> std::borrow::Cow<'a, str> {
        match artists {
            [only] => std::borrow::Cow::Borrowed(only.name.as_str()),
            _ => crate::api::models::join_names(artists.iter().map(|a| a.name.as_str())).into(),
        }
    };
    let (uri, title, subtitle, image, circular): (&str, &str, std::borrow::Cow<'_, str>, _, _) =
        match item {
            ShelfItem::Album(album) => (
                &album.uri,
                &album.name,
                names(&album.artists),
                pick_image(&album.images, cover_art),
                false,
            ),
            ShelfItem::Playlist(playlist) => (
                &playlist.uri,
                &playlist.name,
                app.creator_subtitle(playlist).into(),
                pick_image(&playlist.images, cover_art),
                false,
            ),
            ShelfItem::Mix(mix) => (
                &mix.uri,
                &mix.name,
                mix.subtitle.as_deref().unwrap_or_default().into(),
                pick_image(&mix.images, cover_art),
                false,
            ),
            ShelfItem::Artist(artist) => (
                &artist.uri,
                &artist.name,
                "".into(),
                pick_image(&artist.images, cover_art),
                true,
            ),
            ShelfItem::Track(track) => (
                &track.uri,
                &track.name,
                names(&track.artists),
                track
                    .album
                    .as_ref()
                    .and_then(|album| pick_image(&album.images, cover_art)),
                false,
            ),
            ShelfItem::Video(video) => (
                &video.uri(),
                &video.name,
                names(&video.artists),
                pick_image(&video.images, cover_art),
                false,
            ),
        };
    let mark = match item {
        ShelfItem::Album(album) => mark.with_album(album),
        ShelfItem::Track(track) => crate::api::models::CardMark {
            explicit: mark.explicit || track.explicit,
            ..mark
        },
        ShelfItem::Video(video) => crate::api::models::CardMark {
            explicit: mark.explicit || video.explicit,
            ..mark
        },
        _ => mark,
    };
    let cover = Rect::from_min_size(rect.min, Vec2::splat(COMPACT_COVER));
    let menu_rect = Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.center().y),
        Vec2::splat(32.0),
    );
    let response = ui
        .interact(
            rect,
            ui.id().with(("home-compact", id)),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let menu = ui
        .interact(
            menu_rect,
            ui.id().with(("home-compact-menu", id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered() || menu.hovered();
    let context_here = app.playing_context_is(uri);
    let current = context_here || app.current_track_uri().as_deref() == Some(uri);
    let playing_here = current && app.believed_playing();
    let title_color = super::player_bar::title_ink(app, current);
    if ui.is_rect_visible(rect) {
        widgets::paint_cover(
            ui,
            &palette,
            image,
            cover,
            if circular { COMPACT_COVER / 2.0 } else { 2.0 },
            if circular { Icon::User } else { Icon::Music },
            Some(app.backend.art()),
        );
        if hovered {
            let corner = CornerRadius::same(if circular { 28 } else { 2 });
            ui.painter()
                .rect_filled(cover, corner, egui::Color32::from_black_alpha(140));
            let icon = if playing_here {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            };
            icon.image(egui::Color32::WHITE, 18.0).paint_at(
                ui,
                Rect::from_center_size(cover.center(), Vec2::splat(18.0)),
            );
        } else if playing_here {
            let corner = CornerRadius::same(if circular { 28 } else { 2 });
            ui.painter()
                .rect_filled(cover, corner, egui::Color32::from_black_alpha(110));
            Icon::Volume2
                .image(palette.on_cover(title_color), 16.0)
                .paint_at(
                    ui,
                    Rect::from_center_size(cover.center(), Vec2::splat(16.0)),
                );
        }
        let left = cover.right() + 12.0;
        let room = (menu_rect.left() - 8.0 - left).max(1.0);
        let badges = widgets::mark_icons(mark);
        let badges_w = widgets::card_marks_width(mark);
        let title_galley = crate::bidi::layout(
            ui.painter(),
            title,
            theme::semibold(14.0),
            title_color,
            (room - badges_w).max(1.0),
            1,
            Some('\u{2026}'),
        );
        let title_y = if subtitle.is_empty() {
            rect.center().y - title_galley.size().y / 2.0
        } else {
            rect.center().y - 10.0 - title_galley.size().y / 2.0
        };
        let title_rect = Rect::from_min_size(pos2(left, title_y), title_galley.size());
        ui.painter()
            .galley(title_rect.min, title_galley, title_color);
        let mut after = title_rect;
        if mark.explicit {
            let badge = Rect::from_min_size(
                pos2(after.right() + 8.0, after.center().y - 8.0),
                Vec2::splat(16.0),
            );
            widgets::paint_explicit(ui, &palette, badge);
            after = badge;
        }
        widgets::paint_marks(ui, &palette, &badges, after);
        if !subtitle.is_empty() {
            let sub_galley = crate::bidi::layout(
                ui.painter(),
                &subtitle,
                theme::regular(14.0),
                palette.secondary,
                room,
                1,
                Some('\u{2026}'),
            );
            ui.painter().galley(
                pos2(left, rect.center().y + 10.0 - sub_galley.size().y / 2.0),
                sub_galley,
                palette.secondary,
            );
        }
        let ellipsis = if menu.hovered() {
            palette.text
        } else {
            palette.text.gamma_multiply(0.35)
        };
        Icon::Ellipsis.image(ellipsis, 18.0).paint_at(
            ui,
            Rect::from_center_size(menu_rect.center(), Vec2::splat(18.0)),
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    let cover_clicked = response.clicked()
        && response
            .interact_pointer_pos()
            .is_some_and(|p| cover.contains(p));
    if cover_clicked
        || (response.clicked() && matches!(item, ShelfItem::Track(_) | ShelfItem::Video(_)))
    {
        match item {
            ShelfItem::Track(track) => app.actions.push(Action::PlayUris {
                uris: vec![track.uri.clone()],
                index: 0,
            }),
            ShelfItem::Video(video) => {
                let from = crate::model::PlayingFrom {
                    name: gettext(app.locale, "Home").into_owned(),
                    page: Some(Page::Home),
                };
                super::videos::play_from(app, video, std::slice::from_ref(video), Some(&from));
            }
            _ if context_here => app.actions.push(Action::TogglePlay),
            _ => app.actions.push(Action::PlayContext {
                uri: uri.to_string(),
                offset_uri: None,
                offset_index: None,
            }),
        }
    } else if response.clicked()
        && let Some(page) = card_page(item)
    {
        app.actions.push(Action::Open(page));
    }
    shelf_item_drag_source(ui, app, &response, item, uri, title, image);
    let show_menu = |ui: &mut egui::Ui, app: &mut App| match item {
        ShelfItem::Album(album) => widgets::album_menu(ui, app, album),
        ShelfItem::Playlist(playlist) => widgets::playlist_menu(ui, app, playlist),
        ShelfItem::Track(track) => {
            widgets::item_menu(ui, app, &PlayableItem::Track(track.clone()), None, None);
        }
        ShelfItem::Mix(mix) => widgets::mix_menu(ui, app, mix),
        ShelfItem::Artist(artist) => widgets::artist_menu(ui, app, artist),
        ShelfItem::Video(video) => {
            super::videos::menu(ui, app, video, std::slice::from_ref(video));
        }
    };
    widgets::menu_popup(&menu)
        .id(widgets::menu_id(ui, "home-compact-more", uri))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| show_menu(ui, app));
    egui::Popup::context_menu(&response)
        .id(widgets::menu_id(ui, "home-compact-ctx", uri))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| show_menu(ui, app));
}

fn recently_played(app: &mut App, ui: &mut egui::Ui) {
    if let Loadable::Loaded(shelves) = &app.home.shelves
        && shelves
            .iter()
            .any(|s| s.module_id == "CONTINUE_LISTEN_TO" && !s.items.is_empty())
    {
        return;
    }
    let palette = app.palette;
    let history = match app.home.recently_played.clone() {
        Loadable::Loaded(history) => history,
        Loadable::Loading | Loadable::NotLoaded => {
            skeleton::loading(ui, "recent");
            skeleton::shelf(
                ui,
                &palette,
                Some(&gettext(app.locale, "Recently played")),
                false,
            );
            return;
        }
        Loadable::Failed(message) => {
            widgets::shelf(
                ui,
                &palette,
                "recent",
                &gettext(app.locale, "Recently played"),
                |ui| {
                    widgets::error_row(ui, app, &message, Some(Page::Home));
                },
            );
            return;
        }
    };
    let mut seen = std::collections::HashSet::new();
    let items: Vec<ShelfItem> = history
        .iter()
        .filter(|entry| entry.track.id.as_deref().is_some_and(|id| seen.insert(id)))
        .take(COMPACT_COLUMNS * COMPACT_ROWS)
        .map(|entry| ShelfItem::Track(entry.track.clone()))
        .collect();
    if items.is_empty() {
        return;
    }
    let shelf = crate::api::models::Shelf {
        title: gettext(app.locale, "Recently played").into_owned(),
        items,
        layout: ShelfLayout::Compact,
        ..Default::default()
    };
    compact_shelf(app, ui, "recent", &shelf);
}

fn top_artists(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let artists = match app.home.top_artists.clone() {
        Loadable::Loaded(artists) => artists,
        Loadable::Loading | Loadable::NotLoaded => {
            skeleton::loading(ui, "top-artists");
            skeleton::shelf(
                ui,
                &palette,
                Some(&gettext(app.locale, "Your top artists")),
                true,
            );
            return;
        }
        Loadable::Failed(message) => {
            widgets::shelf(
                ui,
                &palette,
                "top-artists",
                &gettext(app.locale, "Your top artists"),
                |ui| {
                    widgets::error_row(ui, app, &message, Some(Page::Home));
                },
            );
            return;
        }
    };
    if artists.is_empty() {
        return;
    }
    widgets::shelf(
        ui,
        &palette,
        "top-artists",
        &gettext(app.locale, "Your top artists"),
        |ui| {
            for artist in artists.iter() {
                let context_here = app.playing_context_is(artist.uri.as_str());
                let playing_here = context_here && app.believed_playing();
                let card_art = app.art_px(widgets::CARD_ART);
                let card = widgets::card(
                    ui,
                    app,
                    pick_image(&artist.images, card_art),
                    &artist.name,
                    &gettext(app.locale, "Artist"),
                    widgets::CardCover::portrait(playing_here),
                );
                if card.play {
                    if context_here {
                        app.actions.push(Action::TogglePlay);
                    } else {
                        app.actions.push(Action::PlayContext {
                            uri: artist.uri.clone(),
                            offset_uri: None,
                            offset_index: None,
                        });
                    }
                }
                if card.clicked {
                    app.actions
                        .push(Action::Open(Page::Artist(artist.id.clone())));
                }
                widgets::context_drag_source(
                    ui,
                    &card.response,
                    &artist.uri,
                    &artist.name,
                    pick_image(&artist.images, 64),
                );
                egui::Popup::context_menu(&card.response)
                    .id(widgets::menu_id(ui, "home-top_artists-menu", &artist.uri))
                    .frame(widgets::menu_frame(&palette))
                    .show(|ui| {
                        widgets::artist_menu(ui, app, artist);
                    });
            }
        },
    );
}

/// A song list's rows, kept from pass to pass while its list is the same:
/// each pass would otherwise copy every song and its link.
#[derive(Clone)]
pub(super) struct ListRows {
    source: Arc<Vec<crate::api::models::Track>>,
    pub items: Arc<Vec<PlayableItem>>,
    pub uris: Arc<[String]>,
}

/// The rows of `tracks`, kept under `id` while `tracks` is the same list.
pub(super) fn list_rows(
    ui: &egui::Ui,
    id: egui::Id,
    tracks: &Arc<Vec<crate::api::models::Track>>,
) -> ListRows {
    if let Some(rows) = ui.data(|d| d.get_temp::<ListRows>(id))
        && Arc::ptr_eq(&rows.source, tracks)
    {
        return rows;
    }
    let rows = ListRows {
        source: Arc::clone(tracks),
        items: Arc::new(tracks.iter().cloned().map(PlayableItem::Track).collect()),
        uris: tracks.iter().map(|track| track.uri.clone()).collect(),
    };
    ui.data_mut(|d| d.insert_temp(id, rows.clone()));
    rows
}

fn track_list(
    app: &mut App,
    ui: &mut egui::Ui,
    title: &str,
    tracks: Loadable<Arc<Vec<crate::api::models::Track>>>,
    limit: usize,
    title_page: Option<Page>,
    more_label: Option<&str>,
) {
    let palette = app.palette;
    let tracks = match tracks {
        Loadable::Loaded(tracks) => tracks,
        Loadable::Loading | Loadable::NotLoaded => {
            if let Some(page) = title_page {
                if theme::link(ui, title, theme::bold(17.0), palette.text).clicked() {
                    app.actions.push(Action::Open(page));
                }
            } else {
                theme::section_title(ui, &palette, title);
            }
            ui.add_space(4.0);
            skeleton::track_rows(
                ui,
                &palette,
                limit.min(5),
                48.0,
                skeleton::Columns::PLAYLIST,
            );
            ui.add_space(16.0);
            return;
        }
        Loadable::Failed(message) => {
            theme::section_title(ui, &palette, title);
            widgets::error_row(ui, app, &message, Some(title_page.unwrap_or(Page::Home)));
            ui.add_space(12.0);
            return;
        }
    };
    if tracks.is_empty() {
        return;
    }
    if let Some(page) = title_page {
        if theme::link(ui, title, theme::bold(17.0), palette.text).clicked() {
            app.actions.push(Action::Open(page));
        }
    } else {
        theme::section_title(ui, &palette, title);
    }
    ui.add_space(4.0);
    let rows = list_rows(ui, egui::Id::new(("home-list-rows", title)), &tracks);
    let context = RowContext::Uris(Arc::clone(&rows.uris));
    for (index, item) in rows.items.iter().take(limit).enumerate() {
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index,
                number: None,
                item,
                context: &context,
                show_cover: true,
                numbered: true,
                show_album: true,
                added_at: None,
                show_added: false,
                added_by: None,
                show_added_by: false,
                compact: false,
                shift: 0.0,
                picked: false,
                picked_songs: &[],
            },
        );
    }
    if let Some(label) = more_label
        && tracks.len() > limit
        && theme::link(ui, label, theme::semibold(14.0), palette.secondary).clicked()
    {
        app.actions.push(Action::Open(Page::TopSongs));
    }
    ui.add_space(16.0);
}

fn top_tracks(app: &mut App, ui: &mut egui::Ui) {
    let tracks = app.home.top_tracks.clone();
    let title = gettext(app.locale, "Your top tracks");
    let more = gettext(app.locale, "Show more top tracks");
    track_list(
        app,
        ui,
        &title,
        tracks,
        10,
        Some(Page::TopSongs),
        Some(&more),
    );
}

fn recommendations(app: &mut App, ui: &mut egui::Ui) {
    let tracks = app.home.recommendations.clone();
    let title = gettext(app.locale, "Recommended for you");
    track_list(app, ui, &title, tracks, 20, None, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_access_tiles_ask_for_art_the_display_can_show() {
        let root = std::env::temp_dir().join(format!("tidalfast-tiles-{}", std::process::id()));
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
        crate::demo::populate(&mut app);
        let first = app.library.playlists.get().unwrap()[0].images.clone();
        let width = |url: Option<&str>| {
            first
                .iter()
                .find(|image| Some(image.url.as_str()) == url)
                .and_then(|image| image.width)
        };
        app.pixels_per_point = 1.0;
        assert_eq!(
            width(quick_access_tiles(&app)[0].image.as_deref()),
            Some(300)
        );
        app.pixels_per_point = 3.0;
        assert_eq!(
            width(quick_access_tiles(&app)[0].image.as_deref()),
            Some(300)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// TIDAL's shortcut module fills the tile grid, artists round, and the
    /// library's playlists are only the fallback.
    #[test]
    fn the_feeds_shortcut_module_fills_the_tile_grid() {
        let root = std::env::temp_dir().join(format!("tidalfast-shortcuts-{}", std::process::id()));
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
        crate::demo::populate(&mut app);
        let library: Vec<String> = quick_access_tiles(&app)
            .into_iter()
            .map(|tile| tile.name)
            .collect();
        assert!(!library.is_empty(), "no shortcuts: the library's playlists");
        let recommended = serde_json::json!({"type": "HORIZONTAL_LIST", "moduleId": "recommended",
            "title": "Recommended for you", "items": [
                {"type": "PLAYLIST", "data": {"uuid": "bbbbbbbb-0000-4000-8000-000000000004",
                    "title": "Sample Pick"}}]});
        let feed = serde_json::json!({"items": [
            {"type": "SHORTCUT_LIST", "moduleId": "shortcuts", "title": "", "items": [
                {"type": "ARTIST", "data": {"id": 3, "name": "Sample Artist"}},
                {"type": "PLAYLIST", "data": {"uuid": "bbbbbbbb-0000-4000-8000-000000000003",
                    "title": "Sample Daily"}}]},
            recommended]});
        app.home.shelves =
            Loadable::Loaded(Arc::new(crate::api::tidal::pages::feed_shelves(&feed)));
        let tiles = quick_access_tiles(&app);
        let names: Vec<&str> = tiles.iter().map(|tile| tile.name.as_str()).collect();
        assert_eq!(names, ["Sample Artist", "Sample Daily"]);
        assert!(tiles[0].round && !tiles[1].round);
        assert!(matches!(tiles[0].page, Page::Artist(_)));
        // Still loading: no tiles that would be swapped a moment later.
        app.home.shelves = Loadable::Loading;
        assert!(quick_access_tiles(&app).is_empty());
        // The feed has no shortcut module: the library's playlists.
        let plain = serde_json::json!({"items": [feed["items"][1].clone()]});
        app.home.shelves =
            Loadable::Loaded(Arc::new(crate::api::tidal::pages::feed_shelves(&plain)));
        let fallback: Vec<String> = quick_access_tiles(&app)
            .into_iter()
            .map(|tile| tile.name)
            .collect();
        assert_eq!(fallback, library);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn compact_grid_columns_follow_width() {
        assert_eq!(compact_columns(1084.8), 3);
        assert_eq!(compact_columns(680.0), 3);
        assert_eq!(compact_columns(580.0), 2);
        assert_eq!(compact_columns(300.0), 1);
        assert_eq!(compact_columns(10.0), 1);
    }

    #[test]
    fn light_mode_quick_access_tile_hover_and_video_explicit_badge() {
        let root = crate::paths::unique_test_dir("home-light-video");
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
        app.palette = crate::theme::Palette::light();
        let feed = serde_json::json!({"items": [
            {"type": "SHORTCUT_LIST", "moduleId": "shortcuts", "title": "", "items": [
                {"type": "PLAYLIST", "data": {"uuid": "p1", "title": "My Daily Discovery"}}
            ]}
        ]});
        app.home.shelves =
            Loadable::Loaded(Arc::new(crate::api::tidal::pages::feed_shelves(&feed)));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 300.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(pos2(40.0, 28.0))],
                ..Default::default()
            },
            |ui| {
                quick_access(&mut app, ui);
            },
        );
        out.textures_delta.clear();
        let dark_tile = egui::Color32::from_rgb(0x1c, 0x1c, 0x1c);
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == dark_tile)),
            "Light-mode quick-access tile hover must not paint dark #1c1c1c"
        );
        assert!(
            out.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == app.palette.surface_hover)
            ),
            "Light-mode quick-access tile hover must use palette.surface_hover"
        );

        // Explicit video in compact_item draws the Explicit badge ("E").
        let video = ShelfItem::Video(crate::api::models::Video {
            id: "v1".into(),
            name: "Explicit Video".into(),
            artist: "Artist".into(),
            explicit: true,
            ..Default::default()
        });
        let mut video_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                compact_item(
                    &mut app,
                    ui,
                    ("compact-video", 0),
                    Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 56.0)),
                    &video,
                    crate::api::models::CardMark::default(),
                );
            },
        );
        video_out.textures_delta.clear();
        let has_e = video_out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text() == "E",
            _ => false,
        });
        assert!(has_e, "explicit video in compact_row must render E badge");
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
