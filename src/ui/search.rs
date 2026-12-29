//! The Search page.

use std::sync::Arc;

use egui::{Align, CornerRadius, Layout, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::{Artist, PlayableItem, SearchResults, TopHit, pick_image};
use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::luna::dom::Position;
use crate::model::{Action, Loadable, Page, RowContext, SearchFilter};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets::{self, TrackRow};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    if app.search.committed.is_empty() && app.search.typed_at.is_none() {
        recent(app, ui);
        return;
    }
    // TIDAL: the pills 24 under the header, 36 in from the page's edges,
    // in its order: Top results, Profiles, then the kinds in the order the
    // top results first show them, Videos last.
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(super::collection::HERO_TOP + 1.0);
    let order = match &app.search.results {
        Loadable::Loaded(results) => pill_order(results),
        _ => pill_order(&SearchResults::default()),
    };
    let labels: Vec<_> = order.iter().map(|f| (*f, f.label(app.locale))).collect();
    let mut chosen = None;
    let pills_bg = if super::plugin_dom::on() {
        Some((
            ui.painter().add(egui::Shape::Noop),
            ui.painter().add(egui::Shape::Noop),
        ))
    } else {
        None
    };
    let bar_resp = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 0))
        .show(ui, |ui| {
            // TIDAL keeps the pills in one row that scrolls sideways when
            // the page (beside an open queue or lyrics panel, or a narrow
            // window) is too narrow for them, cut at the page's padding
            // with no arrow: the wheel and a drag move it, and the ones
            // past the edge can still be reached.
            chosen = filter_pills(ui, &labels, app.search.filter);
        });
    if let Some((area_slot, pills_slot)) = pills_bg {
        use crate::luna::dom_anchors::keys;
        let bar_rect =
            Rect::from_x_y_ranges(ui.max_rect().x_range(), bar_resp.response.rect.y_range());
        for (slot, key) in [
            (area_slot, keys::SEARCH_PILLS_AREA),
            (pills_slot, keys::SEARCH_PILLS),
        ] {
            if let Some(look) = super::plugin_dom::anchor_look(key).filter(|l| l.paints_box()) {
                super::plugin_dom::paint_box_in(ui, slot, key, &look, bar_rect);
                look.claim();
            }
            super::plugin_dom::part_layer(ui, key);
        }
    }
    if let Some(filter) = chosen {
        app.actions.push(Action::SetSearchFilter(filter));
    }
    // The hairline 24 under the pills (12 of that is the row's own room
    // for its scrollbar), the results 8 below it.
    ui.add_space(24.0 - PILLS_ROOM);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(
        line,
        0.0,
        if palette.tidal_dark() {
            egui::Color32::from_white_alpha(20)
        } else {
            palette.hairline()
        },
    );
    ui.add_space(8.0);
    // Plugins put their own results first (KoreanSearch's overlay).
    if super::plugin_dom::on() {
        // In TIDAL's results box (a box without children takes a prepend as
        // an append), or, before the page had its anchor, first in the main
        // content.
        let mut drawn = false;
        for (key, position) in [
            (crate::luna::dom_anchors::keys::SEARCH_HEAD, Position::After),
            (
                crate::luna::dom_anchors::keys::SEARCH_TOP,
                Position::Prepend,
            ),
            (crate::luna::dom_anchors::keys::SEARCH_TOP, Position::Append),
            (crate::luna::dom_anchors::keys::PAGE, Position::Prepend),
            (crate::luna::dom_anchors::keys::PAGE, Position::Append),
            (
                crate::luna::dom_anchors::keys::MAIN_CONTENT,
                Position::Prepend,
            ),
        ] {
            drawn |= super::plugin_slots::inline(ui, key, position);
        }
        if drawn {
            ui.add_space(8.0);
        }
    }
    if app.settings.offline_mode {
        let hint = gettext(
            app.locale,
            "Search needs a connection. Turn off offline mode to search TIDAL.",
        );
        super::downloads::offline_blank_with(app, ui, &hint);
        return;
    }
    let pending = app.search.catalogue_pending || app.search.playlists_pending;
    let shown = matches!(app.search.results, Loadable::Loaded(_));
    if pending && !shown {
        // Earlier results stay while new ones are on their way, as TIDAL's.
        skeleton::loading(ui, "search-results");
        skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
    }
    if let Some(error) = app.search.error.clone() {
        widgets::error_row(ui, app, &error, None);
    }
    let results = match &app.search.results {
        Loadable::Loaded(results) => results.clone(),
        Loadable::Loading | Loadable::NotLoaded => {
            if !pending {
                skeleton::loading(ui, "search-results");
                skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
            }
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            if app.search.error.is_none() {
                widgets::error_row(ui, app, &error, None);
            }
            return;
        }
    };
    if results.is_empty() && (pending || app.search.error.is_some()) {
        return;
    }
    if let Some(suggestion) = shown_did_you_mean(&results, &app.search.committed) {
        did_you_mean(app, ui, &suggestion);
    }
    if results.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Search,
            // Translators: {query} is the text the user searched for.
            &gettext(app.locale, "No results for “{query}”")
                .replace("{query}", &app.search.committed),
            &gettext(app.locale, "Check the spelling, or try fewer words."),
        );
        return;
    }
    match app.search.filter {
        SearchFilter::All => {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(12, 0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if let Some(genre) = results.genres.first() {
                        genre_card(app, ui, genre);
                    }
                    all(app, ui, &results);
                });
        }
        SearchFilter::Songs => {
            if results.tracks.as_ref().is_none_or(|p| p.items.is_empty()) {
                if app.search.catalogue_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Songs);
                }
            } else {
                let heading = gettext(app.locale, "Tracks");
                songs(app, ui, &heading, results.tracks.as_ref(), usize::MAX);
            }
        }
        SearchFilter::Uploads => {
            if results.uploads.as_ref().is_none_or(|p| p.items.is_empty()) {
                if app.search.catalogue_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Uploads);
                }
            } else {
                let heading = gettext(app.locale, "Uploads");
                songs(app, ui, &heading, results.uploads.as_ref(), usize::MAX);
            }
        }
        SearchFilter::Artists => {
            if results.artists.as_ref().is_none_or(|p| p.items.is_empty()) {
                if app.search.catalogue_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Artists);
                }
            } else {
                artists_grid(app, ui, &results);
            }
        }
        SearchFilter::Albums => {
            if results.albums.as_ref().is_none_or(|p| p.items.is_empty()) {
                if app.search.catalogue_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Albums);
                }
            } else {
                albums_grid(app, ui, &results);
            }
        }
        SearchFilter::Playlists => {
            if results
                .playlists
                .as_ref()
                .is_none_or(|p| p.items.is_empty())
            {
                if app.search.playlists_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Playlists);
                }
            } else {
                playlists_grid(app, ui, &results);
            }
        }
        SearchFilter::Videos => {
            let videos = results
                .videos
                .as_ref()
                .map(|page| page.items.clone())
                .unwrap_or_default();
            if videos.is_empty() {
                if app.search.catalogue_pending {
                    skeleton::list_rows(ui, &palette, 6, 84.0, 64.0, false);
                } else {
                    tab_empty_state(app, ui, SearchFilter::Videos);
                }
            } else {
                ui.add_space(16.0);
                let from = crate::model::PlayingFrom {
                    name: gettext(app.locale, "Search").into_owned(),
                    page: Some(Page::Search),
                };
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(12, 0))
                    .show(ui, |ui| super::videos::grid(app, ui, &videos, Some(&from)));
            }
        }
    }
    if app.network_reachable
        && !pending
        && search_next_offset(&results, app.search.filter).is_some()
    {
        ui.add_space(16.0);
        if app.search.loading_more {
            ui.vertical_centered(|ui| {
                theme::spinner(ui, 18.0, palette.secondary);
            });
        } else {
            let mut ask_more = false;
            let footer = ui.vertical_centered(|ui| {
                if theme::pill_button(ui, &palette, &gettext(app.locale, "Load more"), false)
                    .clicked()
                {
                    ask_more = true;
                }
            });
            let near_end = footer.response.rect.top() <= ui.clip_rect().bottom() + 400.0;
            if ask_more || near_end {
                app.actions.push(Action::LoadMoreSearch);
            }
        }
        ui.add_space(16.0);
    }
}

/// Returns the next server offset for the active search filter tab, if more
/// pages remain.
pub(crate) fn search_next_offset(results: &SearchResults, filter: SearchFilter) -> Option<u32> {
    match filter {
        SearchFilter::Songs => results.tracks.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::Uploads => results.uploads.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::Artists => results.artists.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::Albums => results.albums.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::Playlists => results.playlists.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::Videos => results.videos.as_ref().and_then(|p| p.next_offset()),
        SearchFilter::All => {
            // Ranked Top Results only renders `results.top_hits`; paginating
            // category lists behind it would fetch items never displayed.
            if !results.top_hits.is_empty() {
                return None;
            }
            results
                .tracks
                .as_ref()
                .and_then(|p| p.next_offset())
                .or_else(|| results.albums.as_ref().and_then(|p| p.next_offset()))
                .or_else(|| results.artists.as_ref().and_then(|p| p.next_offset()))
                .or_else(|| results.playlists.as_ref().and_then(|p| p.next_offset()))
        }
    }
}

/// Empty state shown when one search filter tab has no hits while other tabs do.
fn tab_empty_state(app: &App, ui: &mut egui::Ui, filter: SearchFilter) {
    let locale = app.locale;
    let (icon, title) = match filter {
        SearchFilter::Songs => (Icon::Music, gettext(locale, "No tracks found")),
        SearchFilter::Uploads => (Icon::Upload, gettext(locale, "No uploads found")),
        SearchFilter::Artists => (Icon::User, gettext(locale, "No artists found")),
        SearchFilter::Albums => (Icon::Disc, gettext(locale, "No albums found")),
        SearchFilter::Playlists => (Icon::ListMusic, gettext(locale, "No playlists found")),
        SearchFilter::Videos => (Icon::Videos, gettext(locale, "No videos found")),
        SearchFilter::All => (Icon::Search, gettext(locale, "No results found")),
    };
    let body = gettext(locale, "No matching results for “{query}”.")
        .replace("{query}", &app.search.committed);
    widgets::empty_state(ui, &app.palette, icon, &title, &body);
}

/// TIDAL's correction of the query, when it is not the query itself (a
/// difference of case alone is not worth a line).
pub fn shown_did_you_mean(results: &SearchResults, committed: &str) -> Option<String> {
    results
        .did_you_mean
        .as_deref()
        .map(str::trim)
        .filter(|suggestion| {
            !suggestion.is_empty() && !suggestion.eq_ignore_ascii_case(committed.trim())
        })
        .map(str::to_string)
}

/// TIDAL's `data-test` of a search filter.
fn pill_test(filter: SearchFilter) -> &'static str {
    match filter {
        SearchFilter::All => "search-pill-top",
        SearchFilter::Songs => "search-pill-tracks",
        SearchFilter::Artists => "search-pill-artists",
        SearchFilter::Albums => "search-pill-albums",
        SearchFilter::Playlists => "search-pill-playlists",
        SearchFilter::Uploads => "search-pill-uploads",
        SearchFilter::Videos => "search-pill-videos",
    }
}

/// The room TIDAL's pill row keeps under the 40-point pills (its wrapper is
/// 52 high): where the scrollbar's thumb shows while the row is scrolled.
const PILLS_ROOM: f32 = 12.0;

/// The filter pills as one row. It scrolls sideways (the wheel, a drag, the
/// scrollbar's thumb that shows while it moves) when they do not fit, as
/// TIDAL's does, and is as it was where they do. Returns the pill pressed.
fn filter_pills(
    ui: &mut egui::Ui,
    labels: &[(SearchFilter, std::borrow::Cow<'_, str>)],
    current: SearchFilter,
) -> Option<SearchFilter> {
    let mut chosen = None;
    let page = ui.clip_rect();
    ui.scope(|ui| {
        // The wheel turns the row whichever way it spins, until it is at its
        // end; the page takes it from there. Scoped so it never leaks to the
        // rest of the search page.
        ui.style_mut().always_scroll_the_only_direction = true;
        let area = egui::ScrollArea::horizontal()
            .id_salt("search-pills")
            .auto_shrink([false, true])
            // A drag moves it with a mouse too, not only on a touch screen.
            .scroll_source(egui::scroll_area::ScrollSource::ALL);
        crate::autoscroll::show(ui, area, egui::Vec2b::new(true, false), |ui| {
            // The focus ring is drawn outside the pill: the row's clip is
            // the page's up and down, and the page's padding sideways.
            ui.set_clip_rect(Rect::from_x_y_ranges(
                ui.clip_rect().x_range(),
                page.y_range(),
            ));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (filter, label) in labels {
                    // TIDAL lights a pill only for a narrower filter: on
                    // the top results every pill is grey.
                    let selected = *filter == current;
                    let lit = selected && *filter != SearchFilter::All;
                    // TIDAL's pill is an element: a plugin's words are drawn
                    // and one it hides goes.
                    let test = pill_test(*filter);
                    let key = crate::luna::dom_anchors::keys::search_pill(test);
                    if super::plugin_dom::hidden(&key) {
                        super::plugin_dom::search_pill(test, label, None, lit);
                        continue;
                    }
                    let words = super::plugin_dom::text(
                        &crate::luna::dom_anchors::keys::search_pill_label(test),
                        label,
                    );
                    let pill = widgets::tidal_pill_as(ui, Some(&key), &words, selected, lit);
                    super::plugin_dom::search_pill(test, label, Some(pill.rect), lit);
                    if pill.clicked() {
                        chosen = Some(*filter);
                    }
                }
            });
            ui.add_space(PILLS_ROOM);
        });
    });
    chosen
}

/// "Did you mean <query>?" under the pills, as on TIDAL: the suggestion is
/// a link that searches for it.
fn did_you_mean(app: &mut App, ui: &mut egui::Ui, suggestion: &str) {
    let palette = app.palette;
    let template = gettext(app.locale, "Did you mean {query}?");
    let (before, after) = template.split_once("{query}").unwrap_or((&template, ""));
    let mut search = false;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 0,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if !before.is_empty() {
                    theme::text(
                        ui,
                        before.to_string(),
                        theme::regular(16.0),
                        palette.secondary,
                    );
                }
                if theme::link(ui, suggestion, theme::semibold(16.0), palette.text)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    search = true;
                }
                if !after.is_empty() {
                    theme::text(
                        ui,
                        after.to_string(),
                        theme::regular(16.0),
                        palette.secondary,
                    );
                }
            });
        });
    if search {
        app.actions.push(Action::Search(suggestion.to_string()));
    }
}

/// The pills in TIDAL's order: Top results and Profiles, then Tracks,
/// Albums and Playlists as the ranked hits first show each (an upload
/// counts as a track, and Uploads follows Tracks), then Videos.
fn pill_order(results: &SearchResults) -> Vec<SearchFilter> {
    let mut order = vec![SearchFilter::All, SearchFilter::Artists];
    let mut middle = Vec::new();
    for hit in &results.top_hits {
        let filter = match hit {
            TopHit::Track(_) | TopHit::Upload(_) => SearchFilter::Songs,
            TopHit::Album(_) => SearchFilter::Albums,
            TopHit::Playlist(_) => SearchFilter::Playlists,
            TopHit::Artist(_) | TopHit::Video(_) => continue,
        };
        if !middle.contains(&filter) {
            middle.push(filter);
        }
    }
    for filter in [
        SearchFilter::Songs,
        SearchFilter::Albums,
        SearchFilter::Playlists,
    ] {
        if !middle.contains(&filter) {
            middle.push(filter);
        }
    }
    let has_uploads = results
        .uploads
        .as_ref()
        .is_some_and(|page| !page.items.is_empty());
    for filter in middle {
        order.push(filter);
        if filter == SearchFilter::Songs && has_uploads {
            order.push(SearchFilter::Uploads);
        }
    }
    if results
        .videos
        .as_ref()
        .is_some_and(|page| !page.items.is_empty())
    {
        order.push(SearchFilter::Videos);
    }
    order
}

/// TIDAL's "Go to genre": a small grey card with the genre's name above
/// the top results, opening its page.
fn genre_card(app: &mut App, ui: &mut egui::Ui, genre: &crate::api::models::SearchGenre) {
    let palette = app.palette;
    let go = gettext(app.locale, "Go to genre");
    let font = theme::semibold(14.0);
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_string(), font.clone(), palette.text)
            .size()
            .x
    };
    let width = measure(&genre.title).max(measure(&go)) + 28.0;
    ui.add_space(8.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 66.0), Sense::click());
    let fill = if palette.tidal_dark() {
        if response.hovered() {
            egui::Color32::from_white_alpha(36)
        } else {
            egui::Color32::from_white_alpha(22)
        }
    } else if response.hovered() {
        palette.surface_hover
    } else {
        palette.surface
    };
    let native = crate::native_theme::active();
    let radius = native.as_deref().map_or(CornerRadius::same(4), |nt| {
        CornerRadius::same(nt.corners.card.clamp(0.0, 255.0).round() as u8)
    });
    ui.painter().rect_filled(rect, radius, fill);
    if let Some(stroke) = native
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
    {
        ui.painter()
            .rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    }
    let left = rect.left() + 14.0;
    ui.painter().text(
        pos2(left, rect.top() + 24.0),
        egui::Align2::LEFT_CENTER,
        &genre.title,
        font.clone(),
        palette.text,
    );
    ui.painter().text(
        pos2(left, rect.top() + 44.0),
        egui::Align2::LEFT_CENTER,
        go.as_ref(),
        font,
        if palette.tidal_dark() {
            egui::Color32::from_rgb(0xaf, 0xaf, 0xb6)
        } else {
            palette.secondary
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("{} {}", genre.title, go),
        )
    });
    theme::focus_ring(ui, &response);
    if response.clicked() && !genre.api_path.is_empty() {
        let path = genre
            .api_path
            .trim_start_matches('/')
            .trim_start_matches("v1/")
            .to_string();
        app.actions.push(Action::Open(Page::Shelf(path)));
    }
    ui.add_space(24.0);
}

fn recent(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(6.0);
    let rows = recent_rows(app, "", RECENT_PAGE_ROWS);
    if !app.network_reachable && rows.is_empty() {
        let hint = if app.settings.offline_mode {
            gettext(
                app.locale,
                "Search needs a connection. Turn off offline mode to search TIDAL.",
            )
        } else {
            gettext(
                app.locale,
                "Connect to the internet to search tracks, artists, and playlists.",
            )
        };
        super::downloads::offline_blank_with(app, ui, &hint);
        return;
    }
    if rows.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Search,
            &gettext(app.locale, "Search TIDAL"),
            &gettext(app.locale, "Find tracks, artists, albums, and playlists."),
        );
        return;
    }
    // The same list as the field's dropdown: TIDAL's "Recent Searches".
    ui.add_space(super::collection::HERO_TOP);
    let width = ui.available_width().min(680.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.allocate_ui(vec2(width, 0.0), |ui| {
        recent_header(app, ui);
        let none = RowState {
            selected: false,
            activate: false,
            scroll_to: false,
        };
        for entry in &rows {
            recent_item_row(app, ui, entry, none);
        }
    });
}

/// What a TIDAL top-results row shows and does.
struct ResultRow<'a> {
    /// The item's id and TIDAL's word for its kind (`list-item-<kind>`).
    id: String,
    kind_id: &'static str,
    /// A song's quality, for the title's `audio-quality--<quality>`.
    quality: Option<String>,
    image: Option<String>,
    round: bool,
    title: &'a str,
    explicit: bool,
    /// TIDAL's AI label.
    ai: bool,
    /// The explicit or AI setting refuses the track: greyed out, not played.
    blocked: bool,
    /// An independent artist's upload: the up arrow after the title.
    upload: bool,
    /// "Album", "Track", "Playlist"; none for an artist.
    kind: Option<String>,
    /// The names after the kind, with the pages they open.
    names: Vec<(String, Option<Page>)>,
    /// A capitals line under them (an album's year).
    meta: Option<String>,
    /// The row opens this page, or plays these songs from this index.
    action: RowAction,
    /// The context menu's item.
    menu: RowMenu<'a>,
}

enum RowAction {
    Open(Page),
    Play(Vec<String>, u32),
    /// A music video played natively.
    PlayVideo(Box<crate::api::models::Video>),
}

enum RowMenu<'a> {
    Album(&'a crate::api::models::Album),
    Artist(&'a crate::api::models::Artist),
    Playlist(&'a crate::api::models::Playlist),
    Track(&'a crate::api::models::Track),
    Video(&'a crate::api::models::Video),
}

fn track_play_action(
    uri: &str,
    is_upload: bool,
    track_uris: &[String],
    upload_uris: &[String],
) -> RowAction {
    let pool = if is_upload { upload_uris } else { track_uris };
    if let Some(index) = pool
        .iter()
        .position(|candidate| candidate == uri)
        .and_then(|index| u32::try_from(index).ok())
    {
        RowAction::Play(pool.to_vec(), index)
    } else {
        RowAction::Play(vec![uri.to_string()], 0)
    }
}

/// TIDAL's "Top results": one list mixing the best match with tracks,
/// albums, profiles and playlists, ranked together.
fn all(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let locale = app.locale;
    let art = app.art_px(64.0);
    let track_uris: Vec<String> = results
        .tracks
        .as_ref()
        .map(|page| page.items.iter().map(|track| track.uri.clone()).collect())
        .unwrap_or_default();
    let upload_uris: Vec<String> = results
        .uploads
        .as_ref()
        .map(|page| page.items.iter().map(|track| track.uri.clone()).collect())
        .unwrap_or_default();
    let tracks: &[crate::api::models::Track] =
        results.tracks.as_ref().map_or(&[], |page| &page.items);
    let artists: &[Artist] = results.artists.as_ref().map_or(&[], |page| &page.items);
    let albums: &[crate::api::models::Album] =
        results.albums.as_ref().map_or(&[], |page| &page.items);
    let playlists: &[crate::api::models::Playlist] =
        results.playlists.as_ref().map_or(&[], |page| &page.items);
    let album_kind = gettext(locale, "Album").into_owned();
    let track_kind = gettext(locale, "Track").into_owned();
    let playlist_kind = gettext(locale, "Playlist").into_owned();
    let video_kind = gettext(locale, "Video").into_owned();
    let artist_row = |artist: &'_ Artist| -> (String, ResultRowOwned) {
        (
            artist.uri.clone(),
            ResultRowOwned::Artist(Box::new(artist.clone())),
        )
    };
    // TIDAL's ranked list when the answer has one; else the best match
    // first, then the lists in turn: two tracks for each album, profile
    // and playlist, as TIDAL's ranking tends to.
    let mut rows: Vec<(String, ResultRowOwned)> = Vec::new();
    for hit in &results.top_hits {
        rows.push(match hit {
            TopHit::Artist(artist) => artist_row(artist),
            TopHit::Album(album) => (
                album.uri.clone(),
                ResultRowOwned::Album(Box::new(album.clone())),
            ),
            TopHit::Track(track) => (
                track.uri.clone(),
                ResultRowOwned::Track(Box::new(app.retitled(track))),
            ),
            TopHit::Upload(track) => (
                track.uri.clone(),
                ResultRowOwned::Upload(Box::new(app.retitled(track))),
            ),
            TopHit::Playlist(playlist) => (
                playlist.uri.clone(),
                ResultRowOwned::Playlist(Box::new(playlist.clone())),
            ),
            TopHit::Video(video) => (
                format!("tidal:video:{}", video.id),
                ResultRowOwned::Video(Box::new(video.clone())),
            ),
        });
    }
    let ranked = !rows.is_empty();
    match &results.top_hit {
        _ if ranked => {}
        Some(TopHit::Artist(artist)) => rows.push(artist_row(artist)),
        Some(TopHit::Album(album)) => {
            rows.push((
                album.uri.clone(),
                ResultRowOwned::Album(Box::new(album.clone())),
            ));
        }
        Some(TopHit::Track(track)) => {
            rows.push((
                track.uri.clone(),
                ResultRowOwned::Track(Box::new(app.retitled(track))),
            ));
        }
        Some(TopHit::Upload(track)) => {
            rows.push((
                track.uri.clone(),
                ResultRowOwned::Upload(Box::new(app.retitled(track))),
            ));
        }
        Some(TopHit::Playlist(playlist)) => {
            rows.push((
                playlist.uri.clone(),
                ResultRowOwned::Playlist(Box::new(playlist.clone())),
            ));
        }
        Some(TopHit::Video(video)) => {
            rows.push((video.uri(), ResultRowOwned::Video(Box::new(video.clone()))));
        }
        _ => {
            if let Some(artist) = artists.first() {
                rows.push(artist_row(artist));
            }
        }
    }
    let longest = if ranked {
        0
    } else {
        tracks
            .len()
            .div_ceil(2)
            .max(albums.len())
            .max(artists.len())
            .max(playlists.len())
    };
    for rank in 0..longest {
        if let Some(album) = albums.get(rank) {
            rows.push((
                album.uri.clone(),
                ResultRowOwned::Album(Box::new(album.clone())),
            ));
        }
        for track in tracks.iter().skip(rank * 2).take(2) {
            rows.push((
                track.uri.clone(),
                ResultRowOwned::Track(Box::new(app.retitled(track))),
            ));
        }
        if let Some(artist) = artists.get(rank) {
            rows.push(artist_row(artist));
        }
        if let Some(playlist) = playlists.get(rank) {
            rows.push((
                playlist.uri.clone(),
                ResultRowOwned::Playlist(Box::new(playlist.clone())),
            ));
        }
    }
    let mut seen = std::collections::HashSet::new();
    rows.retain(|(uri, _)| seen.insert(uri.clone()));
    for (index, (_, row)) in rows.iter().enumerate() {
        let spec = match row {
            ResultRowOwned::Artist(artist) => ResultRow {
                id: artist.id.clone(),
                kind_id: "artist",
                quality: None,
                image: pick_image(&artist.images, art).map(str::to_string),
                round: true,
                title: &artist.name,
                explicit: false,
                ai: false,
                blocked: false,
                upload: false,
                kind: None,
                names: Vec::new(),
                meta: None,
                action: RowAction::Open(Page::Artist(artist.id.clone())),
                menu: RowMenu::Artist(artist),
            },
            ResultRowOwned::Album(album) => ResultRow {
                id: album.id.clone(),
                kind_id: "album",
                quality: None,
                image: pick_image(&album.images, art).map(str::to_string),
                round: false,
                title: &album.name,
                explicit: album.explicit,
                ai: false,
                blocked: false,
                upload: false,
                kind: Some(album_kind.clone()),
                names: album
                    .artists
                    .iter()
                    .map(|artist| (artist.name.clone(), artist.id.clone().map(Page::Artist)))
                    .collect(),
                meta: album.year().map(str::to_string),
                action: RowAction::Open(Page::Album(album.id.clone())),
                menu: RowMenu::Album(album),
            },
            ResultRowOwned::Track(track) | ResultRowOwned::Upload(track) => ResultRow {
                id: super::plugin_dom::uri_id(&track.uri),
                kind_id: "track",
                quality: track.audio_quality.clone(),
                image: track.image(art).map(str::to_string),
                round: false,
                title: &track.name,
                explicit: track.explicit,
                ai: track.ai,
                blocked: !app.content_filter().allows(track),
                upload: matches!(row, ResultRowOwned::Upload(_)),
                kind: Some(track_kind.clone()),
                // An artist without a TIDAL profile opens the album.
                names: track
                    .artists
                    .iter()
                    .map(|artist| {
                        let page = artist.id.clone().map(Page::Artist).or_else(|| {
                            track
                                .album
                                .as_ref()
                                .filter(|album| !album.id.is_empty())
                                .map(|album| Page::Album(album.id.clone()))
                        });
                        (artist.name.clone(), page)
                    })
                    .collect(),
                meta: None,
                action: track_play_action(
                    &track.uri,
                    matches!(row, ResultRowOwned::Upload(_)),
                    &track_uris,
                    &upload_uris,
                ),
                menu: RowMenu::Track(track),
            },
            ResultRowOwned::Playlist(playlist) => ResultRow {
                id: playlist.id.clone(),
                kind_id: "playlist",
                quality: None,
                image: pick_image(&playlist.images, art).map(str::to_string),
                round: false,
                title: &playlist.name,
                explicit: false,
                ai: false,
                blocked: false,
                upload: false,
                kind: Some(playlist_kind.clone()),
                names: vec![(app.creator_subtitle(playlist), None)],
                // Shown in capitals, "131 TRACKS".
                meta: Some(playlist.track_total())
                    .filter(|&count| count > 0)
                    .map(|count| {
                        ngettext(locale, "{count} track", "{count} tracks", count)
                            .replace("{count}", &count.to_string())
                    }),
                action: RowAction::Open(Page::Playlist(playlist.id.clone())),
                menu: RowMenu::Playlist(playlist),
            },
            ResultRowOwned::Video(video) => ResultRow {
                id: video.id.clone(),
                kind_id: "video",
                quality: None,
                image: pick_image(&video.images, art).map(str::to_string),
                round: false,
                title: &video.name,
                explicit: video.explicit,
                ai: false,
                blocked: false,
                upload: false,
                kind: Some(video_kind.clone()),
                names: if video.artists.is_empty() {
                    if !video.artist.is_empty() {
                        vec![(video.artist.clone(), None)]
                    } else {
                        Vec::new()
                    }
                } else {
                    video
                        .artists
                        .iter()
                        .map(|artist| (artist.name.clone(), artist.id.clone().map(Page::Artist)))
                        .collect()
                },
                meta: (video.duration > 0)
                    .then(|| crate::util::format_duration_ms(video.duration.saturating_mul(1000))),
                action: RowAction::PlayVideo(Box::new((**video).clone())),
                menu: RowMenu::Video(video),
            },
        };
        result_row(app, ui, index, spec);
    }
}

enum ResultRowOwned {
    Artist(Box<Artist>),
    Album(Box<crate::api::models::Album>),
    Track(Box<crate::api::models::Track>),
    Upload(Box<crate::api::models::Track>),
    Playlist(Box<crate::api::models::Playlist>),
    Video(Box<crate::api::models::Video>),
}

/// One TIDAL search row: 80 high (84 apart), radius 8 under the pointer,
/// the 64-point image 8 in (round for a profile), and 16 after it the
/// title in 14-point semibold white, the kind and names in #afafb6, and
/// an album's year in capitals. The text block starts at the image's top
/// for three lines, 8 down for two and 18 for the name alone.
fn result_row(app: &mut App, ui: &mut egui::Ui, index: usize, row: ResultRow<'_>) {
    use crate::luna::dom_anchors::keys;
    let luna = super::plugin_dom::on();
    let part = |name: &str| keys::search_hit_part(index, name);
    // TIDAL's row is elements: a plugin's words are drawn and a row it hides
    // goes, leaving no gap.
    if luna
        && (super::plugin_dom::hidden(&keys::search_hit(index))
            || super::plugin_dom::hidden(&part("article")))
    {
        super::plugin_dom::search_hit(hit_of(index, &row, None, None, None, None, None));
        return;
    }
    let palette = app.palette;
    let secondary = if palette.tidal_dark() {
        egui::Color32::from_rgb(0xaf, 0xaf, 0xb6)
    } else {
        palette.secondary
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, row.title));
    ui.add_space(4.0);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let active = match row.menu {
        RowMenu::Track(track) => app
            .now_playing_shared()
            .is_some_and(|now| now.uri == track.uri),
        RowMenu::Video(video) => {
            let uri = video.uri();
            app.now_playing_shared().is_some_and(|now| now.uri == uri)
        }
        RowMenu::Album(album) => app.playing_context_is(&album.uri),
        RowMenu::Artist(artist) => app.playing_context_is(&artist.uri),
        RowMenu::Playlist(playlist) => app.playing_context_is(&playlist.uri),
    };
    let playing = active && app.believed_playing();
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(8),
            if palette.tidal_dark() {
                egui::Color32::from_white_alpha(26)
            } else {
                palette.surface_hover
            },
        );
    }
    let image = Rect::from_min_size(rect.min + vec2(8.0, 8.0), Vec2::splat(64.0));
    let picture = super::plugin_dom::picture(|| part("img"));
    widgets::paint_cover(
        ui,
        &palette,
        picture.as_deref().or(row.image.as_deref()),
        image,
        if row.round { 32.0 } else { 3.0 },
        if row.round { Icon::User } else { Icon::Music },
        Some(app.backend.art()),
    );
    if hovered || playing {
        if row.round {
            ui.painter()
                .circle_filled(image.center(), 32.0, egui::Color32::from_black_alpha(100));
        } else {
            ui.painter().rect_filled(
                image,
                CornerRadius::same(3),
                egui::Color32::from_black_alpha(100),
            );
        }
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        theme::paint_icon(ui, icon, image, 16.0, egui::Color32::WHITE);
    }
    let lines = 1 + usize::from(row.kind.is_some()) + usize::from(row.meta.is_some());
    let mut y = image.top()
        + match lines {
            1 => 18.0,
            2 => 8.0,
            _ => 0.0,
        };
    let left = image.right() + 16.0;
    let width = (rect.right() - 60.0 - left).max(0.0);
    let line_rect = |y: f32| Rect::from_min_size(pos2(left, y), vec2(width, 20.0));
    let title_rect = line_rect(y);
    let mut detail_rect = None;
    // The detail line's words: all, the kind's, the dot's, the names' and
    // each name's.
    let mut detail_words = None;
    let mut kind_rect = None;
    let mut dot_rect = None;
    let mut name_rects = Vec::new();
    let mut meta_rect = None;
    let mut meta_words = None;
    // The title's words, and the words with their badges.
    let title_words: Rect;
    let title_box: Rect;
    let say = |name: &str, native: &str| -> String {
        if luna {
            super::plugin_dom::text(&part(name), native).into_owned()
        } else {
            native.to_string()
        }
    };
    {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(line_rect(y))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(line_rect(y).intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.x = 4.0;
        let ink = if row.blocked {
            palette.secondary
        } else {
            palette.text
        };
        title_words = theme::text(
            &mut child,
            say("title", row.title),
            theme::semibold(14.0),
            ink,
        )
        .rect;
        if row.explicit {
            widgets::explicit_badge(&mut child, &palette);
        }
        if row.ai {
            widgets::ai_badge(&mut child, &palette);
        }
        if row.upload {
            let (badge, _) = child.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            theme::paint_icon(&child, Icon::ArrowUp, badge, 12.0, secondary);
        }
        title_box = child.min_rect();
    }
    y += 20.0;
    if let Some(kind) = &row.kind {
        detail_rect = Some(line_rect(y));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(line_rect(y))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(line_rect(y).intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.x = 0.0;
        let font = theme::semibold(14.0);
        let kind_part = if row.kind_id == "playlist" {
            "kind"
        } else {
            "kind-words"
        };
        kind_rect =
            Some(theme::text(&mut child, say(kind_part, kind), font.clone(), secondary).rect);
        dot_rect = Some(theme::text(&mut child, "  ·  ", font.clone(), secondary).rect);
        for (position, (name, page)) in row.names.iter().enumerate() {
            if position > 0 {
                theme::text(&mut child, ", ", font.clone(), secondary);
            }
            let name = say(&format!("name:{position}"), name);
            let drawn = match page {
                Some(page) => {
                    let link = theme::link(&mut child, name, font.clone(), secondary);
                    if link.clicked() {
                        app.actions.push(Action::Open(page.clone()));
                    }
                    link.rect
                }
                None => theme::text(&mut child, &name, font.clone(), secondary).rect,
            };
            name_rects.push(drawn);
        }
        detail_words = Some(child.min_rect());
        y += 28.0;
    }
    if let Some(meta) = &row.meta {
        meta_rect = Some(Rect::from_min_size(pos2(left, y), vec2(width, 16.0)));
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &say("meta", &meta.to_uppercase()),
            0.0,
            egui::TextFormat {
                font_id: theme::semibold(10.0),
                color: secondary,
                extra_letter_spacing: 1.2,
                ..Default::default()
            },
        );
        let galley = ui.painter().layout_job(job);
        let top = y + (16.0 - galley.size().y) / 2.0;
        meta_words = Some(Rect::from_min_size(
            pos2(left, y),
            vec2(galley.size().x.min(width), 16.0),
        ));
        ui.painter().galley(pos2(left, top), galley, secondary);
    }
    if luna {
        let mut hit = hit_of(
            index,
            &row,
            Some(rect),
            Some(image),
            Some(title_rect),
            detail_rect,
            meta_rect,
        );
        // The meta words' box (TIDAL's `_metaContainer_` and span); the
        // line is the spacer's.
        hit.meta_words = meta_words.and_then(super::plugin_dom::anchor_rect);
        let words = |r: Rect| {
            r.is_positive()
                .then(|| super::plugin_dom::anchor_rect(r))
                .flatten()
        };
        hit.title_words = words(title_words);
        hit.title_box = words(title_box);
        hit.detail_words = detail_words.and_then(words);
        hit.kind_rect = kind_rect.and_then(words);
        hit.dot_rect = dot_rect.and_then(words);
        hit.names_rect = name_rects
            .iter()
            .copied()
            .reduce(Rect::union)
            .and_then(words);
        hit.name_rects = name_rects.into_iter().map(words).collect();
        super::plugin_dom::search_hit(hit);
    }
    match row.menu {
        RowMenu::Track(track) => {
            let item = PlayableItem::Track(track.clone().into());
            widgets::track_drag_source(ui, &response, &item, track.image(64));
        }
        RowMenu::Video(video) => {
            let item = PlayableItem::Track(video.as_track().into());
            widgets::track_drag_source(ui, &response, &item, pick_image(&video.images, 64));
        }
        RowMenu::Album(album) => {
            widgets::context_drag_source(
                ui,
                &response,
                &album.uri,
                &album.name,
                pick_image(&album.images, 64),
            );
        }
        RowMenu::Artist(artist) => {
            widgets::context_drag_source(
                ui,
                &response,
                &artist.uri,
                &artist.name,
                pick_image(&artist.images, 64),
            );
        }
        RowMenu::Playlist(playlist) => {
            widgets::context_drag_source(
                ui,
                &response,
                &playlist.uri,
                &playlist.name,
                pick_image(&playlist.images, 64),
            );
        }
    }
    if response.clicked() {
        let on_cover = ui
            .ctx()
            .pointer_interact_pos()
            .is_some_and(|pos| image.contains(pos));
        if on_cover {
            if active {
                app.actions.push(Action::TogglePlay);
            } else {
                match row.menu {
                    RowMenu::Album(album) => app.actions.push(Action::PlayContext {
                        uri: album.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    }),
                    RowMenu::Artist(artist) => app.actions.push(Action::PlayContext {
                        uri: artist.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    }),
                    RowMenu::Playlist(playlist) => app.actions.push(Action::PlayContext {
                        uri: playlist.uri.clone(),
                        offset_uri: None,
                        offset_index: None,
                    }),
                    RowMenu::Track(_) | RowMenu::Video(_) => match row.action {
                        RowAction::Play(..) if row.blocked => {}
                        RowAction::Play(uris, index) => {
                            app.actions.push(Action::PlayUris { uris, index });
                        }
                        RowAction::PlayVideo(video) => {
                            let uri = video.uri();
                            app.actions.push(Action::CacheVideos(vec![*video]));
                            app.actions.push(Action::PlayUris {
                                uris: vec![uri],
                                index: 0,
                            });
                        }
                        RowAction::Open(page) => app.actions.push(Action::Open(page)),
                    },
                }
            }
        } else {
            match row.action {
                RowAction::Open(page) => app.actions.push(Action::Open(page)),
                RowAction::Play(..) if row.blocked => {}
                RowAction::Play(uris, index) => app.actions.push(Action::PlayUris { uris, index }),
                RowAction::PlayVideo(video) => {
                    let uri = video.uri();
                    app.actions.push(Action::CacheVideos(vec![*video]));
                    app.actions.push(Action::PlayUris {
                        uris: vec![uri],
                        index: 0,
                    });
                }
            }
        }
    }
    egui::Popup::context_menu(&response)
        .id(ui.make_persistent_id(("search-result-menu", index)))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| match row.menu {
            RowMenu::Album(album) => widgets::album_menu(ui, app, album),
            RowMenu::Artist(artist) => widgets::artist_menu(ui, app, artist),
            RowMenu::Playlist(playlist) => {
                widgets::playlist_menu(ui, app, playlist);
            }
            RowMenu::Track(track) => {
                widgets::item_menu(
                    ui,
                    app,
                    &PlayableItem::Track(track.clone().into()),
                    None,
                    None,
                );
            }
            RowMenu::Video(video) => {
                super::videos::menu(ui, app, video, std::slice::from_ref(video));
            }
        });
    theme::focus_ring(ui, &response);
}

/// What a row's elements say. The boxes are `None` for a row a plugin hid.
fn hit_of(
    index: usize,
    row: &ResultRow<'_>,
    rect: Option<Rect>,
    image: Option<Rect>,
    title: Option<Rect>,
    detail: Option<Rect>,
    meta: Option<Rect>,
) -> crate::luna::dom_anchors::SearchHit {
    use super::plugin_dom::anchor_rect;
    let href = |page: &Page| match page {
        Page::Artist(id) => format!("/artist/{id}"),
        Page::Album(id) => format!("/album/{id}"),
        Page::Playlist(id) => format!("/playlist/{id}"),
        _ => String::new(),
    };
    crate::luna::dom_anchors::SearchHit {
        index,
        id: row.id.clone(),
        kind: row.kind_id,
        rect: rect.and_then(anchor_rect),
        image: image.and_then(anchor_rect),
        title: row.title.to_string(),
        title_rect: title.and_then(anchor_rect),
        href: format!("/{}/{}", row.kind_id, row.id),
        explicit: row.explicit,
        quality: row.quality.clone(),
        kind_words: row.kind.clone(),
        names: row
            .names
            .iter()
            .map(|(name, page)| (name.clone(), page.as_ref().map(href)))
            .collect(),
        detail_rect: detail.and_then(anchor_rect),
        meta: row.meta.as_ref().map(|meta| meta.to_uppercase()),
        meta_rect: meta.and_then(anchor_rect),
        meta_words: None,
        title_words: None,
        title_box: None,
        ..Default::default()
    }
}

fn songs(
    app: &mut App,
    ui: &mut egui::Ui,
    heading: &str,
    page: Option<&crate::api::models::Page<crate::api::models::Track>>,
    limit: usize,
) {
    let palette = app.palette;
    let Some(page) = page else {
        return;
    };
    if page.items.is_empty() {
        return;
    }
    theme::section_title(ui, &palette, heading);
    ui.add_space(4.0);
    let uris: Arc<[String]> = page
        .items
        .iter()
        .map(|track| track.uri.clone())
        .collect::<Vec<_>>()
        .into();
    let context = RowContext::Uris(Arc::clone(&uris));
    let items: Vec<PlayableItem> = page.items.iter().cloned().map(PlayableItem::from).collect();
    for (index, item) in items.iter().take(limit).enumerate() {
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
                show_album: limit == usize::MAX,
                added_at: None,
                show_added: false,
                added_by: None,
                show_added_by: false,
                compact: limit != usize::MAX,
                shift: 0.0,
                picked: false,
                picked_songs: &[],
            },
        );
    }
}

fn artist_card(app: &mut App, ui: &mut egui::Ui, artist: &Artist) {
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
        .id(widgets::menu_id(ui, "search-artist-menu", &artist.uri))
        .frame(widgets::menu_frame(&app.palette))
        .show(|ui| {
            widgets::artist_menu(ui, app, artist);
        });
}

fn artists_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.artists else { return };
    widgets::grid(ui, |ui| {
        for artist in &page.items {
            artist_card(app, ui, artist);
        }
    });
}

fn album_card(app: &mut App, ui: &mut egui::Ui, album: &crate::api::models::Album) {
    let palette = app.palette;
    let subtitle = format!(
        "{} • {}",
        album.year().unwrap_or(""),
        crate::api::models::join_names(album.artists.iter().map(|a| a.name.as_str()))
    );
    let context_here = app.playing_context_is(album.uri.as_str());
    let playing_here = context_here && app.believed_playing();
    let card_art = app.art_px(widgets::CARD_ART);
    let more_id = widgets::menu_id(ui, "search-album-more", &album.uri);
    let card = widgets::card(
        ui,
        app,
        pick_image(&album.images, card_art),
        &album.name,
        subtitle.trim_start_matches(" • "),
        widgets::CardCover {
            mark: crate::api::models::CardMark::of_album(album),
            heart: Some(app.is_saved(&album.uri)),
            more_menu: Some(more_id),
            ..widgets::CardCover::square(playing_here)
        },
    );
    if card.heart {
        app.actions.push(Action::ToggleSaved(album.uri.clone()));
    }
    if card.play {
        if context_here {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri: album.uri.clone(),
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    if card.clicked {
        app.actions
            .push(Action::Open(Page::Album(album.id.clone())));
    }
    widgets::context_drag_source(
        ui,
        &card.response,
        &album.uri,
        &album.name,
        pick_image(&album.images, 64),
    );
    if let Some(more) = &card.more {
        widgets::menu_popup(more)
            .id(more_id)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| widgets::album_menu(ui, app, album));
    }
    egui::Popup::context_menu(&card.response)
        .id(widgets::menu_id(ui, "search-album-menu", &album.uri))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| {
            widgets::album_menu(ui, app, album);
        });
}

fn albums_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.albums else { return };
    widgets::grid(ui, |ui| {
        for album in &page.items {
            album_card(app, ui, album);
        }
    });
}

fn playlist_card(app: &mut App, ui: &mut egui::Ui, playlist: &crate::api::models::Playlist) {
    let palette = app.palette;
    let context_here = app.playing_context_is(playlist.uri.as_str());
    let playing_here = context_here && app.believed_playing();
    let card_art = app.art_px(widgets::CARD_ART);
    let owned = app.user_id().is_some_and(|id| playlist.owned_by(id));
    let more_id = widgets::menu_id(ui, "search-playlist-more", &playlist.uri);
    let card = widgets::card(
        ui,
        app,
        pick_image(&playlist.images, card_art),
        &playlist.name,
        // Translators: {owner} is the name of the playlist's owner.
        &match app.creator_of(playlist) {
            // Translators: {owner} is the name of the playlist's owner.
            crate::user_names::Creator::Named(name) => {
                gettext(app.locale, "By {owner}").replace("{owner}", &name)
            }
            crate::user_names::Creator::Pending => String::new(),
            crate::user_names::Creator::Unavailable => gettext(app.locale, "Playlist").into_owned(),
        },
        widgets::CardCover {
            heart: (!owned).then(|| app.is_saved(&playlist.uri)),
            more_menu: Some(more_id),
            ..widgets::CardCover::square(playing_here)
        },
    );
    if card.heart {
        app.actions.push(Action::ToggleSaved(playlist.uri.clone()));
    }
    if card.play {
        if context_here {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri: playlist.uri.clone(),
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    if card.clicked {
        app.actions
            .push(Action::Open(Page::Playlist(playlist.id.clone())));
    }
    widgets::context_drag_source(
        ui,
        &card.response,
        &playlist.uri,
        &playlist.name,
        pick_image(&playlist.images, 64),
    );
    if let Some(more) = &card.more {
        widgets::menu_popup(more)
            .id(more_id)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| widgets::playlist_menu(ui, app, playlist));
    }
    egui::Popup::context_menu(&card.response)
        .id(widgets::menu_id(ui, "search-playlist-menu", &playlist.uri))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| {
            widgets::playlist_menu(ui, app, playlist);
        });
}

fn playlists_grid(app: &mut App, ui: &mut egui::Ui, results: &SearchResults) {
    let Some(page) = &results.playlists else {
        return;
    };
    widgets::grid(ui, |ui| {
        for playlist in &page.items {
            playlist_card(app, ui, playlist);
        }
    });
}

#[allow(dead_code)]
fn align_right(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}

/// What the dropdown under the search field lists, in TIDAL's order:
/// recent searches (all of them while the field is empty, else those the
/// text begins), TIDAL's suggested queries, then direct hits.
struct DropdownRows {
    recent: Vec<crate::recent_searches::RecentSearch>,
    /// The "Recent Searches" title with its cross: only while the field is
    /// empty.
    header: bool,
    suggestions: Vec<crate::api::models::SearchSuggestion>,
    hits: Vec<TopHit>,
    /// "View all results" footer row when a non-empty query is typed.
    footer: bool,
}

/// Direct hits the dropdown lists (TIDAL's shows a dozen or more).
const HIT_ROWS: usize = 16;
const TEXT_ROW: f32 = 56.0;
const HIT_ROW: f32 = 72.0;
const FOOTER_ROW: f32 = 48.0;
/// An opened item: the 48-point thumbnail with 12 around it (TIDAL
/// desktop's rows are 72 apart).
const RECENT_ROW: f32 = 72.0;
/// The "Recent Searches" title with its cross.
const RECENT_HEADER: f32 = 48.0;
/// Recent Searches listed while the field is empty (the Search page) and,
/// in the dropdown, while something is typed.
const RECENT_PAGE_ROWS: usize = 10;
const RECENT_TYPED_ROWS: usize = 3;
/// Space kept under the dropdown, over the player bar.
const BOTTOM_MARGIN: f32 = 12.0;

/// What Recent Searches lists for `typed`: the items opened from a search
/// (those whose title the text begins, when there is text), newest first.
/// The typed queries of older versions (`search_history`) are not listed:
/// TIDAL's list holds opened items only.
fn recent_rows(app: &App, typed: &str, limit: usize) -> Vec<crate::recent_searches::RecentSearch> {
    let lower = typed.to_lowercase();
    app.settings
        .recent_items
        .iter()
        .filter(|entry| typed.is_empty() || entry.matches(&lower))
        .take(limit)
        .cloned()
        .collect()
}

/// What all the rows come to, with the frame's margins and stroke.
fn rows_height(rows: &DropdownRows) -> f32 {
    rows.recent.len() as f32 * RECENT_ROW
        + if rows.header { RECENT_HEADER } else { 0.0 }
        + rows.suggestions.len() as f32 * TEXT_ROW
        + rows.hits.len() as f32 * HIT_ROW
        + if rows.footer { FOOTER_ROW } else { 0.0 }
        + 18.0
}

/// The dropdown's height: all its rows, down to just above the window bottom
/// at most (a scrollbar takes over from there).
pub fn dropdown_height(content: f32, top: f32, screen_bottom: f32) -> f32 {
    let room = screen_bottom - BOTTOM_MARGIN - top;
    content.min(room.max(TEXT_ROW + 18.0))
}
/// The gap between the field and the dropdown under it (TIDAL desktop's).
const DROPDOWN_GAP: f32 = 17.0;

impl DropdownRows {
    fn len(&self) -> usize {
        self.recent.len() + self.suggestions.len() + self.hits.len() + usize::from(self.footer)
    }
}

/// How many rows the dropdown has, for the arrow keys.
pub fn dropdown_len(app: &App) -> usize {
    dropdown_rows(app).len()
}

/// The row an arrow key moves to: Down from the last row or Up from the
/// first goes back to the text being typed (no row).
pub fn step_highlight(current: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match (current, down) {
        (None, true) => Some(0),
        (None, false) => Some(len - 1),
        (Some(i), true) => (i + 1 < len).then_some(i + 1),
        (Some(i), false) => i.checked_sub(1),
    }
}

/// Up and Down move through the rows while the field has focus. Called
/// before the field is drawn, so the text box never sees the keys.
pub fn navigate(app: &mut App, ctx: &egui::Context, field_focused: bool) {
    if !app.search.dropdown || !field_focused {
        return;
    }
    let len = dropdown_len(app);
    if len == 0 {
        app.search.highlight = None;
        return;
    }
    let down =
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
    let up = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
    if down {
        app.search.highlight = step_highlight(app.search.highlight, len, true);
    } else if up {
        app.search.highlight = step_highlight(app.search.highlight, len, false);
    }
}

/// Where the dropdown goes: the field's own width and left edge, a few
/// points under it.
pub fn dropdown_rect(field: Rect, height: f32) -> Rect {
    Rect::from_min_size(
        pos2(field.left(), field.bottom() + DROPDOWN_GAP),
        vec2(field.width(), height),
    )
}

/// How a row stands: lit by the arrow keys, whether Enter just took it,
/// and whether keyboard navigation just moved here so it should scroll in.
#[derive(Clone, Copy)]
struct RowState {
    selected: bool,
    activate: bool,
    scroll_to: bool,
}

fn dropdown_rows(app: &App) -> DropdownRows {
    let typed = app.search.query.trim();
    let lower = typed.to_lowercase();
    let recent = recent_rows(
        app,
        typed,
        if typed.is_empty() {
            RECENT_PAGE_ROWS
        } else {
            RECENT_TYPED_ROWS
        },
    );
    let header = typed.is_empty() && !recent.is_empty();
    // Suggestions for an older text stay until the new ones come, as long
    // as one text still begins the other (typing on, or backspacing), so
    // nothing flickers away between keystrokes.
    let fresh = app.search.suggestions.as_ref().filter(|found| {
        let old = found.query.trim().to_lowercase();
        !typed.is_empty() && (lower.starts_with(&old) || old.starts_with(&lower))
    });
    let suggestions = fresh
        .map(|found| found.suggestions.iter().take(3).cloned().collect())
        .unwrap_or_default();
    let hits = fresh
        .map(|found| found.direct_hits.iter().take(HIT_ROWS).cloned().collect())
        .unwrap_or_default();
    DropdownRows {
        recent,
        header,
        suggestions,
        hits,
        footer: !typed.is_empty(),
    }
}

/// TIDAL's dropdown under the search field: shown while the field is in
/// use, over the page. Enter, a suggestion or a recent search opens the
/// results; a direct hit opens (or plays) itself. A click elsewhere,
/// Escape, or any of those closes it.
pub fn dropdown(app: &mut App, ui: &egui::Ui, field: &egui::Response) {
    let ctx = ui.ctx().clone();
    if field.gained_focus() || field.changed() {
        app.search.dropdown = true;
    }
    let last_highlight_id = egui::Id::new("search-dropdown-last-highlight");
    if !app.search.dropdown {
        app.search.highlight = None;
        ctx.data_mut(|data| data.insert_temp::<Option<usize>>(last_highlight_id, None));
        return;
    }
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        app.search.dropdown = false;
        app.search.highlight = None;
        ctx.data_mut(|data| data.insert_temp::<Option<usize>>(last_highlight_id, None));
        return;
    }
    let rows = dropdown_rows(app);
    let len = rows.len();
    if len == 0 {
        app.search.highlight = None;
        return;
    }
    if app.search.highlight.is_some_and(|i| i >= len) {
        app.search.highlight = None;
    }
    let saved_palette = app.palette;
    let native = crate::native_theme::active();
    let popover_key = crate::luna::dom_anchors::keys::SEARCH_POPOVER;
    let native_fill = native.as_deref().map_or_else(
        || saved_palette.search_popup_bg(),
        |nt| {
            let reg = nt.region(crate::native_theme::RegionKind::Menu);
            if reg.has_fill {
                crate::native_theme::resolve::composite_over(reg.fill, nt.palette.window)
            } else {
                nt.palette.overlay
            }
        },
    );
    let effective_fill = if native.is_some() {
        native_fill
    } else {
        super::plugin_dom::card_surface_fill(popover_key, native_fill, saved_palette.window)
    };
    let palette = super::dialogs::overlay_palette(&saved_palette, effective_fill);
    app.palette = palette;
    let native_stroke = egui::Stroke::new(
        1.0,
        palette
            .text
            // TIDAL desktop's #2f2f2f edge on its #171717.
            .gamma_multiply(0.1),
    );
    let native_corners = native.as_deref().map_or(CornerRadius::same(12), |nt| {
        CornerRadius::same(nt.corners.popup.clamp(0.0, 255.0).round() as u8)
    });
    let native_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: egui::Color32::from_black_alpha(if palette.dark { 120 } else { 48 }),
    };
    // The pill the text box sits in, not the text box.
    let pill = super::widgets::search_pill(&ctx, field.id).unwrap_or(field.rect);
    let width = pill.width();
    let top = pill.bottom() + DROPDOWN_GAP;
    let content = rows_height(&rows);
    let height = dropdown_height(content, top, ctx.content_rect().bottom());
    let enter = field.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter));
    let highlight = app.search.highlight;
    let prev_highlight = ctx
        .data(|data| data.get_temp::<Option<usize>>(last_highlight_id))
        .flatten();
    let highlight_changed = highlight != prev_highlight;
    ctx.data_mut(|data| data.insert_temp(last_highlight_id, highlight));
    let state = |index: usize| RowState {
        selected: highlight == Some(index),
        activate: enter && highlight == Some(index),
        scroll_to: highlight_changed && highlight == Some(index),
    };
    let id = egui::Id::new("search-dropdown");
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(dropdown_rect(pill, 0.0).min)
        .show(&ctx, |ui| {
            let bg_slot = ui.painter().add(egui::Shape::Noop);
            let card = egui::Frame::new()
                .stroke(egui::Stroke::new(1.0, egui::Color32::TRANSPARENT))
                .inner_margin(egui::Margin::symmetric(8, 8))
                .show(ui, |ui| {
                    // The frame's margins and stroke come out of the width.
                    ui.set_width(width - 18.0);
                    // The height is worked out from the rows every frame, not
                    // left to the area's size from an earlier frame (which
                    // had fewer rows): it would clip the list to that.
                    ui.set_height(height - 18.0);
                    egui::ScrollArea::vertical()
                        .max_height(height - 18.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let mut index = 0;
                            if rows.header {
                                recent_header(app, ui);
                            }
                            for entry in &rows.recent {
                                recent_item_row(app, ui, entry, state(index));
                                index += 1;
                            }
                            for suggestion in &rows.suggestions {
                                suggestion_row(app, ui, suggestion, state(index));
                                index += 1;
                            }
                            for (n, hit) in rows.hits.iter().enumerate() {
                                hit_row(app, ui, n, hit, state(index));
                                index += 1;
                            }
                            if rows.footer {
                                view_all_row(app, ui, state(index));
                            }
                        });
                });
            if let Some(nt) = native.as_deref() {
                super::widgets::paint_native_region_into(
                    ui,
                    bg_slot,
                    card.response.rect,
                    native_corners,
                    crate::native_theme::RegionKind::Menu,
                    nt,
                    native_fill,
                    native_stroke,
                    native_shadow,
                );
            } else {
                super::plugin_dom::paint_card_into(
                    ui,
                    bg_slot,
                    popover_key,
                    card.response.rect,
                    native_corners,
                    native_fill,
                    native_stroke,
                    native_shadow,
                );
            }
        });
    app.palette = saved_palette;
    super::plugin_dom::search_popover(area.response.rect);
    // A press on the dropdown raises it above everything else drawn at its
    // order, a menu opened from one of its rows included: put the other
    // layers back above it, in their order, while a menu is open.
    if egui::Popup::is_any_open(&ctx) {
        ctx.memory_mut(|memory| {
            let others: Vec<_> = memory
                .layer_ids()
                .filter(|layer| layer.order == egui::Order::Foreground)
                .filter(|layer| *layer != area.response.layer_id)
                .collect();
            for layer in others {
                memory.areas_mut().move_to_top(layer);
            }
        });
    }
    // A click outside the field and the dropdown closes it; not while one
    // of its menus is open, whose items lie outside it.
    let clicked_outside = ctx.input(|input| {
        input.pointer.any_pressed()
            && input
                .pointer
                .interact_pos()
                .is_some_and(|pos| !area.response.rect.contains(pos) && !pill.contains(pos))
    });
    if clicked_outside && !egui::Popup::is_any_open(&ctx) {
        app.search.dropdown = false;
        app.search.highlight = None;
    }
    // A row Enter took stands for the Enter: the field must not search too.
    if enter && highlight.is_some() {
        app.search.enter_taken = true;
    }
}

/// What a direct hit adds to Recent Searches once it is opened.
fn recent_of_hit(app: &App, hit: &TopHit) -> crate::recent_searches::RecentSearch {
    use crate::recent_searches::RecentSearch;
    match hit {
        TopHit::Artist(artist) => RecentSearch::from_artist(artist),
        TopHit::Album(album) => RecentSearch::from_album(album),
        TopHit::Track(track) | TopHit::Upload(track) => RecentSearch::from_track(track),
        TopHit::Playlist(playlist) => {
            RecentSearch::from_playlist(playlist, app.creator_subtitle(playlist))
        }
        TopHit::Video(video) => RecentSearch::from_video(video),
    }
}

/// The hover fill shared by the dropdown's rows.
fn dropdown_hover(
    ui: &egui::Ui,
    palette: &theme::Palette,
    rect: Rect,
    response: &egui::Response,
    state: RowState,
    over_link: bool,
) {
    if response.hovered() || over_link || response.has_focus() || state.selected {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(8),
            if palette.dark {
                egui::Color32::from_white_alpha(20)
            } else {
                egui::Color32::from_black_alpha(14)
            },
        );
    }
}

/// TIDAL's "Recent Searches" title with the round cross that clears the
/// list.
fn recent_header(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), RECENT_HEADER), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        gettext(app.locale, "Recent Searches"),
        theme::bold(15.0),
        palette.text,
    );
    let cross = Rect::from_center_size(
        pos2(rect.right() - 8.0 - 12.0, rect.center().y),
        Vec2::splat(24.0),
    );
    let clear = ui.interact(cross, ui.id().with("clear-recent-searches"), Sense::click());
    let clear_label = gettext(app.locale, "Clear recent searches");
    clear.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, clear_label.as_ref())
    });
    let lit = clear.hovered() || clear.has_focus();
    ui.painter().circle_filled(
        cross.center(),
        12.0,
        if palette.dark {
            egui::Color32::from_white_alpha(if lit { 36 } else { 20 })
        } else {
            egui::Color32::from_black_alpha(if lit { 28 } else { 14 })
        },
    );
    theme::paint_icon(
        ui,
        Icon::X,
        Rect::from_center_size(cross.center(), Vec2::splat(14.0)),
        12.0,
        if lit { palette.text } else { palette.secondary },
    );
    theme::focus_ring(ui, &clear);
    if clear.clicked() {
        app.actions.push(Action::ClearRecentSearches);
    }
}

/// The kind and names under an opened item's title: "Album · Bear
/// McCreary". None for an artist, whose name stands alone.
fn recent_subtitle(
    locale: crate::i18n::Locale,
    entry: &crate::recent_searches::RecentSearch,
) -> Option<String> {
    use crate::recent_searches::RecentKind;
    let kind = match entry.kind {
        RecentKind::Artist => return None,
        RecentKind::Album => gettext(locale, "Album"),
        RecentKind::Playlist => gettext(locale, "Playlist"),
        RecentKind::Track => gettext(locale, "Track"),
        RecentKind::Video => gettext(locale, "Video"),
    };
    Some(if entry.names.is_empty() {
        kind.into_owned()
    } else {
        format!("{kind} · {}", entry.names)
    })
}

/// What taking an opened item does: it goes to the top of the list, and
/// opens (or plays).
fn take_recent(app: &mut App, entry: &crate::recent_searches::RecentSearch) {
    use crate::recent_searches::RecentKind;
    app.actions.push(Action::RememberOpened(entry.clone()));
    app.search.dropdown = false;
    let action = match entry.kind {
        RecentKind::Artist => Action::Open(Page::Artist(entry.id.clone())),
        RecentKind::Album => Action::Open(Page::Album(entry.id.clone())),
        RecentKind::Playlist => Action::Open(Page::Playlist(entry.id.clone())),
        RecentKind::Track => Action::PlayUris {
            uris: vec![entry.id.clone()],
            index: 0,
        },
        RecentKind::Video => {
            let id = entry
                .id
                .strip_prefix("tidal:video:")
                .unwrap_or(&entry.id)
                .to_string();
            let video = crate::api::models::Video {
                id,
                name: entry.title.clone(),
                artist: entry.names.clone(),
                images: entry.images.clone(),
                ..Default::default()
            };
            let uri = video.uri();
            app.actions.push(Action::CacheVideos(vec![video]));
            Action::PlayUris {
                uris: vec![uri],
                index: 0,
            }
        }
    };
    app.actions.push(action);
}

/// An opened item: the 48-point thumbnail (round for an artist), the title
/// and, but for an artist, "Album · Bear McCreary" in grey.
fn recent_item_row(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &crate::recent_searches::RecentSearch,
    state: RowState,
) {
    let palette = app.palette;
    let round = entry.kind == crate::recent_searches::RecentKind::Artist;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), RECENT_ROW), Sense::click());
    if state.scroll_to {
        response.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) {
        if state.activate {
            take_recent(app, entry);
        }
        return;
    }
    let remove_rect = Rect::from_center_size(
        pos2(rect.right() - 22.0, rect.center().y),
        Vec2::splat(24.0),
    );
    let remove = ui.interact(
        remove_rect,
        ui.id()
            .with(("remove-recent-search", entry.kind as u8, &entry.id)),
        Sense::click(),
    );
    let remove_label = gettext(app.locale, "Remove from recent searches");
    remove.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, remove_label.as_ref())
    });
    dropdown_hover(ui, &palette, rect, &response, state, remove.hovered());
    let cover = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.top() + 12.0),
        Vec2::splat(48.0),
    );
    // The thumbnail at the size drawn: the cache never fetches a larger one.
    let image = entry.image(app.art_px(48.0));
    widgets::paint_cover(
        ui,
        &palette,
        image,
        cover,
        if round { 24.0 } else { 4.0 },
        if round { Icon::User } else { Icon::Music },
        Some(app.backend.art()),
    );
    let left = cover.right() + 16.0;
    let width = (remove_rect.left() - 8.0 - left).max(0.0);
    let secondary = if palette.dark {
        egui::Color32::from_rgb(0xaf, 0xaf, 0xb6)
    } else {
        palette.secondary
    };
    let subtitle = recent_subtitle(app.locale, entry);
    let title_top = if subtitle.is_some() {
        rect.top() + 17.0
    } else {
        rect.center().y - 10.0
    };
    let text_rect = Rect::from_min_size(pos2(left, rect.top()), vec2(width, RECENT_ROW));
    let clip = ui.painter().with_clip_rect(text_rect);
    let title = crate::bidi::layout(
        ui.painter(),
        &entry.title,
        theme::bold(14.0),
        palette.text,
        width,
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let title_box = Rect::from_min_size(pos2(left, title_top), vec2(width, title.size().y));
    clip.galley(
        crate::bidi::galley_pos(title_box, &title),
        title,
        palette.text,
    );
    if let Some(subtitle) = subtitle {
        let galley = crate::bidi::layout(
            ui.painter(),
            &subtitle,
            theme::semibold(14.0),
            secondary,
            width,
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let sub_box =
            Rect::from_min_size(pos2(left, rect.top() + 37.0), vec2(width, galley.size().y));
        clip.galley(crate::bidi::galley_pos(sub_box, &galley), galley, secondary);
    }
    let show_remove =
        response.hovered() || remove.hovered() || remove.has_focus() || state.selected;
    if show_remove {
        let lit = remove.hovered() || remove.has_focus();
        ui.painter().circle_filled(
            remove_rect.center(),
            12.0,
            if palette.dark {
                egui::Color32::from_white_alpha(if lit { 36 } else { 18 })
            } else {
                egui::Color32::from_black_alpha(if lit { 28 } else { 12 })
            },
        );
        theme::paint_icon(
            ui,
            Icon::X,
            Rect::from_center_size(remove_rect.center(), Vec2::splat(14.0)),
            12.0,
            if lit { palette.text } else { palette.secondary },
        );
    }
    theme::focus_ring(ui, &remove);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, entry.title.as_str())
    });
    theme::focus_ring(ui, &response);
    if remove.clicked() {
        app.actions.push(Action::RemoveRecentSearch {
            kind: entry.kind,
            id: entry.id.clone(),
        });
    } else if response.clicked() || state.activate {
        take_recent(app, entry);
    }
}

/// Footer row at the bottom of the search dropdown to view all results for the typed query.
fn view_all_row(app: &mut App, ui: &mut egui::Ui, state: RowState) {
    let palette = app.palette;
    let query = app.search.query.trim().to_string();
    let label = gettext(app.locale, "View all results");
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), FOOTER_ROW), Sense::click());
    if state.scroll_to {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        ui.painter().hline(
            rect.x_range(),
            rect.top(),
            egui::Stroke::new(
                1.0,
                if palette.dark {
                    egui::Color32::from_white_alpha(20)
                } else {
                    palette.outline
                },
            ),
        );
        dropdown_hover(ui, &palette, rect, &response, state, false);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label.as_ref(),
            theme::semibold(14.0),
            palette.text,
        );
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_ref()));
    theme::focus_ring(ui, &response);
    if (response.clicked() || state.activate) && !query.is_empty() {
        app.search.dropdown = false;
        app.actions.push(Action::Search(query));
    }
}

/// A suggested query: a grey circle with the glyph, the part that matches
/// what was typed in grey, the rest in white.
fn suggestion_row(
    app: &mut App,
    ui: &mut egui::Ui,
    suggestion: &crate::api::models::SearchSuggestion,
    state: RowState,
) {
    let palette = app.palette;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), TEXT_ROW), Sense::click());
    if state.scroll_to {
        response.scroll_to_me(None);
    }
    dropdown_hover(ui, &palette, rect, &response, state, false);
    let circle = pos2(rect.left() + 28.0, rect.center().y);
    ui.painter().circle_filled(
        circle,
        14.0,
        if palette.dark {
            egui::Color32::from_white_alpha(24)
        } else {
            egui::Color32::from_black_alpha(16)
        },
    );
    theme::paint_icon(
        ui,
        Icon::Search,
        Rect::from_center_size(circle, Vec2::splat(16.0)),
        14.0,
        palette.secondary,
    );
    // One line inside the row: a long suggestion ends in "…" at the
    // dropdown's right edge instead of running past it.
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: (rect.width() - 60.0 - 16.0).max(0.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('\u{2026}'),
        },
        ..Default::default()
    };
    let chars: Vec<char> = suggestion.query.chars().collect();
    let matched = |index: usize| {
        suggestion
            .highlights
            .iter()
            .any(|&(start, length)| index >= start && index < start + length)
    };
    let mut start = 0;
    while start < chars.len() {
        let dim = matched(start);
        let end = (start..chars.len())
            .find(|&i| matched(i) != dim)
            .unwrap_or(chars.len());
        let text: String = chars[start..end].iter().collect();
        job.append(
            &text,
            0.0,
            egui::TextFormat {
                font_id: theme::semibold(14.0),
                color: if dim { palette.secondary } else { palette.text },
                ..Default::default()
            },
        );
        start = end;
    }
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(rect.left() + 60.0, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.text,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &suggestion.query)
    });
    if response.clicked() || state.activate {
        app.actions.push(Action::Search(suggestion.query.clone()));
    }
}

/// A direct hit: the 48-point image (round for a profile), the title with
/// its badges, "Track · Artist" under it, and a "…" menu at the right.
fn hit_row(app: &mut App, ui: &mut egui::Ui, index: usize, hit: &TopHit, state: RowState) {
    let palette = app.palette;
    let locale = app.locale;
    let art = app.art_px(48.0);
    let secondary = if palette.dark {
        egui::Color32::from_rgb(0xaf, 0xaf, 0xb6)
    } else {
        palette.secondary
    };
    let (image, round, title, explicit, upload, kind, names, open) = match hit {
        TopHit::Artist(artist) => (
            pick_image(&artist.images, art).map(str::to_string),
            true,
            artist.name.clone(),
            false,
            false,
            None,
            String::new(),
            RowAction::Open(Page::Artist(artist.id.clone())),
        ),
        TopHit::Album(album) => (
            pick_image(&album.images, art).map(str::to_string),
            false,
            album.name.clone(),
            album.explicit,
            false,
            Some(gettext(locale, "Album")),
            crate::api::models::join_names(album.artists.iter().map(|a| a.name.as_str())),
            RowAction::Open(Page::Album(album.id.clone())),
        ),
        TopHit::Track(track) | TopHit::Upload(track) => (
            track.image(art).map(str::to_string),
            false,
            track.name.clone(),
            track.explicit,
            matches!(hit, TopHit::Upload(_)),
            Some(gettext(locale, "Track")),
            crate::api::models::join_names(track.artists.iter().map(|a| a.name.as_str())),
            RowAction::Play(vec![track.uri.clone()], 0),
        ),
        TopHit::Playlist(playlist) => (
            pick_image(&playlist.images, art).map(str::to_string),
            false,
            playlist.name.clone(),
            false,
            false,
            Some(gettext(locale, "Playlist")),
            app.creator_subtitle(playlist),
            RowAction::Open(Page::Playlist(playlist.id.clone())),
        ),
        TopHit::Video(video) => (
            pick_image(&video.images, art).map(str::to_string),
            false,
            video.name.clone(),
            video.explicit,
            false,
            Some(gettext(locale, "Video")),
            video.artist.clone(),
            RowAction::PlayVideo(Box::new(video.clone())),
        ),
    };
    let artists: &[crate::api::models::ArtistRef] = match hit {
        TopHit::Album(album) => &album.artists,
        TopHit::Track(track) | TopHit::Upload(track) => &track.artists,
        TopHit::Video(video) => &video.artists,
        _ => &[],
    };
    let (ai, blocked) = match hit {
        TopHit::Track(track) | TopHit::Upload(track) => {
            (track.ai, !app.content_filter().allows(track))
        }
        _ => (false, false),
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HIT_ROW), Sense::click());
    if state.scroll_to {
        response.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) {
        if state.activate {
            activate_hit(app, hit, open, blocked);
        }
        return;
    }
    // A link of the row lies over it: the row stays lit under the pointer.
    let over_link = !artists.is_empty()
        && ui.rect_contains_pointer(Rect::from_min_size(
            pos2(rect.left() + 76.0, rect.top() + 38.0),
            vec2((rect.right() - 52.0 - rect.left() - 76.0).max(0.0), 20.0),
        ));
    dropdown_hover(ui, &palette, rect, &response, state, over_link);
    let cover = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.top() + 12.0),
        Vec2::splat(48.0),
    );
    widgets::paint_cover(
        ui,
        &palette,
        image.as_deref(),
        cover,
        if round { 24.0 } else { 3.0 },
        if round { Icon::User } else { Icon::Music },
        Some(app.backend.art()),
    );
    let left = cover.right() + 16.0;
    let width = (rect.right() - 52.0 - left).max(0.0);
    let two_lines = kind.is_some();
    let title_rect = Rect::from_min_size(
        pos2(
            left,
            if two_lines {
                rect.top() + 16.0
            } else {
                rect.center().y - 10.0
            },
        ),
        vec2(width, 20.0),
    );
    {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(title_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.x = 6.0;
        let ink = if blocked {
            palette.secondary
        } else {
            palette.text
        };
        theme::text(&mut child, &title, theme::semibold(14.0), ink);
        if explicit {
            widgets::explicit_badge(&mut child, &palette);
        }
        if ai {
            widgets::ai_badge(&mut child, &palette);
        }
        if upload {
            let (badge, _) = child.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            theme::paint_icon(&child, Icon::ArrowUp, badge, 12.0, secondary);
        }
    }
    let mut artist_clicked = false;
    if let Some(kind) = &kind {
        // "Track · Artist, Artist": each credited artist with a TIDAL page
        // is a link of its own, drawn over the row so a click on a name
        // opens that artist and a click anywhere else takes the hit.
        let line_rect = Rect::from_min_size(pos2(left, rect.top() + 38.0), vec2(width, 20.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(line_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(line_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.x = 0.0;
        let font = theme::semibold(14.0);
        if artists.is_empty() && names.is_empty() {
            theme::text(&mut child, kind.as_ref(), font, secondary);
        } else {
            theme::text(
                &mut child,
                format!("{kind} \u{b7} "),
                font.clone(),
                secondary,
            );
            if artists.is_empty() {
                theme::text(&mut child, &names, font, secondary);
            } else {
                artist_clicked =
                    widgets::artist_links_clipped(&mut child, app, artists, font, secondary);
            }
        }
    }
    // The "…" button and its menu.
    let dots = Rect::from_center_size(
        pos2(rect.right() - 24.0, rect.center().y),
        Vec2::splat(32.0),
    );
    let more = ui.interact(
        dots,
        ui.id().with(("search-hit-more", index)),
        Sense::click(),
    );
    theme::paint_icon(
        ui,
        Icon::Ellipsis,
        dots,
        18.0,
        if more.hovered() {
            palette.text
        } else {
            palette.secondary
        },
    );
    let more_label = gettext(locale, "More");
    more.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, more_label.as_ref())
    });
    let hit_menu = |ui: &mut egui::Ui, app: &mut App| match hit {
        TopHit::Track(track) | TopHit::Upload(track) => {
            widgets::item_menu(
                ui,
                app,
                &PlayableItem::Track(track.clone().into()),
                None,
                None,
            );
        }
        TopHit::Album(album) => widgets::album_menu(ui, app, album),
        TopHit::Artist(artist) => {
            widgets::artist_menu(ui, app, artist);
        }
        TopHit::Playlist(playlist) => {
            widgets::playlist_menu(ui, app, playlist);
        }
        TopHit::Video(video) => {
            super::videos::menu(ui, app, video, std::slice::from_ref(video));
        }
    };
    // Queueing a hit from its menu records it, as playing it does (the
    // dropdown also shows on pages that hold no results to look it up in).
    let menu = |ui: &mut egui::Ui, app: &mut App| {
        let before = app.actions.len();
        hit_menu(ui, app);
        if app.actions[before..].iter().any(|action| {
            matches!(
                action,
                Action::InsertInQueue { .. }
                    | Action::AddToQueue { .. }
                    | Action::PlayNextContext { .. }
            )
        }) {
            let entry = recent_of_hit(app, hit);
            app.actions.push(Action::RememberOpened(entry));
        }
    };
    crate::ui::widgets::menu_popup(&more)
        .id(ui.make_persistent_id(("search-hit-menu", index)))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| menu(ui, app));
    egui::Popup::context_menu(&response)
        .id(ui.make_persistent_id(("search-hit-context", index)))
        .frame(widgets::menu_frame(&palette))
        .show(|ui| menu(ui, app));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title));
    if artist_clicked {
        app.search.dropdown = false;
    } else if (response.clicked() && !more.clicked()) || state.activate {
        activate_hit(app, hit, open, blocked);
    }
}

fn activate_hit(app: &mut App, hit: &TopHit, open: RowAction, blocked: bool) {
    // A hit taken from the dropdown is an opened item for Recent Searches.
    let entry = recent_of_hit(app, hit);
    app.actions.push(Action::RememberOpened(entry));
    app.search.dropdown = false;
    match open {
        RowAction::Open(page) => app.actions.push(Action::Open(page)),
        RowAction::Play(..) if blocked => {}
        RowAction::Play(uris, index) => app.actions.push(Action::PlayUris { uris, index }),
        RowAction::PlayVideo(video) => {
            let uri = video.uri();
            app.actions.push(Action::CacheVideos(vec![*video]));
            app.actions.push(Action::PlayUris {
                uris: vec![uri],
                index: 0,
            });
        }
    }
}

#[cfg(test)]
mod dropdown_tests {
    use super::*;

    #[test]
    fn arrows_walk_the_rows_and_return_to_the_typed_text() {
        assert_eq!(step_highlight(None, 3, true), Some(0));
        assert_eq!(step_highlight(Some(0), 3, true), Some(1));
        assert_eq!(step_highlight(Some(2), 3, true), None);
        assert_eq!(step_highlight(None, 3, false), Some(2));
        assert_eq!(step_highlight(Some(0), 3, false), None);
        assert_eq!(step_highlight(Some(2), 3, false), Some(1));
        assert_eq!(step_highlight(None, 0, true), None);
    }

    #[test]
    fn the_height_is_the_rows_down_to_above_the_player_bar() {
        // 15 rows on a 1080 high window: all of them, 1008 high at most.
        let tall = dropdown_height(15.0 * HIT_ROW + 18.0, 52.0, 1080.0);
        assert!(tall > 800.0, "{tall}");
        assert_eq!(52.0 + tall, 1080.0 - BOTTOM_MARGIN);
        // A short window: it still fills to the margin.
        let short = dropdown_height(2000.0, 52.0, 500.0);
        assert_eq!(52.0 + short, 500.0 - BOTTOM_MARGIN);
        // Few rows: no taller than they are.
        assert_eq!(dropdown_height(130.0, 52.0, 1080.0), 130.0);
    }

    #[test]
    fn the_dropdown_has_the_fields_width_and_left_edge() {
        let field = Rect::from_min_size(pos2(812.0, 12.0), vec2(280.0, 36.0));
        let rect = dropdown_rect(field, 200.0);
        assert_eq!(rect.left(), field.left());
        assert_eq!(rect.width(), field.width());
        assert_eq!(rect.top(), field.bottom() + DROPDOWN_GAP);
    }

    fn srgb_lin(c: u8) -> f32 {
        let v = f32::from(c) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let lum = |c: egui::Color32| {
            0.2126 * srgb_lin(c.r()) + 0.7152 * srgb_lin(c.g()) + 0.0722 * srgb_lin(c.b())
        };
        let (l1, l2) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (l1 + 0.05) / (l2 + 0.05)
    }

    fn collect_shapes(
        shape: &egui::Shape,
        out_rects: &mut Vec<egui::epaint::RectShape>,
        out_circles: &mut Vec<egui::epaint::CircleShape>,
        out_texts: &mut Vec<(String, egui::Color32)>,
    ) {
        match shape {
            egui::Shape::Rect(r) => out_rects.push(r.clone()),
            egui::Shape::Circle(c) => out_circles.push(*c),
            egui::Shape::Text(t) => {
                let mut col = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.color)
                    .unwrap_or(t.fallback_color);
                if col == egui::Color32::PLACEHOLDER {
                    col = t.fallback_color;
                }
                out_texts.push((t.galley.text().to_string(), col));
            }
            egui::Shape::Vec(v) => {
                for child in v {
                    collect_shapes(child, out_rects, out_circles, out_texts);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn light_mode_search_contrast_and_hairlines() {
        let root = crate::paths::unique_test_dir("search-light");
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
        app.backend.set_offline(true);
        let light = theme::Palette::light();
        app.palette = light;

        let ctx = egui::Context::default();
        theme::install(&ctx);

        // 1. Search results page: pill hairline, genre_card, and hovered result_row.
        app.search.committed = "demo".into();
        let genre = crate::api::models::SearchGenre {
            title: "Electronic".into(),
            api_path: "pages/genre_electronic".into(),
        };
        let track = crate::api::models::Track {
            id: Some("t1".into()),
            uri: "tidal:track:t1".into(),
            name: "Daylight".into(),
            artists: vec![crate::api::models::ArtistRef {
                id: Some("a1".into()),
                name: "ArtistOne".into(),
                ..Default::default()
            }],
            album: Some(crate::api::models::Album {
                id: "alb1".into(),
                name: "AlbumOne".into(),
                release_date: Some("2024-01-01".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        app.search.results = Loadable::Loaded(Arc::new(SearchResults {
            tracks: Some(crate::api::models::Page {
                items: vec![track.clone()],
                ..Default::default()
            }),
            ..Default::default()
        }));

        let mut rects = Vec::new();
        let mut circles = Vec::new();
        let mut texts = Vec::new();
        let mut row_pos = pos2(100.0, 220.0);
        for pass in 0..2 {
            let events = if pass == 1 {
                vec![egui::Event::PointerMoved(row_pos)]
            } else {
                Vec::new()
            };
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(&mut app, ui);
                    genre_card(&mut app, ui, &genre);
                    let row_top = ui.cursor().top();
                    result_row(
                        &mut app,
                        ui,
                        0,
                        ResultRow {
                            id: "t1".into(),
                            kind_id: "track",
                            quality: None,
                            image: None,
                            round: false,
                            title: &track.name,
                            explicit: false,
                            ai: false,
                            blocked: false,
                            upload: false,
                            kind: Some("Track".into()),
                            names: vec![("ArtistOne".into(), None)],
                            meta: Some("2024".into()),
                            action: RowAction::Open(Page::Album("alb1".into())),
                            menu: RowMenu::Track(&track),
                        },
                    );
                    row_pos = pos2(100.0, row_top + 40.0);
                },
            );
            out.textures_delta.clear();
            rects.clear();
            circles.clear();
            texts.clear();
            for s in &out.shapes {
                collect_shapes(&s.shape, &mut rects, &mut circles, &mut texts);
            }
        }

        let hairline = rects
            .iter()
            .find(|r| (r.rect.height() - 1.0).abs() < 0.1 && r.rect.width() > 200.0)
            .expect("filter-pills hairline rect");
        assert!(
            hairline.fill != egui::Color32::from_white_alpha(20) && hairline.fill.r() < 245,
            "pill hairline must be visible on light window, got {:?}",
            hairline.fill
        );

        let go_genre_col = texts
            .iter()
            .find(|(t, _)| t == "Go to genre")
            .map(|(_, c)| *c)
            .expect("Go to genre text");
        assert!(
            contrast(go_genre_col, light.window) >= 4.5,
            "Go to genre contrast too low on light window: {go_genre_col:?}"
        );

        let genre_fill = rects
            .iter()
            .find(|r| (r.rect.height() - 66.0).abs() < 0.5)
            .map(|r| r.fill)
            .expect("genre_card rect");
        assert!(
            genre_fill.r() < 245 && genre_fill != egui::Color32::from_white_alpha(22),
            "genre_card fill must not be white-alpha on light window, got {genre_fill:?}"
        );

        let row_hover = rects
            .iter()
            .find(|r| (r.rect.height() - 80.0).abs() < 0.5)
            .map(|r| r.fill)
            .expect("hovered result_row fill");
        assert!(
            row_hover.r() < 245 && row_hover != egui::Color32::from_white_alpha(26),
            "result_row hover fill must not be white-alpha on light window, got {row_hover:?}"
        );

        let track_sub_col = texts
            .iter()
            .find(|(t, _)| t == "Track")
            .map(|(_, c)| *c)
            .expect("result_row secondary text");
        assert!(
            contrast(track_sub_col, light.window) >= 4.5,
            "result_row secondary text contrast too low on light window: {track_sub_col:?}"
        );

        // 2. Dropdown suggestion_row icon circle and hit_row secondary text over #ffffff overlay.
        let suggestion = crate::api::models::SearchSuggestion {
            query: "daylight".into(),
            highlights: vec![(0, 3)],
        };
        let hit = TopHit::Track(track);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                suggestion_row(
                    &mut app,
                    ui,
                    &suggestion,
                    RowState {
                        selected: false,
                        activate: false,
                        scroll_to: false,
                    },
                );
                hit_row(
                    &mut app,
                    ui,
                    0,
                    &hit,
                    RowState {
                        selected: false,
                        activate: false,
                        scroll_to: false,
                    },
                );
            },
        );
        out.textures_delta.clear();
        rects.clear();
        circles.clear();
        texts.clear();
        for s in &out.shapes {
            collect_shapes(&s.shape, &mut rects, &mut circles, &mut texts);
        }

        let sug_circle = circles
            .iter()
            .find(|c| (c.radius - 14.0).abs() < 0.5)
            .map(|c| c.fill)
            .expect("suggestion_row circle");
        assert!(
            sug_circle.r() < 245 && sug_circle != egui::Color32::from_white_alpha(24),
            "suggestion_row icon circle must not be white-alpha on light overlay, got {sug_circle:?}"
        );

        let hit_sub_col = texts
            .iter()
            .find(|(t, _)| t.contains("Track"))
            .map(|(_, c)| *c)
            .expect("hit_row secondary text");
        assert!(
            contrast(hit_sub_col, light.overlay) >= 4.5,
            "hit_row secondary text contrast too low on light overlay: {hit_sub_col:?}"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_videos_play_natively_and_dropdown_hover_follows_palette_dark() {
        let root = crate::paths::unique_test_dir("search-video-native");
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

        let video = crate::api::models::Video {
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

        // 1. RecentSearch video activates native playback (CacheVideos + PlayUris), not OpenUrl.
        let recent = crate::recent_searches::RecentSearch::from_video(&video);
        app.actions.clear();
        take_recent(&mut app, &recent);
        assert!(
            app.actions.iter().any(
                |a| matches!(a, Action::CacheVideos(v) if v.len() == 1 && v[0].id == "441699021")
            ),
            "expected CacheVideos, got {:?}",
            app.actions
        );
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::PlayUris { uris, index: 0 } if uris == &["tidal:video:441699021"]
            )),
            "expected native PlayUris, got {:?}",
            app.actions
        );
        assert!(
            !app.actions.iter().any(|a| matches!(a, Action::OpenUrl(_))),
            "video must not open external URL"
        );

        // 2. Dropdown TopHit::Video activates native playback when taken.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let hit = TopHit::Video(video.clone());
        app.actions.clear();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                hit_row(
                    &mut app,
                    ui,
                    0,
                    &hit,
                    RowState {
                        selected: true,
                        activate: true,
                        scroll_to: false,
                    },
                );
            },
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|a| matches!(
                a,
                Action::PlayUris { uris, index: 0 } if uris == &["tidal:video:441699021"]
            )),
            "dropdown video hit must emit PlayUris, got {:?}",
            app.actions
        );
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::CacheVideos(v) if v[0].id == "441699021"))
        );
        assert!(!app.actions.iter().any(|a| matches!(a, Action::OpenUrl(_))));

        // 3. dropdown_hover branches on palette.dark rather than ui.visuals().dark_mode.
        ctx.set_visuals(egui::Visuals::dark());
        app.palette = theme::Palette::light();
        let suggestion = crate::api::models::SearchSuggestion {
            query: "daft".into(),
            highlights: vec![],
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                suggestion_row(
                    &mut app,
                    ui,
                    &suggestion,
                    RowState {
                        selected: true,
                        activate: false,
                        scroll_to: false,
                    },
                );
            },
        );
        out.textures_delta.clear();
        let mut rects = Vec::new();
        let mut circles = Vec::new();
        let mut texts = Vec::new();
        for s in &out.shapes {
            collect_shapes(&s.shape, &mut rects, &mut circles, &mut texts);
        }
        let hover_rect = rects
            .iter()
            .find(|r| (r.rect.height() - TEXT_ROW).abs() < 0.5)
            .expect("selected dropdown row hover fill");
        assert_eq!(
            hover_rect.fill,
            egui::Color32::from_black_alpha(14),
            "light palette over dark visuals must use dark-alpha hover wash"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_upload_and_unlisted_top_hit_play_exact_uri_and_empty_tabs_render_state() {
        let tracks = vec!["tidal:track:1".to_string(), "tidal:track:2".to_string()];
        let uploads = vec!["tidal:track:900".to_string(), "tidal:track:901".to_string()];

        // Upload plays from upload_uris at its exact index, not track_uris[0].
        match track_play_action("tidal:track:901", true, &tracks, &uploads) {
            RowAction::Play(uris, index) => {
                assert_eq!(uris, uploads);
                assert_eq!(index, 1);
            }
            _ => panic!("expected RowAction::Play"),
        }
        // Upload absent from upload_uris falls back to playing just itself.
        match track_play_action("tidal:track:999", true, &tracks, &uploads) {
            RowAction::Play(uris, index) => {
                assert_eq!(uris, vec!["tidal:track:999"]);
                assert_eq!(index, 0);
            }
            _ => panic!("expected RowAction::Play"),
        }
        // TopHit::Track absent from results.tracks plays itself instead of track_uris[0].
        match track_play_action("tidal:track:42", false, &tracks, &uploads) {
            RowAction::Play(uris, index) => {
                assert_eq!(uris, vec!["tidal:track:42"]);
                assert_eq!(index, 0);
            }
            _ => panic!("expected RowAction::Play"),
        }
        // Track present in results.tracks plays from track_uris at its index.
        match track_play_action("tidal:track:2", false, &tracks, &uploads) {
            RowAction::Play(uris, index) => {
                assert_eq!(uris, tracks);
                assert_eq!(index, 1);
            }
            _ => panic!("expected RowAction::Play"),
        }

        let root = crate::paths::unique_test_dir("search-tab-empty-and-rtl");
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
        app.search.committed = "daft".into();
        app.search.filter = SearchFilter::Albums;
        app.search.results = Loadable::Loaded(Arc::new(SearchResults {
            tracks: Some(crate::api::models::Page {
                items: vec![crate::api::models::Track {
                    id: Some("1".into()),
                    uri: "tidal:track:1".into(),
                    name: "One More Time".into(),
                    ..Default::default()
                }],
                total: 1,
                limit: 50,
                offset: 0,
                next: None,
            }),
            ..Default::default()
        }));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                show(&mut app, ui);
            },
        );
        out.textures_delta.clear();
        let mut rects = Vec::new();
        let mut circles = Vec::new();
        let mut texts = Vec::new();
        for s in &out.shapes {
            collect_shapes(&s.shape, &mut rects, &mut circles, &mut texts);
        }
        assert!(
            texts.iter().any(|(t, _)| t == "No albums found"),
            "empty Albums tab must render per-tab empty state, got {texts:?}"
        );

        // RTL recent search entry shapes and aligns with Align::RIGHT via bidi::layout.
        let recent = crate::recent_searches::RecentSearch {
            kind: crate::recent_searches::RecentKind::Track,
            id: "tidal:track:55".into(),
            title: "مرحبا بالعالم".into(),
            names: "فيروز".into(),
            images: Vec::new(),
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 120.0))),
                ..Default::default()
            },
            |ui| {
                recent_item_row(
                    &mut app,
                    ui,
                    &recent,
                    RowState {
                        selected: false,
                        activate: false,
                        scroll_to: false,
                    },
                );
            },
        );
        out.textures_delta.clear();
        let has_rtl_title = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t) => t.galley.job.halign == Align::RIGHT,
            _ => false,
        });
        assert!(
            has_rtl_title,
            "recent_item_row must shape RTL titles with Align::RIGHT"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn top_results_with_top_hits_does_not_paginate_categories() {
        let track = crate::api::models::Track {
            id: Some("1".into()),
            uri: "tidal:track:1".into(),
            name: "Track One".into(),
            ..Default::default()
        };
        let mut results = SearchResults {
            tracks: Some(crate::api::models::Page {
                items: vec![track.clone()],
                total: 100,
                limit: 20,
                offset: 0,
                next: Some("next".into()),
            }),
            ..Default::default()
        };
        assert_eq!(search_next_offset(&results, SearchFilter::All), Some(20));

        results.top_hits = vec![TopHit::Track(track)];
        assert_eq!(search_next_offset(&results, SearchFilter::All), None);
        assert_eq!(search_next_offset(&results, SearchFilter::Songs), Some(20));
    }

    #[test]
    fn scrolled_out_highlighted_hit_row_activates_on_enter() {
        let root = crate::paths::unique_test_dir("search-hit-offscreen-enter");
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
        app.search.dropdown = true;
        let hit = TopHit::Album(crate::api::models::Album {
            id: "alb-99".into(),
            uri: "tidal:album:alb-99".into(),
            name: "Offscreen Album".into(),
            ..Default::default()
        });
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 80.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(clip),
                ..Default::default()
            },
            |ui| {
                ui.set_clip_rect(clip);
                // Push the row far below the clip rect so `is_rect_visible` is false.
                ui.add_space(400.0);
                hit_row(
                    &mut app,
                    ui,
                    5,
                    &hit,
                    RowState {
                        selected: true,
                        activate: true,
                        scroll_to: false,
                    },
                );
            },
        );
        out.textures_delta.clear();
        assert!(!app.search.dropdown);
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::RememberOpened(_))),
            "offscreen Enter must still record recent item: {:?}",
            app.actions
        );
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::Open(Page::Album(id)) if id == "alb-99")),
            "offscreen Enter must still open highlighted hit: {:?}",
            app.actions
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
