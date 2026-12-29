//! Home's Staff Picks and Uploads tabs: TIDAL's `editorial` and `uploads`
//! v2 feeds. Card shelves as For you draws them (with the uploads' badges),
//! three-column song grids ("Songs on repeat", "Uploads for you") with a
//! "…" menu per song, and the wide "Featured" editorial cards.

use std::sync::Arc;

use egui::{CornerRadius, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{
    CardMark, PlayableItem, Promo, PromoLink, Shelf, ShelfItem, ShelfLayout, join_names, pick_image,
};
use crate::app::App;
use crate::i18n::gettext;
use crate::luna::dom_anchors;
use crate::model::{Action, Loadable, Page};
use crate::theme::{self, Icon, Palette};

use super::skeleton;
use super::widgets;

/// The tabs over Home, by the v2 feed each reads (`None`: For you).
pub const TABS: [Option<&str>; 3] = [None, Some("editorial"), Some("uploads")];

/// The tabs Home shows: without Uploads when the account hides that tab.
pub fn visible_tabs(hide_uploads: bool) -> impl Iterator<Item = Option<&'static str>> {
    TABS.into_iter()
        .filter(move |tab| !(hide_uploads && *tab == Some("uploads")))
}

/// A song row in a compact grid.
const SONG_ROW: f32 = 72.0;
/// The cover in a song row.
const SONG_COVER: f32 = 56.0;
/// The rows of a compact grid.
const SONG_ROWS: usize = 3;
/// The most columns of a compact grid, the narrowest one, and the gap
/// between them: TIDAL drops to two and one column as the page narrows.
const SONG_COLUMNS: usize = 3;
const SONG_COLUMN_MIN: f32 = 200.0;
const SONG_GAP: f32 = 32.0;

/// How many columns a compact grid `width` wide has.
fn song_columns(width: f32) -> usize {
    (((width + SONG_GAP) / (SONG_COLUMN_MIN + SONG_GAP)).floor() as usize).clamp(1, SONG_COLUMNS)
}
/// A Featured card's image: TIDAL's promotion art is 550 x 400.
const PROMO_ASPECT: f32 = 400.0 / 550.0;

/// The label of a Home tab.
pub fn label(app: &App, tab: Option<&str>) -> String {
    match tab {
        Some("editorial") => gettext(app.locale, "Staff Picks").into_owned(),
        Some(_) => gettext(app.locale, "Uploads").into_owned(),
        None => gettext(app.locale, "For you").into_owned(),
    }
}

/// Asks for the shelves of `feed` unless they are loaded or on their way.
pub fn ensure(app: &mut App, feed: &'static str) {
    let state = app.home_tabs.entry(feed.to_string()).or_default();
    if app.network_reachable && state.needs_load() {
        *state = Loadable::Loading;
        app.backend
            .api(crate::backend::ApiRequest::HomeTab { feed: feed.into() });
    }
}

/// The shelves of the Staff Picks or Uploads tab.
pub fn show(app: &mut App, ui: &mut egui::Ui, feed: &'static str) {
    let palette = app.palette;
    ensure(app, feed);
    let shelves = match app.home_tabs.get(feed) {
        Some(Loadable::Loaded(shelves)) => shelves.clone(),
        Some(Loadable::Failed(message)) => {
            let message = message.clone();
            widgets::error_row(ui, app, &message, Some(Page::Home));
            return;
        }
        _ => {
            for index in 0..3 {
                skeleton::loading(ui, ("home-tab", feed, index));
                skeleton::shelf(ui, &palette, None, false);
            }
            return;
        }
    };
    for (index, shelf) in shelves.iter().enumerate() {
        let id = format!("home-{feed}-{index}");
        if shelf.layout == ShelfLayout::Shortcuts {
            continue;
        }
        if shelf.items.is_empty() && shelf.promos.is_empty() {
            if shelf.pending {
                skeleton::loading(ui, &id);
                skeleton::shelf(ui, &palette, Some(&shelf.title), false);
            }
            continue;
        }
        ui.scope(|ui| {
            skeleton::fade_in(ui, &id);
            let more = if !shelf.promos.is_empty() {
                featured(app, ui, &id, shelf, FeaturedRow::Feed)
            } else if shelf.layout == ShelfLayout::Compact {
                let all_tracks = shelf
                    .items
                    .iter()
                    .all(|item| matches!(item, ShelfItem::Track(_)));
                if all_tracks {
                    songs(app, ui, &id, shelf)
                } else {
                    super::home::compact_shelf(app, ui, &id, shelf)
                }
            } else {
                cards(app, ui, &id, shelf)
            };
            if more && let Some(path) = &shelf.more {
                super::explore::open(app, path, &shelf.title);
            }
        });
    }
}

/// A shelf's title with its (i) when TIDAL adds one, and its subtitle.
/// Returns whether View all was clicked.
fn heading(
    app: &App,
    ui: &mut egui::Ui,
    shelf: &Shelf,
    arrows: Option<(bool, bool)>,
) -> (i8, bool) {
    let palette = app.palette;
    let view_all = gettext(app.locale, "View all");
    let more = shelf.more.as_ref().map(|_| view_all.as_ref());
    let top = ui.cursor().top();
    let left = ui.cursor().left();
    let result = match arrows {
        Some(arrows) => widgets::section_header_more(ui, &palette, &shelf.title, arrows, more),
        None => (
            0,
            widgets::section_header_link(ui, &palette, &shelf.title, more),
        ),
    };
    if shelf.info {
        let color = super::plugin_dom::subheadline_color(super::plugin_dom::market_text(&palette));
        let width = super::plugin_dom::subheadline_galley(
            ui,
            shelf.title.clone(),
            super::plugin_dom::subheadline_font(19.0),
            color,
        )
        .size()
        .x;
        let rect = Rect::from_center_size(pos2(left + width + 14.0, top + 13.0), Vec2::splat(16.0));
        let response = ui
            .interact(
                rect,
                ui.id().with(("shelf-info", &shelf.title)),
                Sense::hover(),
            )
            .on_hover_text(shelf.subtitle.clone().unwrap_or_default());
        let color = if response.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        Icon::Info.image(color, 16.0).paint_at(ui, rect);
    }
    if let Some(subtitle) = &shelf.subtitle {
        let galley = crate::bidi::layout(
            ui.painter(),
            subtitle,
            theme::regular(14.0),
            palette.secondary,
            ui.available_width(),
            1,
            None,
        );
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        ui.painter().galley(
            pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            palette.secondary,
        );
    }
    result
}

/// A row of cards, as For you draws them, with the uploads' badges.
fn cards(app: &mut App, ui: &mut egui::Ui, id: &str, shelf: &Shelf) -> bool {
    widgets::shelf_sized_with_header(
        ui,
        id,
        widgets::CardSizing::FEED,
        true,
        app,
        |app, ui, arrows| heading(app, ui, shelf, arrows),
        |app, ui| {
            for (index, item) in shelf.items.iter().enumerate() {
                let mark = shelf.marks.get(index).copied().unwrap_or_default();
                super::home::tidal_card_marked(app, ui, item, false, mark);
            }
        },
    )
}

/// TIDAL's `COMPACT_GRID_CARD`: songs three to a row, each with its cover,
/// title (and badges), artists and a "…" menu at the column's end.
fn songs(app: &mut App, ui: &mut egui::Ui, id: &str, shelf: &Shelf) -> bool {
    let (_, more) = heading(app, ui, shelf, None);
    ui.add_space(16.0);
    let tracks: Vec<(usize, &crate::api::models::Track)> = shelf
        .items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            ShelfItem::Track(track) => Some((index, track)),
            _ => None,
        })
        .collect();
    let uris: Arc<[String]> = tracks
        .iter()
        .map(|(_, track)| track.uri.clone())
        .collect::<Vec<_>>()
        .into();
    let width = ui.available_width();
    let columns = song_columns(width);
    let column = (width - SONG_GAP * (columns - 1) as f32) / columns as f32;
    // Three rows tall whatever the width: a narrower page shows fewer
    // columns, not more rows.
    let shown = tracks.len().min(columns * SONG_ROWS);
    let rows = shown.min(SONG_ROWS);
    let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * SONG_ROW), Sense::hover());
    for (position, (index, track)) in tracks.iter().take(shown).enumerate() {
        // TIDAL fills the grid down each column first.
        let col = position / rows.max(1);
        let row = position % rows.max(1);
        let rect = Rect::from_min_size(
            pos2(
                area.left() + col as f32 * (column + SONG_GAP),
                area.top() + row as f32 * SONG_ROW,
            ),
            vec2(column, SONG_ROW),
        );
        let mark = shelf.marks.get(*index).copied().unwrap_or_default();
        song(app, ui, (id, position), rect, track, mark, &uris, position);
    }
    ui.add_space(40.0);
    more
}

#[allow(clippy::too_many_arguments)]
fn song(
    app: &mut App,
    ui: &mut egui::Ui,
    id: (&str, usize),
    rect: Rect,
    track: &crate::api::models::Track,
    mark: CardMark,
    uris: &Arc<[String]>,
    position: usize,
) {
    let palette = app.palette;
    let response = ui.interact(
        rect,
        ui.id().with(("home-song", id)),
        Sense::click_and_drag(),
    );
    let menu_rect = Rect::from_center_size(
        pos2(rect.right() - 24.0, rect.center().y),
        Vec2::splat(32.0),
    );
    let menu = ui.interact(
        menu_rect,
        ui.id().with(("home-song-menu", id)),
        Sense::click(),
    );
    let hovered = response.hovered() || menu.hovered();
    let current = app.current_track_uri().as_deref() == Some(track.uri.as_str());
    let playing = current && app.believed_playing();
    let image = track
        .album
        .as_ref()
        .and_then(|album| pick_image(&album.images, app.art_px(SONG_COVER)))
        .map(str::to_string);
    if response.drag_started_by(egui::PointerButton::Primary) {
        let shelf_item = ShelfItem::Track(track.clone());
        super::home::shelf_item_drag_source(
            ui,
            app,
            &response,
            &shelf_item,
            &track.uri,
            &track.name,
            image.as_deref(),
        );
    }
    if ui.is_rect_visible(rect) {
        let cover = Rect::from_min_size(
            pos2(rect.left(), rect.center().y - SONG_COVER / 2.0),
            Vec2::splat(SONG_COVER),
        );
        widgets::paint_cover(
            ui,
            &palette,
            image.as_deref(),
            cover,
            2.0,
            Icon::Music,
            Some(app.backend.art()),
        );
        let title_color = super::player_bar::title_ink(app, current);
        if hovered {
            ui.painter().rect_filled(
                cover,
                CornerRadius::same(2),
                egui::Color32::from_black_alpha(140),
            );
            let glyph = if playing {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            };
            glyph.image(egui::Color32::WHITE, 18.0).paint_at(
                ui,
                Rect::from_center_size(cover.center(), Vec2::splat(18.0)),
            );
        } else if playing {
            ui.painter().rect_filled(
                cover,
                CornerRadius::same(2),
                egui::Color32::from_black_alpha(110),
            );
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
        let title = crate::bidi::layout(
            ui.painter(),
            &track.name,
            theme::semibold(14.0),
            title_color,
            (room - widgets::marks_width(badges.len()) - if track.explicit { 24.0 } else { 0.0 })
                .max(1.0),
            1,
            None,
        );
        let title_rect = Rect::from_min_size(
            pos2(left, rect.center().y - 20.0 + 10.0 - title.size().y / 2.0),
            title.size(),
        );
        ui.painter().galley(title_rect.min, title, title_color);
        let mut after = title_rect;
        if track.explicit {
            let badge = Rect::from_min_size(
                pos2(after.right() + 8.0, after.center().y - 8.0),
                Vec2::splat(16.0),
            );
            explicit(ui, &palette, badge);
            after = badge;
        }
        widgets::paint_marks(ui, &palette, &badges, after);
        let artists = join_names(track.artists.iter().map(|artist| artist.name.as_str()));
        let subtitle = crate::bidi::layout(
            ui.painter(),
            &artists,
            theme::regular(14.0),
            palette.secondary,
            room,
            1,
            None,
        );
        ui.painter().galley(
            pos2(left, rect.center().y + 10.0 - subtitle.size().y / 2.0),
            subtitle,
            palette.secondary,
        );
        // TIDAL's "…" is white at 35 % until it is pointed at.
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
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, track.name.clone())
    });
    if response.clicked() {
        if current {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayUris {
                uris: uris.to_vec(),
                index: position as u32,
            });
        }
    }
    widgets::show_menu_popup(
        &menu,
        Some(ui.make_persistent_id(("home-song-popup", id, &track.uri))),
        palette,
        |ui| {
            widgets::item_menu(
                ui,
                app,
                &PlayableItem::Track(track.clone().into()),
                None,
                None,
            )
        },
    );
    widgets::show_context_menu(
        &response,
        Some(ui.make_persistent_id(("home-song-context", id, &track.uri))),
        palette,
        |ui| {
            widgets::item_menu(
                ui,
                app,
                &PlayableItem::Track(track.clone().into()),
                None,
                None,
            )
        },
    );
}

fn explicit(ui: &egui::Ui, palette: &Palette, rect: Rect) {
    let (fill, ink) = if palette.dark {
        (
            egui::Color32::from_gray(0xe6),
            egui::Color32::from_rgb(0x10, 0x10, 0x10),
        )
    } else {
        (palette.secondary, palette.window)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "E",
        theme::bold(10.0),
        ink,
    );
}

/// How TIDAL lays a row of promotion cards out. Both rows size the cards
/// to fill the width exactly, and show the paging arrows only when the
/// cards run past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FeaturedRow {
    /// A page's promotion module (Explore, genre pages, Videos): TIDAL's
    /// horizontal scroller with 250-point boxes, as many cards across as
    /// whole boxes fit (six when none does), 24 apart; arrows when there
    /// are more cards than that.
    Module,
    /// Home's tabs (a feed's MAGAZINE cards): as many 300-point cards as
    /// fit, one to eight, 16 apart; arrows when the cards' widths alone
    /// pass the row's.
    Feed,
}

impl FeaturedRow {
    fn gap(self) -> f32 {
        match self {
            FeaturedRow::Module => 24.0,
            FeaturedRow::Feed => 16.0,
        }
    }

    /// How many cards a row `width` wide shows at once.
    fn columns(self, width: f32) -> usize {
        match self {
            FeaturedRow::Module => match (width / 250.0).floor() {
                n if n >= 1.0 => n as usize,
                _ => 6,
            },
            FeaturedRow::Feed => ((width / 300.0).floor().max(1.0) as usize).min(8),
        }
    }

    /// A card's width in a row `width` wide.
    fn card_width(self, width: f32) -> f32 {
        let columns = self.columns(width) as f32;
        ((width - (columns - 1.0) * self.gap()) / columns).max(1.0)
    }

    /// Whether `count` cards in a row `width` wide have paging arrows.
    fn arrows(self, width: f32, count: usize) -> bool {
        match self {
            FeaturedRow::Module => count > self.columns(width),
            FeaturedRow::Feed => self.card_width(width) * count as f32 > width,
        }
    }
}

/// A shelf of promotions ("Featured", Videos' "WATCH" cards): wide
/// editorial cards, the image over a cyan capital kicker, a title and a
/// line of text, laid out as `row` says.
pub(super) fn featured(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    shelf: &Shelf,
    row: FeaturedRow,
) -> bool {
    let width = ui.available_width();
    // A hair under the card's width, so the shelf counts the same columns.
    let sizing = widgets::CardSizing {
        min_width: (row.card_width(width) - 0.01).max(0.5),
        gap: row.gap(),
    };
    widgets::shelf_sized_with_header(
        ui,
        id,
        sizing,
        row.arrows(width, shelf.promos.len()),
        app,
        |app, ui, arrows| heading(app, ui, shelf, arrows),
        |app, ui| {
            for promo in &shelf.promos {
                promo_card(app, ui, promo);
            }
        },
    )
}

/// A Featured card's height: the image, then TIDAL's text block: 16 under
/// the image, the kicker (10/12), 8, the title (18/24), 4, the text
/// (14/20). The title takes two lines when there is no text, else one;
/// the text up to two.
fn promo_height(width: f32, title_lines: usize, text_lines: usize) -> f32 {
    (width * PROMO_ASPECT).round()
        + 16.0
        + 12.0
        + 8.0
        + 24.0 * title_lines as f32
        + 4.0
        + 20.0 * text_lines as f32
}

fn promo_card(app: &mut App, ui: &mut egui::Ui, promo: &Promo) {
    let palette = app.palette;
    let width = widgets::card_width(ui);
    let image_height = (width * PROMO_ASPECT).round();
    let no_text = promo.text.trim().is_empty();
    let title = crate::bidi::layout(
        ui.painter(),
        &promo.title,
        theme::semibold(18.0),
        palette.text,
        width,
        if no_text { 2 } else { 1 },
        Some('\u{2026}'),
    );
    let text = crate::bidi::layout(
        ui.painter(),
        &promo.text,
        theme::semibold(14.0),
        palette.secondary,
        width,
        2,
        Some('\u{2026}'),
    );
    let title_lines = title.rows.len().max(1);
    let text_lines = if no_text { 0 } else { text.rows.len().max(1) };
    let height = promo_height(width, title_lines, text_lines);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let image_rect = Rect::from_min_size(rect.min, vec2(width, image_height));
        let corner = CornerRadius::same(4);
        let painted = promo.image.as_ref().is_some_and(|url| {
            widgets::paint_backdrop_image_rounded(
                ui,
                url,
                image_rect,
                Some(app.backend.art()),
                corner,
            )
        });
        if !painted {
            skeleton::paint(ui, &palette, image_rect, 4.0);
        }
        if response.hovered() {
            ui.painter()
                .rect_filled(image_rect, corner, egui::Color32::from_black_alpha(40));
        }
        let mut y = image_rect.bottom() + 16.0;
        // Each line's box and its words', for Luna's tree.
        let noting = super::plugin_dom::on();
        let line = |words: &str, top: f32, height: f32, width: f32| {
            (noting && !words.trim().is_empty()).then(|| dom_anchors::PromoLine {
                words: words.to_string(),
                line: super::plugin_dom::rect(Rect::from_min_size(
                    pos2(rect.left(), top),
                    vec2(rect.width(), height),
                )),
                rect: super::plugin_dom::rect(Rect::from_min_size(
                    pos2(rect.left(), top),
                    vec2(width.min(rect.width()), height),
                )),
            })
        };
        let mut lines: [Option<dom_anchors::PromoLine>; 3] = Default::default();
        if !promo.kicker.is_empty() {
            let kicker = promo.kicker.to_uppercase();
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &kicker,
                0.0,
                egui::TextFormat {
                    font_id: theme::semibold(10.0),
                    color: palette.accent,
                    extra_letter_spacing: if crate::bidi::is_rtl(&kicker) {
                        0.0
                    } else {
                        1.2
                    },
                    ..Default::default()
                },
            );
            job.wrap = egui::text::TextWrapping {
                max_width: width.max(1.0),
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('\u{2026}'),
            };
            let mut galley = ui.painter().layout_job(job);
            crate::bidi::reorder(&mut galley);
            let kicker_w = galley.size().x;
            let kicker_rect = Rect::from_min_size(pos2(rect.left(), y), vec2(width, 12.0));
            ui.painter()
                .with_clip_rect(kicker_rect.intersect(ui.clip_rect()))
                .galley(
                    pos2(rect.left(), y + (12.0 - galley.size().y) / 2.0),
                    galley,
                    palette.accent,
                );
            lines[0] = line(&kicker, y, 12.0, kicker_w);
        }
        y += 12.0 + 8.0;
        let title_block = 24.0 * title_lines as f32;
        let title_height = title.size().y;
        lines[1] = line(&promo.title, y, title_block, title.size().x);
        ui.painter().galley(
            pos2(rect.left(), y + (title_block - title_height) / 2.0),
            title,
            palette.text,
        );
        y += title_block + 4.0;
        if text_lines > 0 {
            let text_block = 20.0 * text_lines as f32;
            let text_height = text.size().y;
            lines[2] = line(&promo.text, y, text_block, text.size().x);
            ui.painter().galley(
                pos2(rect.left(), y + (text_block - text_height) / 2.0),
                text,
                palette.secondary,
            );
        }
        if noting {
            super::plugin_dom::promo_card(dom_anchors::PromoCard {
                shelf: None,
                rect: super::plugin_dom::rect(rect),
                image: super::plugin_dom::rect(image_rect),
                text: super::plugin_dom::rect(Rect::from_min_max(
                    pos2(rect.left(), image_rect.bottom()),
                    rect.max,
                )),
                lines,
            });
        }
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, promo.title.clone())
    });
    if response.clicked() {
        open_promo(app, promo);
    }
    if let Some(item) = &promo.item {
        widgets::show_context_menu(
            &response,
            Some(widgets::menu_id(ui, "promo-item-menu", &promo.title)),
            palette,
            |ui| super::home::shelf_item_menu(ui, app, item),
        );
    }
}

/// Opens what a promotion links to, as TIDAL does: its item, a TIDAL page
/// in the page view, or a web page (TIDAL Magazine) in the browser.
fn open_promo(app: &mut App, promo: &Promo) {
    let Some(item) = &promo.item else {
        match &promo.link {
            Some(PromoLink::Page(path)) => super::explore::open(app, path, &promo.title),
            Some(PromoLink::Url(url)) => app.actions.push(Action::OpenUrl(url.clone())),
            None => {}
        }
        return;
    };
    let page = match item {
        ShelfItem::Album(album) => Page::Album(album.id.clone()),
        ShelfItem::Playlist(playlist) => Page::Playlist(playlist.id.clone()),
        ShelfItem::Artist(artist) => Page::Artist(artist.id.clone()),
        ShelfItem::Mix(mix) => Page::Mix(mix.id.clone()),
        ShelfItem::Track(track) => match &track.album {
            Some(album) if !album.id.is_empty() => Page::Album(album.id.clone()),
            _ => return,
        },
        // A video plays, like a song.
        ShelfItem::Video(video) => {
            let from = crate::model::PlayingFrom {
                name: gettext(app.locale, "Home").into_owned(),
                page: Some(Page::Home),
            };
            super::videos::play_from(app, video, &[], Some(&from));
            return;
        }
    };
    app.actions.push(Action::Open(page));
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    /// TIDAL's compact grid at 1440 (1085 wide) has three columns 32 apart,
    /// two at 900 and one when it is narrow, always three rows tall.
    #[test]
    fn song_grid_columns_follow_the_width_as_tidals_do() {
        assert_eq!(SONG_GAP, 32.0);
        assert_eq!(SONG_ROWS, 3);
        assert_eq!(song_columns(1084.8), 3);
        assert_eq!(song_columns(680.0), 3);
        assert_eq!(song_columns(580.0), 2);
        assert_eq!(song_columns(300.0), 1);
        assert_eq!(song_columns(10.0), 1);
    }

    /// A Featured card at 1440 is 350.9 wide: a 255-high image and 84 of
    /// text with a one-line title and one line of text; 20 more for each
    /// further line (TIDAL 2.47.0's Uploads cards are 293 and 313 high at
    /// 287.2 wide).
    #[test]
    fn featured_card_height_is_image_plus_tidals_text_block() {
        assert_eq!(promo_height(350.9, 1, 1), 255.0 + 84.0);
        assert_eq!(promo_height(287.2, 1, 1), 293.0);
        assert_eq!(promo_height(287.2, 1, 2), 313.0);
        assert_eq!(promo_height(275.2, 1, 1), 284.0);
    }

    /// Explore's Featured (TIDAL 2.47.0's horizontal scroller, 250-point
    /// boxes 24 apart): 275.2 wide, five across, in the 1472 column of a
    /// 2121 window; 238.7, three across, in a 764 one; no arrows for its
    /// three cards at either.
    #[test]
    fn explores_featured_row_counts_tidals_250_point_boxes() {
        let row = FeaturedRow::Module;
        assert_eq!(row.gap(), 24.0);
        assert_eq!(row.columns(1472.0), 5);
        assert!((row.card_width(1472.0) - 275.2).abs() < 0.05);
        assert_eq!(row.columns(764.0), 3);
        assert!((row.card_width(764.0) - 238.67).abs() < 0.05);
        assert_eq!(row.columns(1085.0), 4);
        assert_eq!(row.columns(499.0), 1);
        assert!(!row.arrows(1472.0, 3));
        assert!(!row.arrows(764.0, 3));
        assert!(row.arrows(600.0, 3), "two across, three cards");
        assert!(!row.arrows(1472.0, 5));
        assert!(row.arrows(1472.0, 6));
    }

    /// Home's Featured (TIDAL 2.47.0's feed row, 300-point cards 16 apart):
    /// three across at 1085 (350.9), five at 1500 (287.2), two at 772
    /// (378), three at 1140 (369.3), with arrows for its ten cards.
    #[test]
    fn homes_featured_row_counts_tidals_300_point_cards() {
        let row = FeaturedRow::Feed;
        assert_eq!(row.gap(), 16.0);
        for (width, columns, card) in [
            (1085.0, 3, 351.0),
            (1500.0, 5, 287.2),
            (772.0, 2, 378.0),
            (1140.0, 3, 369.33),
        ] {
            assert_eq!(row.columns(width), columns, "{width}");
            assert!((row.card_width(width) - card).abs() < 0.05, "{width}");
            assert!(row.arrows(width, 10));
        }
        assert_eq!(row.columns(200.0), 1);
        assert_eq!(row.columns(3000.0), 8);
        assert!(!row.arrows(1085.0, 3));
        assert!(row.arrows(1085.0, 4));
    }

    #[test]
    fn hiding_uploads_leaves_for_you_and_staff_picks() {
        assert!(visible_tabs(false).eq(TABS));
        assert!(visible_tabs(true).eq([None, Some("editorial")]));
    }
}
