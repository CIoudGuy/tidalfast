//! The left panel: navigation and Your Library.

use egui::{CornerRadius, Frame, Margin, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Dialog, DragContext, DragEntry, DragTrack, Loadable, Page};
use crate::settings::{LIKED_SONGS_KEY, LibraryShelf as Filter, LibrarySort};
use crate::theme::{self, Icon, Palette};

const DEFAULT_ROW_HEIGHT: f32 = 52.0;
/// The icon rail, 72 wide as measured on tidal.com.
pub(crate) const RAIL_WIDTH: f32 = 72.0;
const RAIL_BUTTON_WIDTH: f32 = 40.0;
/// A playlist cover's box in the rail: 52 square at 10 from the edge.
const RAIL_ROW_BOX: f32 = 52.0;
/// How much of a sidebar a theme slides out of its place still shows, at
/// least, for the pointer to find.
const SLID_STRIP: f32 = 8.0;

struct Entry {
    image: Option<String>,
    grid_image: Option<String>,
    name: String,
    subtitle: String,
    grid_subtitle: String,
    page: Page,
    uri: String,
    round: bool,
    liked: bool,
    /// The account's own playlist: the one it may rename and delete.
    owned: bool,
    /// A playlist the account may drop songs on.
    editable: bool,
    playlist_index: Option<usize>,
    /// A folder row: its rootlist id, whether it is rolled up, and how
    /// many playlists it holds.
    folder: Option<(String, bool, usize)>,
    /// How deep inside folders the row sits, for the indent.
    depth: u8,
    added_at: Option<i64>,
}

impl Entry {
    fn ordering_key(&self) -> &str {
        if self.liked {
            LIKED_SONGS_KEY
        } else {
            &self.uri
        }
    }
}

/// The context a library row plays, matching the cover play button and the
/// right-click menu. Liked Songs has no URI of its own and plays the
/// account's collection instead.
fn entry_play_uri(app: &App, entry: &Entry) -> Option<String> {
    if entry.liked {
        app.user
            .as_ref()
            .map(|_| crate::settings::LIKED_SONGS_KEY.to_string())
    } else if entry.uri.is_empty() {
        None
    } else {
        Some(entry.uri.clone())
    }
}

fn entry_is_playing_context(entry: &Entry, context: Option<&str>) -> bool {
    if entry.liked {
        context.is_some_and(|context| context.ends_with(":collection"))
    } else {
        !entry.uri.is_empty() && context == Some(entry.uri.as_str())
    }
}

fn cover_play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    index: usize,
    cover_rect: Rect,
    parent: &egui::Response,
    current_context: bool,
) -> bool {
    let Some(uri) = entry_play_uri(app, entry) else {
        return false;
    };
    // The control pauses only while this context is actually playing; a
    // paused one keeps the play glyph, but pressing it resumes in place
    // instead of restarting the context.
    let playing = current_context && app.believed_playing();
    let play = ui.interact(
        cover_rect,
        ui.id().with(("library-cover-play", index)),
        Sense::click(),
    );
    let play_hover = play.hovered();
    if play_hover || parent.hovered() {
        let radius = if entry.round {
            (cover_rect.width() / 2.0).min(127.0) as u8
        } else {
            2
        };
        ui.painter().rect_filled(
            cover_rect,
            CornerRadius::same(radius),
            egui::Color32::from_black_alpha(204),
        );
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let icon_size = (cover_rect.width() * 0.34).clamp(12.0, 26.0);
        icon.image(
            if play_hover {
                app.palette.accent
            } else {
                egui::Color32::WHITE
            },
            icon_size,
        )
        .paint_at(
            ui,
            Rect::from_center_size(
                cover_rect.center() + theme::play_glyph_offset(icon, icon_size),
                Vec2::splat(icon_size),
            ),
        );
    }
    if !play.clicked() {
        return false;
    }
    // The first click of a double click plays; the second must not play again.
    if !play.double_clicked() {
        if current_context {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayContext {
                uri,
                offset_uri: None,
                offset_index: None,
            });
        }
    }
    true
}

fn grid_play_rect(cover_rect: Rect) -> Rect {
    let size = (cover_rect.width() * 0.3).clamp(32.0, 44.0);
    let inset = LIBRARY_ITEM_PADDING + size / 2.0;
    Rect::from_center_size(
        pos2(cover_rect.right() - inset, cover_rect.bottom() - inset),
        Vec2::splat(size),
    )
}

fn grid_pin_rect(cover_rect: Rect) -> Rect {
    Rect::from_center_size(cover_rect.left_top() + Vec2::splat(12.0), Vec2::splat(20.0))
}

fn grid_play_button(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    cover_rect: Rect,
    parent: &egui::Response,
    playing_here: bool,
) -> bool {
    let Some(uri) = entry_play_uri(app, entry) else {
        return false;
    };
    let rect = grid_play_rect(cover_rect);
    let size = rect.width();
    let button = ui.interact(rect, ui.id().with("library-grid-play"), Sense::click());
    let playing = playing_here && app.believed_playing();
    let locale = app.locale;
    let entry_name = &entry.name;
    button.widget_info(|| {
        let label = if playing {
            // Translators: The play button on a Library card. {name} is the playlist, album, or artist.
            gettext(locale, "Pause {name}")
        } else {
            // Translators: The play button on a Library card. {name} is the playlist, album, or artist.
            gettext(locale, "Play {name}")
        }
        .replace("{name}", entry_name);
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    if parent.hovered() || playing_here || button.has_focus() {
        let fill = if button.hovered() {
            app.palette.accent_hover
        } else {
            app.palette.accent
        };
        ui.painter().add(
            egui::epaint::Shadow {
                offset: [0, 4],
                blur: 12,
                spread: 0,
                color: egui::Color32::from_black_alpha(90),
            }
            .as_shape(rect, egui::CornerRadius::same(127)),
        );
        ui.painter().circle_filled(rect.center(), size / 2.0, fill);
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let icon_size = size * 0.42;
        icon.image(app.palette.on_accent, icon_size).paint_at(
            ui,
            Rect::from_center_size(
                rect.center() + theme::play_glyph_offset(icon, icon_size),
                Vec2::splat(icon_size),
            ),
        );
    }
    if !button.clicked() {
        return false;
    }
    if playing_here {
        app.actions.push(Action::TogglePlay);
    } else {
        app.actions.push(Action::PlayContext {
            uri,
            offset_uri: None,
            offset_index: None,
        });
    }
    true
}

/// A song, album, playlist, mix or artist is being dragged.
fn dragging_item(ctx: &egui::Context) -> bool {
    egui::DragAndDrop::has_payload_of_type::<DragTrack>(ctx)
        || egui::DragAndDrop::has_payload_of_type::<DragContext>(ctx)
}

/// Whether a sidebar row takes the drag in flight: Liked Songs takes
/// anything (it is the collection), a playlist of this account takes songs,
/// albums and playlists, but not mixes or artists.
fn accepts_drop(entry: &Entry, context: Option<&DragContext>) -> bool {
    entry.liked || (entry.editable && context.is_none_or(DragContext::addable_to_playlist))
}

fn finish_entry_interaction(
    app: &mut App,
    ui: &mut egui::Ui,
    response: &egui::Response,
    entry: &Entry,
    cover_took_click: bool,
    custom_order: bool,
    drop_allowed: bool,
) {
    if response.hovered()
        && let Some(image) = &entry.image
    {
        app.actions.push(Action::PrepareTint(image.clone()));
    }
    if !entry.ordering_key().is_empty() && response.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragEntry {
                uri: entry.ordering_key().to_string(),
                title: entry.name.clone(),
                image: entry.image.clone(),
            },
        );
    }
    if drop_allowed
        && accepts_drop(entry, None)
        && egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx())
        && let Some(track) = response.dnd_release_payload::<DragTrack>()
    {
        if entry.liked {
            app.actions.push(Action::SetSavedMany {
                uris: track
                    .items
                    .iter()
                    .map(|item| item.uri().to_string())
                    .collect(),
                saved: true,
            });
        } else if let Page::Playlist(id) = &entry.page {
            app.actions.push(Action::AddToPlaylist {
                playlist_id: id.clone(),
                playlist_name: entry.name.clone(),
                items: track.items.clone(),
            });
        }
    }
    if drop_allowed
        && accepts_drop(
            entry,
            egui::DragAndDrop::payload::<DragContext>(ui.ctx()).as_deref(),
        )
        && egui::DragAndDrop::has_payload_of_type::<DragContext>(ui.ctx())
        && let Some(context) = response.dnd_release_payload::<DragContext>()
    {
        if entry.liked {
            app.actions.push(Action::SetSavedMany {
                uris: vec![context.uri.clone()],
                saved: true,
            });
        } else if let Page::Playlist(id) = &entry.page {
            app.actions.push(Action::AddContextToPlaylist {
                playlist_id: id.clone(),
                playlist_name: entry.name.clone(),
                context_uri: context.uri.clone(),
            });
        }
    }
    // A playlist dropped on a folder row goes into that folder.
    if let Some((folder_id, _, _)) = &entry.folder
        && egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx())
        && let Some(drag) = response.dnd_release_payload::<DragEntry>()
        && let Some(playlist_id) = playlist_id_of(&drag.uri)
    {
        app.actions.push(Action::MoveToFolder {
            playlist_id: playlist_id.to_string(),
            folder_id: Some(folder_id.clone()),
        });
    }
    theme::focus_ring(ui, response);
    if response.clicked()
        && let Some((folder_id, _, _)) = &entry.folder
    {
        app.actions.push(Action::ToggleFolder(folder_id.clone()));
    } else if response.clicked() && !cover_took_click && entry.folder.is_none() {
        app.actions.push(Action::Open(entry.page.clone()));
    }
    if !app.settings.sidebar_grid
        && response.double_clicked()
        && entry.folder.is_none()
        && !cover_took_click
        && let Some(uri) = entry_play_uri(app, entry)
    {
        app.actions.push(Action::PlayContext {
            uri,
            offset_uri: None,
            offset_index: None,
        });
    }
    entry_menu(app, response, entry, custom_order);
    crate::autoscroll::row(ui, response);
}

fn playlist_id_of(uri: &str) -> Option<&str> {
    uri.strip_prefix("tidal:playlist:")
        .filter(|id| !id.is_empty())
}

/// A row is on screen: its playlist's creator is looked up if unnamed.
fn want_creator(app: &App, entry: &Entry) {
    if let Some(playlist) = entry
        .playlist_index
        .and_then(|index| app.library.playlists.get()?.get(index))
    {
        let _ = app.creator_of(playlist);
    }
}

fn playlist_entry_id(entry: &Entry) -> Option<&str> {
    match &entry.page {
        Page::Playlist(id) if entry.folder.is_none() => Some(id),
        _ => None,
    }
}

fn subtree_playlist_ids<'a>(
    folders: &'a [crate::api::models::PlaylistFolder],
    root: &'a str,
    seen: &mut std::collections::HashSet<&'a str>,
    out: &mut std::collections::HashSet<&'a str>,
) {
    if !seen.insert(root) {
        return;
    }
    if let Some(folder) = folders.iter().find(|folder| folder.id == root) {
        for id in &folder.playlist_ids {
            out.insert(id.as_str());
        }
    }
    for child in folders
        .iter()
        .filter(|folder| folder.parent_id.as_deref() == Some(root))
    {
        subtree_playlist_ids(folders, &child.id, seen, out);
    }
}

/// Lays TIDAL's folders into the unpinned part of the playlist list: each
/// folder is a row, followed by its playlists while it is open. Playlists
/// in no folder keep their place after the folders. A list hidden by a
/// search or shown as a grid stays flat.
fn group_folders(app: &App, entries: &mut Vec<Entry>, pinned_rows: usize) {
    if app.library.folders.is_empty() {
        return;
    }
    let mut rest = entries.split_off(pinned_rows.min(entries.len()));
    let mut out = Vec::new();
    // Direct children first, the folders in the order TIDAL gave.
    fn emit(
        app: &App,
        parent: Option<&str>,
        depth: u8,
        rest: &mut Vec<Entry>,
        out: &mut Vec<Entry>,
    ) {
        for folder in app
            .library
            .folders
            .iter()
            .filter(|folder| folder.parent_id.as_deref() == parent)
        {
            let collapsed = app.settings.collapsed_folders.contains(&folder.id);
            let mut subtree_ids = std::collections::HashSet::new();
            let mut seen_folders = std::collections::HashSet::new();
            subtree_playlist_ids(
                &app.library.folders,
                &folder.id,
                &mut seen_folders,
                &mut subtree_ids,
            );
            let count = subtree_ids.len();
            out.push(Entry {
                image: None,
                grid_image: None,
                name: folder.name.clone(),
                subtitle: crate::i18n::ngettext(
                    app.locale,
                    // Translators: Keep {count} exactly as written. A folder's size in the sidebar.
                    "{count} item",
                    "{count} items",
                    count as u32,
                )
                .replace("{count}", &count.to_string()),
                grid_subtitle: String::new(),
                page: Page::Playlists,
                uri: String::new(),
                round: false,
                liked: false,
                owned: false,
                editable: false,
                playlist_index: None,
                folder: Some((folder.id.clone(), collapsed, count)),
                depth,
                added_at: None,
            });
            if collapsed {
                // Playlists inside this folder and any descendant subfolder
                // stay out of the list and out of the top level too.
                rest.retain(|entry| {
                    playlist_entry_id(entry).is_none_or(|id| !subtree_ids.contains(id))
                });
                continue;
            }
            for id in &folder.playlist_ids {
                if let Some(at) = rest
                    .iter()
                    .position(|entry| playlist_entry_id(entry) == Some(id.as_str()))
                {
                    let mut entry = rest.remove(at);
                    entry.depth = depth + 1;
                    out.push(entry);
                }
            }
            emit(app, Some(&folder.id), depth + 1, rest, out);
        }
    }
    emit(app, None, 0, &mut rest, &mut out);
    out.append(&mut rest);
    entries.append(&mut out);
}

/// The folder a drop at `slot` puts a playlist in: the one holding the row
/// that follows it, else the top level.
fn folder_at_slot(app: &App, entries: &[Entry], slot: usize) -> Option<String> {
    let next = entries.get(slot)?;
    let id = playlist_entry_id(next)?;
    app.library
        .folders
        .iter()
        .find(|folder| folder.playlist_ids.iter().any(|held| held == id))
        .map(|folder| folder.id.clone())
}

fn liked_entry(app: &App) -> Entry {
    let subtitle = match app.library.liked.total {
        Some(total) => app.locale.liked_song_count(total),
        None => gettext(app.locale, "Playlist").into_owned(),
    };
    let grid_subtitle = app
        .library
        .liked
        .total
        .map_or_else(String::new, |total| app.locale.song_count(total));
    Entry {
        image: None,
        grid_image: None,
        name: gettext(app.locale, "Tracks").into_owned(),
        subtitle,
        grid_subtitle,
        page: Page::LikedSongs,
        uri: String::new(),
        round: false,
        liked: true,
        owned: false,
        editable: false,
        playlist_index: None,
        folder: None,
        depth: 0,
        added_at: None,
    }
}

pub(crate) fn selected_sort(app: &App, shelf: Filter) -> LibrarySort {
    if let Some(sort) = app.settings.library_sort.get(&shelf).copied()
        && sort.supports(shelf)
    {
        return sort;
    }
    if shelf != Filter::Playlists {
        LibrarySort::Library
    } else if !app.settings.sidebar_order.is_empty() {
        LibrarySort::Local
    } else {
        LibrarySort::RecentlyPlayed
    }
}

/// Offer only the sort modes supported by this shelf and queue the selected change.
fn sort_menu(app: &mut App, response: &egui::Response, shelf: Filter, selected: LibrarySort) {
    super::widgets::show_menu_popup(response, None, app.palette, |ui| {
        if shelf == Filter::Playlists {
            super::plugin_dom::menu_named("folders-playlists-sort-menu");
        }
        let locale = app.locale;
        let labels = [
            (LibrarySort::Library, gettext(locale, "Library order")),
            (
                LibrarySort::RecentlyPlayed,
                gettext(locale, "Recently played"),
            ),
            (LibrarySort::Name, gettext(locale, "Name")),
            (
                LibrarySort::RecentlyAdded,
                gettext(locale, "Recently added"),
            ),
            (LibrarySort::Local, gettext(locale, "Local custom order")),
            (LibrarySort::Tidal, gettext(locale, "TIDAL order")),
        ];
        let width = labels
            .iter()
            .map(|(_, label)| {
                ui.painter()
                    .layout_no_wrap(label.to_string(), theme::regular(13.5), app.palette.text)
                    .size()
                    .x
            })
            .fold(140.0_f32, f32::max)
            + 52.0;
        ui.set_width(width.min(ui.ctx().content_rect().width() - 24.0));
        for (sort, label) in &labels {
            if !sort.supports(shelf)
                || (*sort == LibrarySort::Library && shelf == Filter::Playlists)
                || (*sort == LibrarySort::Local && app.settings.sidebar_order.is_empty())
            {
                continue;
            }
            if super::widgets::menu_item(
                ui,
                &app.palette,
                (*sort == selected).then_some(Icon::Check),
                label,
            ) {
                app.actions
                    .push(Action::SetLibrarySort { shelf, sort: *sort });
            }
        }
    });
}

fn saved_time(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|text| text.parse::<jiff::Timestamp>().ok())
        .map(|time| time.as_millisecond())
}

/// Build the ranks once per frame, keeping the first occurrence just as
/// `position` did. Searching the whole order from a sort comparator makes
/// scrolling a large library quadratic even when only visible rows are drawn.
fn first_ranks<'a>(
    keys: impl Iterator<Item = &'a str>,
) -> std::collections::HashMap<&'a str, usize> {
    let mut ranks = std::collections::HashMap::new();
    for (rank, key) in keys.enumerate() {
        ranks.entry(key).or_insert(rank);
    }
    ranks
}

/// Applies the selected library order, then places pins first in their saved
/// order. New playlists precede a saved local arrangement, and pinned playlists
/// are shown at the top level rather than inside their folders.
fn order_entries(app: &App, shelf: Filter, sort: LibrarySort, entries: &mut [Entry]) {
    match sort {
        LibrarySort::Name => {
            entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.uri.clone()))
        }
        LibrarySort::RecentlyPlayed => {
            let ranks = first_ranks(app.recent_contexts.iter().map(String::as_str));
            let liked_uri = app
                .user_id()
                .map(|_| crate::settings::LIKED_SONGS_KEY.to_string());
            entries.sort_by_cached_key(|entry| {
                let key = if entry.liked {
                    liked_uri.as_deref()
                } else {
                    Some(entry.uri.as_str())
                };
                key.and_then(|key| ranks.get(key))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        LibrarySort::RecentlyAdded => entries
            .sort_by_key(|entry| (entry.added_at.is_none(), std::cmp::Reverse(entry.added_at))),
        LibrarySort::Local => {
            let ranks = first_ranks(app.settings.sidebar_order.iter().map(String::as_str));
            entries.sort_by_cached_key(|entry| match ranks.get(entry.ordering_key()) {
                Some(&rank) => (1, rank),
                None => (0, entry.playlist_index.unwrap_or(0)),
            });
        }
        LibrarySort::Tidal => entries.sort_by_key(|entry| entry.liked),
        LibrarySort::Library => {}
    }
    let pins = app.settings.library_pins();
    let ranks = first_ranks(pins.iter().map(String::as_str));
    entries.sort_by_cached_key(|entry| {
        ranks
            .get(entry.ordering_key())
            .copied()
            .unwrap_or(usize::MAX)
    });
    if shelf == Filter::Playlists {
        for entry in entries {
            if app.settings.pinned_contexts.contains(&entry.uri) {
                entry.depth = 0;
            }
        }
    }
}

/// TIDAL's collapsed sidebar: the mark (an expand arrow under the pointer),
/// the navigation icons, the create button and the playlists' covers.
fn rail(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let page = app.page().clone();
    ui.spacing_mut().item_spacing.y = 0.0;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    let mark = Rect::from_center_size(pos2(head.center().x, head.top() + 30.0), Vec2::splat(32.0));
    let expand = ui.interact(mark, ui.id().with("rail-expand"), Sense::click());
    if expand.hovered() {
        Icon::ArrowRightToLine
            .image(palette.text, 20.0)
            .paint_at(ui, Rect::from_center_size(mark.center(), Vec2::splat(20.0)));
    } else {
        theme::logo(ui, mark.center(), 24.0, palette.text);
    }
    let (ctrl, cmd) = (
        gettext(locale, "Show sidebar (Ctrl+B)"),
        gettext(locale, "Show sidebar (Cmd+B)"),
    );
    let label = super::keys::platform_shortcut(&ctrl, &cmd);
    expand.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &expand);
    if expand
        .on_hover_cursor(egui::CursorIcon::ResizeEast)
        .on_hover_text(label)
        .clicked()
    {
        app.actions.push(Action::ToggleSidebar);
    }
    if rail_button(
        ui,
        &palette,
        "sidebar-music",
        Icon::Music,
        gettext(locale, "Home").as_ref(),
        page == Page::Home,
    )
    .clicked()
    {
        app.actions.push(Action::Open(Page::Home));
    }
    feed_row(app, ui, &palette, &page, true);
    if rail_button(
        ui,
        &palette,
        "sidebar-explore",
        Icon::Globe,
        gettext(locale, "Explore").as_ref(),
        super::explore::is_explore(&page),
    )
    .clicked()
    {
        app.actions.push(Action::Open(super::explore::page()));
    }
    let collection = rail_button(
        ui,
        &palette,
        "sidebar-collection-menu",
        Icon::Collection,
        gettext(locale, "Collection").as_ref(),
        collection_active(&page),
    );
    // TIDAL's collapsed sidebar keeps its rows and the Collection submenu
    // in the page (their words hidden): plugins find and rewrite them.
    collection_flyout(app, ui, &collection, collection.rect.right() + 4.0, true);
    let studio_rect = studio_row(app, ui, &palette, &page, true);
    if super::plugin_dom::on() {
        note_nav_items(app, &page, |i, last| {
            studio_rect.translate(vec2(0.0, -studio_rect.height() * (last - i) as f32))
        });
    }

    // "All playlists" shrinks to its create button.
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    heading_box(ui, &palette, header);
    let create = Rect::from_center_size(
        pos2(header.center().x, header.top() + 35.0),
        Vec2::splat(24.0),
    );
    if sidebar_icon_button(
        ui,
        &palette,
        create,
        Icon::CirclePlusFilled,
        &gettext(locale, "Create a playlist"),
        None,
    )
    .clicked()
    {
        app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
            name: String::new(),
            public: false,
            add_uris: Vec::new(),
            description: String::new(),
        }));
    }

    let sort = selected_sort(app, Filter::Playlists);
    let (entries, pinned_rows) = cached_entries(app, Filter::Playlists, sort, "", false, true);
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let playing_name = palette.playing_name(super::player_bar::playing_quality(app));
    let custom_order = sort == LibrarySort::Local;
    egui::ScrollArea::vertical()
        .id_salt("sidebar-rail-list")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            if app.library.playlists.is_loading() && entries.is_empty() {
                super::skeleton::list_rows(ui, &palette, 8, 52.0, 36.0, false);
            }
            let list_top = ui.cursor().top();
            let pointer = ui
                .input(|input| input.pointer.interact_pos())
                .filter(|pos| ui.clip_rect().contains(*pos));
            let dragging_song = dragging_item(ui.ctx());
            let dragged_context = egui::DragAndDrop::payload::<DragContext>(ui.ctx());
            let drop_target = dragging_song
                .then_some(pointer)
                .flatten()
                .map(|pos| ((pos.y - list_top) / DEFAULT_ROW_HEIGHT).floor())
                .filter(|row| *row >= 0.0 && *row < entries.len() as f32)
                .map(|row| row as usize)
                .filter(|row| accepts_drop(&entries[*row], dragged_context.as_deref()));
            let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
            let reorder_slot = reordering.then_some(pointer).flatten().map(|pos| {
                (((pos.y - list_top) / DEFAULT_ROW_HEIGHT).round().max(0.0) as usize)
                    .min(entries.len())
            });
            super::widgets::virtual_rows(ui, entries.len(), DEFAULT_ROW_HEIGHT, |ui, index| {
                let entry = &entries[index];
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), DEFAULT_ROW_HEIGHT));
                let rect = Rect::from_center_size(row.center(), Vec2::splat(RAIL_ROW_BOX));
                let id = ui.id().with(("rail-row", &entry.uri));
                let response = ui
                    .interact(rect, id, Sense::click_and_drag())
                    .on_hover_text(&entry.name);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        ui.is_enabled(),
                        entry.name.clone(),
                    )
                });
                let drop_hover = drop_target == Some(index);
                if ui.is_rect_visible(rect) {
                    let active = entry.page == page;
                    let playing = context_playing
                        && entry_is_playing_context(entry, playing_context.as_deref());
                    let hover = crate::motion::progress(
                        ui.ctx(),
                        response.id.with("hover"),
                        response.hovered(),
                        crate::motion::tidal::HOVER,
                    );
                    let _ = super::plugin_dom::library_row(rect, active, playing);
                    let row_radius = native_nav_radius(12);
                    if drop_hover {
                        ui.painter().rect_filled(
                            rect,
                            row_radius,
                            palette.accent.gamma_multiply(0.18),
                        );
                        ui.painter().rect_stroke(
                            rect,
                            row_radius,
                            egui::Stroke::new(1.5, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    } else {
                        let (hover_fill, selected_fill) = row_fills(&palette);
                        let fill = if active {
                            selected_fill
                        } else if hover > 0.0 {
                            hover_fill.gamma_multiply(hover)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        super::plugin_dom::paint_library_row(ui, rect, row_radius, fill);
                    }
                    let cover = Rect::from_center_size(rect.center(), Vec2::splat(ROW_ART));
                    super::widgets::paint_thumbnail(
                        ui,
                        &palette,
                        entry.image.as_deref(),
                        cover,
                        2.0,
                        Icon::Music,
                        Some(app.backend.art()),
                    );
                    if playing {
                        ui.painter().rect_filled(
                            cover,
                            native_card_radius(2),
                            egui::Color32::from_black_alpha(150),
                        );
                        Icon::Volume2
                            .image(palette.on_cover(playing_name), 16.0)
                            .paint_at(
                                ui,
                                Rect::from_center_size(cover.center(), Vec2::splat(16.0)),
                            );
                    }
                }
                finish_entry_interaction(app, ui, &response, entry, false, custom_order, true);
            });
            if let Some(slot) = reorder_slot {
                let y = list_top + slot as f32 * DEFAULT_ROW_HEIGHT;
                ui.painter().hline(
                    ui.max_rect().x_range().shrink(6.0),
                    y,
                    egui::Stroke::new(2.0, palette.accent),
                );
                if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
                    && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
                {
                    drop_playlist_row(app, &entries, pinned_rows, slot, &drag.uri);
                }
            }
        });
}

fn collection_active(page: &Page) -> bool {
    matches!(
        page,
        Page::Albums
            | Page::Artists
            | Page::Playlists
            | Page::Mixes
            | Page::LikedSongs
            | Page::Videos
            | Page::Downloaded
            | Page::SaveForLater
            | Page::Purchases
    )
}

/// The sidebar while it narrows to the icon rail, widens back, or rests as
/// the rail. `collapse` is how far along it is, 0 (full) to 1 (rail).
fn collapsing(app: &mut App, ui: &mut egui::Ui, collapse: f32) -> Placed {
    let palette = app.palette;
    let native = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar);
    let top =
        theme::titlebar_inset(ui.ctx()) as i8 + super::linux_left_controls_inset(ui.ctx()) as i8;
    let full = app.settings.sidebar_width.max(super::SIDEBAR_MIN_WIDTH);
    let width = full + (RAIL_WIDTH - full) * collapse;
    let floating = floating(ui.ctx()).map(|f| f.fitted(ui.available_height()));
    let shift = slide(ui.ctx(), width);
    let margin = Margin {
        left: 0,
        right: 0,
        top,
        bottom: 8,
    };
    let shadow = floating.map(|_| ui.painter().add(egui::Shape::Noop));
    let glass_slot = if native.is_some() {
        None
    } else {
        glass(ui.ctx()).map(|_| ui.painter().add(egui::Shape::Noop))
    };
    let frame_fill = if let Some(nt) = &native {
        if nt.region.has_glass() || nt.region.has_fill {
            egui::Color32::TRANSPARENT
        } else {
            palette.window
        }
    } else if shift.is_some() {
        egui::Color32::TRANSPARENT
    } else {
        panel_fill(ui.ctx(), &palette)
    };
    let mut native_painted = false;
    let response = egui::Panel::left("sidebar-rail")
        .resizable(false)
        .exact_size(width)
        .show_separator_line(false)
        .frame(float(
            Frame::new().fill(frame_fill).inner_margin(margin),
            floating.as_ref(),
        ))
        .show(ui, |ui| {
            let full_box = ui.max_rect() + margin;
            ui.set_clip_rect(full_box.intersect(ui.clip_rect()));
            if let Some(nt) = &native {
                let corners = floating.map_or(CornerRadius::ZERO, |f| f.radius);
                native_painted = crate::native_theme::paint::paint_region(
                    ui,
                    full_box,
                    corners,
                    crate::native_theme::RegionKind::Sidebar,
                    &nt.region,
                    nt.edge,
                );
            }
            slid(ui, shift, &palette, floating.as_ref(), margin, |ui| {
                if collapse >= 0.5 {
                    rail(app, ui);
                } else {
                    contents(app, ui, None);
                }
            });
        });
    let edge = response.response.rect;
    ui.ctx()
        .data_mut(|d| d.insert_temp(edge_id(), shown(edge, shift)));
    super::plugin_dom::note(|f| {
        f.sidebar.rect = super::plugin_dom::rect(shown(edge, shift));
        f.sidebar.width = edge.width();
        f.sidebar.collapsed = collapse >= 0.5;
    });
    card_shadow(ui, shadow, edge, floating.as_ref(), shift);
    glass_backdrop(ui, glass_slot, edge, floating.as_ref(), shift);
    edge_line(ui, &palette, edge, floating.as_ref(), shift, native_painted);
    Placed {
        slot: edge.width(),
        visible: shown(edge, shift),
    }
}

/// Where the sidebar came out: the width of its slot and the part of it a
/// theme that slides it out of its place leaves showing.
#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub slot: f32,
    pub visible: Rect,
}

/// How far a theme the user applied slides the sidebar out to the left
/// (Lunallena's negative `left`, 0 under the pointer through its `:hover`
/// rule), eased over 0.4 s as it writes. `None` without such a theme:
/// nothing is laid out differently.
fn slide(ctx: &egui::Context, width: f32) -> Option<f32> {
    if crate::native_theme::is_active() {
        return None;
    }
    let layout = super::plugin_dom::theme_layout(ctx)?;
    let id = egui::Id::new("theme-sidebar-slide");
    // A strip stays out, or a sidebar narrower than the theme's shift (it is
    // written for TIDAL's 240) could never be found under the pointer.
    let target = layout.sidebar_shift.min((width - SLID_STRIP).max(0.0));
    let shift = ctx.animate_value_with_time(id, target, crate::motion::seconds(ctx, 0.4));
    (target > 0.0 || shift > 0.0).then_some(shift)
}

/// The sidebar's fill: the theme's, and over the page (see [`over_page`])
/// opaque where the theme asks for a backdrop blur that is not drawn, so
/// the page's text under the glass cannot be read. Where it is drawn
/// ([`glass`]) the fill is the theme's own, over the blurred page.
fn panel_fill(ctx: &egui::Context, palette: &theme::Palette) -> egui::Color32 {
    if let Some(nt) = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar) {
        return if nt.region.has_fill || nt.region.has_glass() {
            nt.region.fill
        } else {
            palette.window
        };
    }
    let key = crate::luna::dom_anchors::keys::SIDEBAR;
    let fill = super::plugin_dom::surface(key, palette.window);
    if let Some(look) = glass(ctx) {
        return look.fill_or(fill);
    }
    if !over_page(ctx) {
        return fill;
    }
    super::plugin_dom::frosted(key, fill, palette.window)
}

/// The sidebar's look when a theme lays it over the page or a see-through
/// wallpaper as glass whose backdrop filter is drawn.
fn glass(ctx: &egui::Context) -> Option<std::sync::Arc<super::plugin_dom::AnchorLook>> {
    let key = crate::luna::dom_anchors::keys::SIDEBAR;
    if !(over_page(ctx) || super::plugin_dom::page_see_through())
        || !super::plugin_dom::has_backdrop(key)
    {
        return None;
    }
    super::plugin_dom::anchor_look(key).filter(|l| l.backdrop.is_some())
}

/// The glass's backdrop filter in the slot reserved under the panel: the
/// box the card or the slid panel covers, in the window.
fn glass_backdrop(
    ui: &egui::Ui,
    slot: Option<egui::layers::ShapeIdx>,
    edge: Rect,
    floating: Option<&crate::ui::theme_layout::Floating>,
    shift: Option<f32>,
) {
    let Some(slot) = slot else {
        return;
    };
    let Some(backdrop) = glass(ui.ctx()).and_then(|l| l.backdrop.clone()) else {
        return;
    };
    let card = floating.map_or(edge, |f| edge - f.gaps);
    let card = card.translate(egui::vec2(-shift.unwrap_or(0.0), 0.0));
    let mut corners = floating.map_or(egui::CornerRadius::ZERO, |f| f.radius);
    // What lies past the window's edge is not there to blur.
    let window = ui.ctx().content_rect();
    let shown = card.intersect(window);
    if shown.left() > card.left() {
        corners.nw = 0;
        corners.sw = 0;
    }
    if let Some(shape) = super::backdrop::shape(shown, corners, &backdrop, ui.painter().opacity()) {
        ui.painter().set(slot, shape);
    }
}

/// Whether a theme lays the page under the sidebar (it is drawn over it).
fn over_page(ctx: &egui::Context) -> bool {
    if crate::native_theme::is_active() {
        return false;
    }
    super::plugin_dom::theme_layout(ctx).is_some_and(|l| l.main_reach > 0.0)
}

/// The part of the sidebar's slot `edge` the slid sidebar still covers.
fn shown(edge: Rect, shift: Option<f32>) -> Rect {
    match shift {
        Some(shift) => {
            let moved = edge.translate(egui::vec2(-shift, 0.0));
            Rect::from_min_max(
                egui::pos2(moved.left().max(edge.left()), moved.top()),
                moved.max,
            )
        }
        None => edge,
    }
}

/// The sidebar's box layers and `add`'s contents, moved left by `shift`
/// when a theme slides the sidebar out, the contents at the opacity the
/// theme gives them (`[class*=_sidebarWrapper_] > *`).
fn slid(
    ui: &mut egui::Ui,
    shift: Option<f32>,
    palette: &theme::Palette,
    floating: Option<&crate::ui::theme_layout::Floating>,
    margin: Margin,
    add: impl FnOnce(&mut egui::Ui),
) {
    let key = crate::luna::dom_anchors::keys::SIDEBAR;
    let corner = floating.map_or(egui::CornerRadius::ZERO, |f| f.radius);
    // Under drawn glass the filter's stand-ins are left out.
    let layers = |ui: &egui::Ui, rect: Rect| {
        let native = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar);
        if native.map_or_else(|| glass(ui.ctx()).is_some(), |nt| nt.filtered) {
            super::plugin_dom::paint_layers_over_backdrop(ui, key, rect, Some(corner));
        } else {
            super::plugin_dom::paint_host_layers(ui, key, rect);
        }
    };
    let full = ui.max_rect() + margin;
    let Some(shift) = shift else {
        layers(ui, full);
        // The card's inset `box-shadow` over its fill, under what it holds
        // (the cotton candy family's white glow round its sidebar).
        super::plugin_dom::paint_glow(ui, key, full, corner);
        add(ui);
        return;
    };
    let rect = ui.max_rect().translate(egui::vec2(-shift, 0.0));
    let full_moved = full.translate(egui::vec2(-shift, 0.0));
    let full_clip = ui
        .clip_rect()
        .union(full)
        .intersect(ui.ctx().content_rect())
        .intersect(shown(full, Some(shift)));
    let clip = ui.clip_rect().intersect(shown(ui.max_rect(), Some(shift)));
    let mut bg = ui.new_child(egui::UiBuilder::new().max_rect(full_moved));
    bg.set_clip_rect(full_clip);
    // The panel's own fill stays behind; the full card (including top and
    // bottom margin strips) moves with its contents.
    let fill = panel_fill(ui.ctx(), palette);
    bg.painter().rect_filled(full_moved, corner, fill);
    layers(&bg, full_moved);
    super::plugin_dom::paint_glow(&bg, key, full_moved, corner);
    let mut moved = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    moved.set_clip_rect(clip);
    let opacity = [
        crate::luna::dom_anchors::keys::SIDEBAR_NAV,
        crate::luna::dom_anchors::keys::SIDEBAR_CONTENT,
    ]
    .into_iter()
    .map(|key| super::plugin_dom::opacity(key).unwrap_or(1.0))
    .product::<f32>();
    let opacity = moved.ctx().animate_value_with_time(
        egui::Id::new("theme-sidebar-fade"),
        opacity,
        crate::motion::seconds(moved.ctx(), 0.3),
    );
    moved.multiply_opacity(opacity);
    if opacity < 0.05 {
        moved.disable();
    }
    add(&mut moved);
    // The slot keeps its width: a panel is as wide as what is laid out in
    // it, and the moved box is not, so it would narrow to its least width.
    ui.expand_to_include_rect(ui.max_rect());
}

/// The sidebar card a theme the user applied floats off the window's top
/// and bottom.
fn floating(ctx: &egui::Context) -> Option<crate::ui::theme_layout::Floating> {
    if let Some(nt) = crate::native_theme::active() {
        return nt.sidebar_floating();
    }
    super::plugin_dom::theme_layout(ctx).and_then(|l| l.sidebar)
}

/// The sidebar's frame, as a card when a theme floats it. Its shadow is
/// laid apart ([`card_shadow`]).
fn float(frame: Frame, floating: Option<&crate::ui::theme_layout::Floating>) -> Frame {
    match floating {
        Some(f) => frame.outer_margin(f.gaps).corner_radius(f.radius),
        None => frame,
    }
}

/// The floating card's outer shadow in `slot`, under the panel: outside the
/// card only, as a browser draws a `box-shadow`. egui's own frame shadow
/// also lies under the card's inside, which a see-through card shows (the
/// cotton candy family's 28 % pink card over its page was 14 % darker).
fn card_shadow(
    ui: &egui::Ui,
    slot: Option<egui::layers::ShapeIdx>,
    edge: Rect,
    floating: Option<&crate::ui::theme_layout::Floating>,
    shift: Option<f32>,
) {
    let (Some(slot), Some(f)) = (slot, floating) else {
        return;
    };
    let card = (edge - f.gaps).translate(egui::vec2(-shift.unwrap_or(0.0), 0.0));
    ui.painter().set(
        slot,
        super::plugin_dom::outer_shadow_shape(card, f.radius, f.shadow),
    );
}

/// TIDAL's 1-point divider along the sidebar's right edge. Floating sidebar
/// cards sit over the page background/gradient without opaque gap fills and
/// without a vertical divider.
fn edge_line(
    ui: &egui::Ui,
    palette: &theme::Palette,
    edge: Rect,
    floating: Option<&crate::ui::theme_layout::Floating>,
    shift: Option<f32>,
    native_painted: bool,
) {
    let card = floating.is_some();
    if let Some(nt) = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar) {
        if card {
            if !native_painted && let Some(f) = floating {
                nt.edge.paint(ui.painter(), edge - f.gaps, f.radius);
            }
            return;
        }
        if edge.width() <= 0.0 {
            return;
        }
        // A plugin's own border takes the divider's place.
        let bordered = [
            crate::luna::dom_anchors::keys::SIDEBAR,
            crate::luna::dom_anchors::keys::SIDEBAR_NAV,
        ]
        .into_iter()
        .any(super::plugin_dom::has_border_layer);
        if bordered || (native_painted && nt.edge.is_said()) {
            return;
        }
        let divider_stroke = nt.edge.stroke(egui::Stroke::new(1.0, palette.hairline()));
        ui.painter().vline(
            edge.right() - divider_stroke.width * 0.5,
            edge.y_range(),
            divider_stroke,
        );
        return;
    }
    if card {
        // A floating card over the page has no opaque gap fill and no divider.
        return;
    }
    let edge = shown(edge, shift);
    if edge.width() <= 0.0 {
        return;
    }
    // The divider is the navigation's own edge, inside the wrapper: a
    // theme's right border on the wrapper (Abyss Neptune's `[data-test=
    // "main-layout-sidebar-wrapper"] { border-right: 1px solid }`, the
    // box keeping its 240) narrows the navigation by its width, so TIDAL
    // draws its divider that much further left, beside the border.
    let sidebar_look = super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::SIDEBAR);
    let border = sidebar_look
        .as_ref()
        .and_then(|l| l.sides)
        .map_or(0.0, |(widths, _)| widths[1].max(0.0));
    // The navigation's own borders (single-side or multi-side solid/styled)
    // paint natively and replace the default 1 px divider.
    let mut nav_border_painted = false;
    if let Some(look) = super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::SIDEBAR_NAV)
        && look.glow.is_none()
    {
        let nav_rect = Rect::from_min_max(edge.min, pos2(edge.right() - border, edge.bottom()));
        if let Some(styled) = look.sides_styled.filter(|s| s.has_visible_side()) {
            super::plugin_dom::claim_border_of(crate::luna::dom_anchors::keys::SIDEBAR_NAV);
            super::plugin_dom::paint_sides_styled(
                ui.painter(),
                nav_rect,
                CornerRadius::ZERO,
                &styled,
            );
            nav_border_painted = true;
        } else if let Some((widths, color)) = look.sides
            && widths.iter().any(|w| *w > 0.0)
        {
            super::plugin_dom::claim_border_of(crate::luna::dom_anchors::keys::SIDEBAR_NAV);
            super::plugin_dom::paint_sides(ui.painter(), nav_rect, widths, color);
            nav_border_painted = true;
        }
    }
    let themed_border_override = nav_border_painted
        || (super::plugin_dom::on()
            && (super::plugin_dom::has_border_layer(crate::luna::dom_anchors::keys::SIDEBAR_NAV)
                || super::plugin_dom::border_image(crate::luna::dom_anchors::keys::SIDEBAR_NAV)
                    .is_some()
                || super::plugin_dom::border_image(crate::luna::dom_anchors::keys::SIDEBAR)
                    .is_some()
                || sidebar_look.as_ref().is_some_and(|l| match l.sides {
                    Some((w, _)) => w[0] > 0.0 || w[2] > 0.0 || w[3] > 0.0,
                    None => {
                        super::plugin_dom::has_border_layer(crate::luna::dom_anchors::keys::SIDEBAR)
                    }
                })));
    if !themed_border_override {
        ui.painter().vline(
            edge.right() - border - 0.5,
            edge.y_range(),
            egui::Stroke::new(1.0, divider(palette)),
        );
    }
}

/// The divider's colour: under a theme TIDAL's own
/// ([`super::plugin_dom::sidebar_divider`]), which the theme's palette does
/// not reach (Solo v2's grey outline was drawn for it); else the palette's
/// hairline.
pub(crate) fn divider(palette: &theme::Palette) -> egui::Color32 {
    if palette.themed {
        super::plugin_dom::sidebar_divider().unwrap_or_else(|| palette.hairline())
    } else {
        palette.hairline()
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    place(app, ui);
}

/// Where the sidebar stands this frame, for [`run_on_under`].
fn edge_id() -> egui::Id {
    egui::Id::new("sidebar-edge")
}

/// The sidebar's colour down the strip `under` of the window, under a bar
/// that shows what lies under it: TIDAL's sidebar runs on to the window's
/// bottom, its rows end above the bar.
pub fn run_on_under(ui: &egui::Ui, palette: &theme::Palette, under: Rect) {
    let Some(edge) = ui.ctx().data(|d| d.get_temp::<Rect>(edge_id())) else {
        return;
    };
    let strip = Rect::from_x_y_ranges(edge.x_range(), under.y_range());
    if let Some(nt) = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar) {
        if floating(ui.ctx()).is_some() {
            return;
        }
        let painted = crate::native_theme::paint::paint_region(
            ui,
            strip,
            CornerRadius::ZERO,
            crate::native_theme::RegionKind::Sidebar,
            &nt.region,
            nt.edge,
        );
        if !painted {
            ui.painter()
                .rect_filled(strip, 0.0, panel_fill(ui.ctx(), palette));
        }
        return;
    }
    ui.painter()
        .rect_filled(strip, 0.0, panel_fill(ui.ctx(), palette));
}

pub(super) fn place(app: &mut App, ui: &mut egui::Ui) -> Placed {
    if crate::native_theme::is_active() {
        let sidebar = crate::native_theme::RegionKind::Sidebar;
        return super::on_region::show(app, ui, sidebar, place_panel);
    }
    // Under a theme the sidebar's words are TIDAL's own colours (white on
    // its dark panel unless the theme's root tokens say otherwise), not the
    // page's.
    let page_palette = app.palette;
    app.palette =
        super::plugin_dom::tidal_panel_text(page_palette, super::plugin_dom::SidePanel::Sidebar);
    let placed = place_panel(app, ui);
    app.palette = page_palette;
    placed
}

fn place_panel(app: &mut App, ui: &mut egui::Ui) -> Placed {
    // Collapsing leaves TIDAL's icon rail, not nothing.
    let collapse = crate::motion::progress(
        ui.ctx(),
        egui::Id::new("sidebar-collapse"),
        !app.settings.sidebar_visible,
        crate::motion::tidal::SIDEBAR,
    );
    if collapse > 0.0 {
        return collapsing(app, ui, collapse);
    }
    let palette = app.palette;
    let native = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Sidebar);
    let expanded_art = has_expanded_art(app);
    let floating_art = app.settings.sidebar_grid && expanded_art;
    // The traffic lights float over the top-left of the sidebar now, so the
    // first nav row has to start below them.
    // A theme's top padding on TIDAL's sidebar boxes keeps the rows that
    // much further down in the box.
    let padded = if native.is_some() {
        0.0
    } else {
        super::plugin_dom::theme_layout(ui.ctx())
            .map_or(0.0, |l| l.flow.sidebar)
            .round()
    };
    let top =
        (theme::titlebar_inset(ui.ctx()) + super::linux_left_controls_inset(ui.ctx()) + padded)
            .clamp(0.0, 127.0) as i8;
    let beside = super::docked_beside_page(app);
    let fit = super::yielding_panel(
        ui.ctx(),
        "sidebar",
        super::SIDEBAR_MIN_WIDTH..=600.0,
        app.settings.sidebar_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()) - beside,
    );
    let floating = floating(ui.ctx()).map(|f| f.fitted(ui.available_height()));
    let margin = Margin {
        left: 0,
        right: 0,
        top,
        bottom: if expanded_art { 0 } else { 8 },
    };
    let shift = slide(
        ui.ctx(),
        app.settings.sidebar_width.max(super::SIDEBAR_MIN_WIDTH),
    );
    let shadow = floating.map(|_| ui.painter().add(egui::Shape::Noop));
    let glass_slot = if native.is_some() {
        None
    } else {
        glass(ui.ctx()).map(|_| ui.painter().add(egui::Shape::Noop))
    };
    let frame_fill = if let Some(nt) = &native {
        if nt.region.has_glass() || nt.region.has_fill {
            egui::Color32::TRANSPARENT
        } else {
            palette.window
        }
    } else if shift.is_some() {
        egui::Color32::TRANSPARENT
    } else {
        panel_fill(ui.ctx(), &palette)
    };
    let panel = egui::Panel::left("sidebar")
        .resizable(true)
        .default_size(app.settings.sidebar_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(float(
            Frame::new().fill(frame_fill).inner_margin(margin),
            floating.as_ref(),
        ));
    let mut native_painted = false;
    let response = panel.show(ui, |ui| {
        if let Some(nt) = &native {
            let full = ui.max_rect() + margin;
            let corners = floating.map_or(CornerRadius::ZERO, |f| f.radius);
            native_painted = crate::native_theme::paint::paint_region(
                ui,
                full,
                corners,
                crate::native_theme::RegionKind::Sidebar,
                &nt.region,
                nt.edge,
            );
        }
        slid(ui, shift, &palette, floating.as_ref(), margin, |ui| {
            let art_rect = expanded_art.then(|| expanded_art_rect(ui));
            if let Some(rect) = art_rect.filter(|_| !floating_art) {
                reserve_expanded_art(ui, rect);
            }
            let clip = ui.clip_rect();
            if let Some(rect) = art_rect.filter(|_| floating_art)
                && panel_fill(ui.ctx(), &app.palette).a() < 255
            {
                // Nothing can hide the grid behind a see-through sidebar, so
                // it stops at the cover's foot.
                ui.set_clip_rect(clip.intersect(Rect::everything_above(rect.bottom())));
            }
            contents(app, ui, art_rect.filter(|_| floating_art));
            ui.set_clip_rect(clip);
            if let Some(rect) = art_rect {
                if floating_art {
                    paint_grid_art_mask(app, ui, rect);
                }
                paint_expanded_art(app, ui, rect);
            }
        });
    });
    // TIDAL's 1-point divider along the sidebar's right edge.
    let edge = response.response.rect;
    ui.ctx()
        .data_mut(|d| d.insert_temp(edge_id(), shown(edge, shift)));
    super::plugin_dom::note(|f| {
        f.sidebar.rect = super::plugin_dom::rect(shown(edge, shift));
        f.sidebar.width = edge.width();
        f.sidebar.collapsed = false;
    });
    card_shadow(ui, shadow, edge, floating.as_ref(), shift);
    glass_backdrop(ui, glass_slot, edge, floating.as_ref(), shift);
    edge_line(ui, &palette, edge, floating.as_ref(), shift, native_painted);
    let width = edge.width();
    if (width - app.settings.sidebar_width).abs() > 1.0
        && super::panel_width_chosen(ui.ctx(), "sidebar", &fit)
    {
        app.settings.sidebar_width = width;
        app.actions.push(Action::SettingsChanged);
    }
    Placed {
        slot: width,
        visible: shown(edge, shift),
    }
}

fn expanded_art_rect(ui: &egui::Ui) -> Rect {
    let side = expanded_art_side(ui);
    Rect::from_min_size(
        pos2(
            ui.max_rect().left(),
            ui.max_rect().bottom() - EXPANDED_ART_GAP - side,
        ),
        Vec2::splat(side),
    )
}

fn reserve_expanded_art(ui: &mut egui::Ui, rect: Rect) {
    egui::Panel::bottom("sidebar-art-space")
        .exact_size(rect.height() + EXPANDED_ART_GAP)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new())
        .show(ui, |_| {});
}

/// In grid mode content continues behind the shared fixed artwork.
fn paint_grid_art_mask(app: &App, ui: &egui::Ui, rect: Rect) {
    let fill = panel_fill(ui.ctx(), &app.palette);
    // A see-through fill painted again shows as a darker strip.
    if fill.a() < 255 {
        return;
    }
    let bottom_fade_rect = Rect::from_min_max(
        pos2(ui.max_rect().left(), rect.bottom() - 64.0),
        pos2(ui.max_rect().right(), rect.bottom()),
    );
    super::widgets::paint_vertical_gradient(ui, bottom_fade_rect, egui::Color32::TRANSPARENT, fill);
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(ui.max_rect().left(), rect.bottom()),
            ui.max_rect().right_bottom(),
        ),
        0.0,
        fill,
    );
}

fn has_expanded_art(app: &App) -> bool {
    app.settings.art_expanded
        && app
            .now_playing()
            .is_some_and(|now| now.art_url.is_some() || now.art_small.is_some())
}

fn expanded_art_side(ui: &egui::Ui) -> f32 {
    ui.max_rect()
        .width()
        .min(ui.max_rect().height() * 0.45)
        .max(80.0)
}

fn paint_expanded_art(app: &mut App, ui: &mut egui::Ui, rect: Rect) {
    let Some(now) = app.now_playing() else {
        return;
    };
    // The playing song's cover as TIDAL's player shows it: the picture a
    // plugin gave the bar's cover (`img` in `[data-test=current-media-
    // imagery]`; uwu-ifier, AltPlay) is this one too.
    let Some(url) = super::plugin_dom::picture(|| crate::luna::dom_anchors::keys::COVER_IMG)
        .or_else(|| now.art_url.clone())
        .or_else(|| now.art_small.clone())
    else {
        return;
    };
    let album_id = now.album_id.clone();
    let palette = app.palette;
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 0],
            blur: 28,
            spread: 0,
            color: egui::Color32::from_black_alpha(if palette.dark { 120 } else { 40 }),
        }
        .as_shape(rect, egui::CornerRadius::same(8)),
    );
    super::widgets::playing_cover(
        ui,
        &palette,
        app.backend.art(),
        "sidebar-art",
        Some(&url),
        rect,
        8.0,
        None,
    );
    let art = ui.interact(rect, egui::Id::new("sidebar-art"), Sense::click());
    let chevron_rect = Rect::from_center_size(
        pos2(rect.right() - 16.0, rect.top() + 16.0),
        Vec2::splat(20.0),
    );
    let over_chevron = ui.rect_contains_pointer(chevron_rect);
    if art.hovered() || over_chevron {
        let chevron = ui.interact(
            chevron_rect,
            egui::Id::new("sidebar-art-collapse"),
            Sense::click(),
        );
        ui.painter().circle_filled(
            chevron_rect.center(),
            10.0,
            palette.panel.gamma_multiply(0.9),
        );
        Icon::ChevronDown.image(palette.text, 14.0).paint_at(
            ui,
            Rect::from_center_size(chevron_rect.center(), Vec2::splat(14.0)),
        );
        if chevron.clicked() {
            app.settings.art_expanded = false;
            app.actions.push(Action::SettingsChanged);
        }
    }
    if art.clicked() && !over_chevron {
        if let Some(id) = album_id {
            app.actions.push(Action::Open(Page::Album(id)));
        } else {
            app.actions.push(Action::ToggleNowPlaying);
        }
    }
}

/// Project the playlist shelf without changing its saved order or pins.
/// Ownership filtering is flat, like text search, so matching playlists in
/// collapsed folders remain reachable. Liked Songs belongs to the account.
fn playlist_rows(app: &App, sort: LibrarySort, needle: &str, entries: &mut Vec<Entry>) {
    let liked = liked_entry(app);
    if needle.is_empty() || liked.name.to_lowercase().contains(needle) {
        entries.push(liked);
    }
    let user_id = app.user_id().filter(|id| !id.is_empty());
    let _ = sort;
    if let Some(playlists) = app.library.playlists.get() {
        for (index, playlist) in playlists.iter().enumerate() {
            if app.settings.library_by_you && !user_id.is_some_and(|id| playlist.owned_by(id)) {
                continue;
            }
            if !needle.is_empty() && !playlist.name.to_lowercase().contains(needle) {
                continue;
            }
            let mut entry = playlist_entry(
                app.locale,
                playlist,
                index,
                user_id.unwrap_or(""),
                app.can_edit_playlist(playlist),
                0,
                EntryArt::of(app),
            );
            // The creator's name, or nothing while it is looked up: never
            // their id.
            let creator = app
                .creator_peek(playlist)
                .subtitle(&gettext(app.locale, "Playlist"));
            if !entry.owned {
                entry.subtitle = creator.clone();
            }
            entry.grid_subtitle = creator;
            entries.push(entry);
        }
    }
}

/// Memoized sidebar entry list so steady-state frames avoid rebuilding and
/// cloning `Entry` strings for every playlist, album, artist, or mix.
struct CachedSidebarEntries {
    filter: Filter,
    sort: LibrarySort,
    locale: Locale,
    grid: bool,
    rail: bool,
    by_you: bool,
    art_row: u32,
    art_grid: u32,
    user_names_revision: u64,
    liked_total: Option<u32>,
    data_hash: u64,
    filter_text: String,
    user_id: String,
    entries: std::sync::Arc<Vec<Entry>>,
    pinned_rows: usize,
}

fn shelf_data_hash(app: &App, filter: Filter, sort: LibrarySort, grid: bool, rail: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.settings.pinned_contexts.hash(&mut h);
    app.settings.liked_songs_pinned.hash(&mut h);
    if sort == LibrarySort::Local {
        app.settings.sidebar_order.hash(&mut h);
    }
    if sort == LibrarySort::RecentlyPlayed {
        app.recent_contexts.hash(&mut h);
    }
    if filter == Filter::Playlists && !grid && !rail {
        app.settings.collapsed_folders.hash(&mut h);
    }
    match filter {
        Filter::Playlists => {
            app.library.playlists_generation.hash(&mut h);
            if let Some(playlists) = app.library.playlists.get() {
                playlists.len().hash(&mut h);
                for p in playlists {
                    p.id.hash(&mut h);
                    p.name.hash(&mut h);
                    p.uri.hash(&mut h);
                    p.owner_name().hash(&mut h);
                    p.items_count
                        .as_ref()
                        .or(p.tracks.as_ref())
                        .map(|c| c.total)
                        .hash(&mut h);
                    p.images.first().map(|img| img.url.as_str()).hash(&mut h);
                }
            }
            if !grid && !rail {
                app.library.folders.len().hash(&mut h);
                for f in &app.library.folders {
                    f.id.hash(&mut h);
                    f.parent_id.hash(&mut h);
                    f.name.hash(&mut h);
                    f.playlist_ids.hash(&mut h);
                }
            }
        }
        Filter::Albums => {
            app.library.albums.revision.hash(&mut h);
            app.library.albums.items.len().hash(&mut h);
        }
        Filter::Artists => {
            app.library.artists.revision.hash(&mut h);
            app.library.artists.after.hash(&mut h);
            let artists = &app.library.artists.items;
            artists.len().hash(&mut h);
            (artists.as_ptr() as usize).hash(&mut h);
            let hash_artist =
                |artist: &crate::api::models::Artist,
                 h: &mut std::collections::hash_map::DefaultHasher| {
                    artist.id.hash(h);
                    artist.name.hash(h);
                    artist.images.first().map(|img| img.url.as_str()).hash(h);
                };
            if artists.len() <= 8 {
                for artist in artists {
                    hash_artist(artist, &mut h);
                }
            } else {
                hash_artist(&artists[0], &mut h);
                hash_artist(&artists[artists.len() - 1], &mut h);
            }
        }
        Filter::Mixes => {
            app.library.mixes.revision.hash(&mut h);
            app.library.mixes.items.len().hash(&mut h);
        }
    }
    h.finish()
}

fn cached_entries(
    app: &App,
    filter: Filter,
    sort: LibrarySort,
    raw_filter: &str,
    grid: bool,
    rail: bool,
) -> (std::sync::Arc<Vec<Entry>>, usize) {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<CachedSidebarEntries>> =
            const { std::cell::RefCell::new(None) };
    }
    let filter_trimmed = raw_filter.trim();
    let art = EntryArt::of(app);
    let user_id = app.user_id().unwrap_or("");
    let liked_total = app.library.liked.total;
    let by_you = app.settings.library_by_you;
    let data_hash = shelf_data_hash(app, filter, sort, grid, rail);

    let hit = CACHE.with(|cell| {
        let guard = cell.borrow();
        let c = guard.as_ref()?;
        if c.filter == filter
            && c.sort == sort
            && c.locale == app.locale
            && c.grid == grid
            && c.rail == rail
            && c.by_you == by_you
            && c.art_row == art.row
            && c.art_grid == art.grid
            && c.user_names_revision == app.user_names_revision
            && c.liked_total == liked_total
            && c.data_hash == data_hash
            && c.filter_text == filter_trimmed
            && c.user_id == user_id
        {
            Some((std::sync::Arc::clone(&c.entries), c.pinned_rows))
        } else {
            None
        }
    });
    if let Some(hit) = hit {
        return hit;
    }

    let needle = filter_trimmed.to_lowercase();
    let locale = app.locale;
    let mut entries: Vec<Entry> = Vec::new();
    match filter {
        Filter::Playlists => {
            playlist_rows(app, sort, &needle, &mut entries);
        }
        Filter::Albums => {
            for saved in &app.library.albums.items {
                let album = &saved.album;
                if !needle.is_empty()
                    && !album.name.to_lowercase().contains(&needle)
                    && !album
                        .artists
                        .iter()
                        .any(|a| a.name.to_lowercase().contains(&needle))
                {
                    continue;
                }
                let artists = crate::api::models::join_names(
                    album.artists.iter().map(|artist| artist.name.as_str()),
                );
                entries.push(Entry {
                    image: pick_image(&album.images, art.row).map(str::to_string),
                    grid_image: pick_image(&album.images, art.grid).map(str::to_string),
                    name: album.name.clone(),
                    subtitle: format!("{} • {artists}", app.album_kind_label(album)),
                    grid_subtitle: artists,
                    page: Page::Album(album.id.clone()),
                    uri: album.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: saved_time(saved.added_at.as_deref()),
                });
            }
        }
        Filter::Artists => {
            for artist in &app.library.artists.items {
                if !needle.is_empty() && !artist.name.to_lowercase().contains(&needle) {
                    continue;
                }
                entries.push(Entry {
                    image: pick_image(&artist.images, art.row).map(str::to_string),
                    grid_image: pick_image(&artist.images, art.grid).map(str::to_string),
                    name: artist.name.clone(),
                    subtitle: gettext(locale, "Artist").into_owned(),
                    grid_subtitle: String::new(),
                    page: Page::Artist(artist.id.clone()),
                    uri: artist.uri.clone(),
                    round: true,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: None,
                });
            }
        }
        Filter::Mixes => {
            for mix in &app.library.mixes.items {
                if !needle.is_empty() && !mix.name.to_lowercase().contains(&needle) {
                    continue;
                }
                let subtitle = mix.subtitle.clone().unwrap_or_default();
                entries.push(Entry {
                    image: pick_image(&mix.images, art.row).map(str::to_string),
                    grid_image: pick_image(&mix.images, art.grid).map(str::to_string),
                    name: mix.name.clone(),
                    subtitle: subtitle.clone(),
                    grid_subtitle: subtitle,
                    page: Page::Mix(mix.id.clone()),
                    uri: mix.uri.clone(),
                    round: false,
                    liked: false,
                    owned: false,
                    editable: false,
                    playlist_index: None,
                    folder: None,
                    depth: 0,
                    added_at: None,
                });
            }
        }
    }
    order_entries(app, filter, sort, &mut entries);
    // TIDAL lists Liked Songs under My Collection > Tracks, not here.
    if rail {
        entries.retain(|entry| !entry.liked && entry.folder.is_none());
    } else {
        entries.retain(|entry| !entry.liked);
    }
    let pins = app.settings.library_pins();
    let pinned_rows = entries
        .iter()
        .take_while(|entry| pins.iter().any(|key| key == entry.ordering_key()))
        .count();
    if !rail && filter == Filter::Playlists && needle.is_empty() && !grid {
        group_folders(app, &mut entries, pinned_rows);
    }
    let arc = std::sync::Arc::new(entries);
    CACHE.with(|cell| {
        *cell.borrow_mut() = Some(CachedSidebarEntries {
            filter,
            sort,
            locale,
            grid,
            rail,
            by_you,
            art_row: art.row,
            art_grid: art.grid,
            user_names_revision: app.user_names_revision,
            liked_total,
            data_hash,
            filter_text: filter_trimmed.to_string(),
            user_id: user_id.to_string(),
            entries: std::sync::Arc::clone(&arc),
            pinned_rows,
        });
    });
    (arc, pinned_rows)
}

/// The artwork widths a row and a grid card ask for on this display.
#[derive(Clone, Copy)]
struct EntryArt {
    row: u32,
    grid: u32,
}

impl EntryArt {
    fn of(app: &App) -> Self {
        Self {
            row: app.art_px(ROW_ART),
            grid: app.art_px(super::widgets::CARD_ART),
        }
    }
}

fn playlist_entry(
    locale: Locale,
    playlist: &crate::api::models::Playlist,
    index: usize,
    user_id: &str,
    editable: bool,
    depth: u8,
    art: EntryArt,
) -> Entry {
    Entry {
        image: pick_image(&playlist.images, art.row).map(str::to_string),
        grid_image: pick_image(&playlist.images, art.grid).map(str::to_string),
        name: playlist.name.clone(),
        // Translators: {owner} is the name of the playlist's owner.
        // TIDAL: the account's own playlists show their size, others
        // their creator.
        subtitle: if playlist.owned_by(user_id) {
            let count = playlist
                .items_count
                .as_ref()
                .or(playlist.tracks.as_ref())
                .map_or(0, |count| count.total);
            crate::i18n::ngettext(
                locale,
                // Translators: Keep {count} exactly as written. A playlist's size in the sidebar.
                "{count} item",
                "{count} items",
                count,
            )
            .replace("{count}", &count.to_string())
        } else {
            playlist.owner_name().to_string()
        },
        grid_subtitle: playlist.owner_name().to_string(),
        page: Page::Playlist(playlist.id.clone()),
        uri: playlist.uri.clone(),
        round: false,
        liked: false,
        owned: playlist.owned_by(user_id),
        editable,
        playlist_index: Some(index),
        folder: None,
        depth,
        added_at: None,
    }
}

/// A navigation row's label as a plugin left it in the row's words (TIDAL
/// 2.46.0's `span._title_` in `a[data-test=sidebar-music]`, which a
/// translation plugin rewrites), or over the whole row, else `native`.
/// Costs nothing while Luna is off.
fn nav_label<'a>(test: &str, native: std::borrow::Cow<'a, str>) -> std::borrow::Cow<'a, str> {
    if !super::plugin_dom::on() {
        return native;
    }
    let written = [
        crate::luna::dom_anchors::keys::sidebar_item_label(test),
        crate::luna::dom_anchors::keys::sidebar_item(test),
    ]
    .iter()
    .find_map(|key| match super::plugin_dom::text(key, &native) {
        std::borrow::Cow::Owned(text) => Some(text),
        std::borrow::Cow::Borrowed(_) => None,
    });
    written.map_or(native, std::borrow::Cow::Owned)
}

/// TIDAL's Feed row (a bell) with its counter: how many Feed activities
/// the account has not seen, which `App::poll_feed_badge` keeps (TIDAL
/// 2.46.0's `feed.unseenFeedItemsCount`). At 0 there is no counter.
fn feed_row(app: &mut App, ui: &mut egui::Ui, palette: &Palette, page: &Page, rail: bool) {
    let label = gettext(app.locale, "Feed");
    let response = if rail {
        rail_button(
            ui,
            palette,
            "sidebar-feed",
            Icon::Bell,
            label.as_ref(),
            *page == Page::Feed,
        )
    } else {
        let shown = nav_label("sidebar-feed", label);
        nav_row(
            ui,
            palette,
            "sidebar-feed",
            Icon::Bell,
            &shown,
            *page == Page::Feed,
            false,
        )
    };
    let count = app.feed_unseen();
    if count > 0 {
        if rail {
            feed_dot(ui, response.rect);
        } else {
            // The row's pill, as `nav_row` lays it out.
            let row = response.rect.shrink2(vec2(16.0, 0.0));
            feed_counter(ui, row, count);
        }
    }
    if response.clicked() {
        app.actions.push(Action::Open(Page::Feed));
    }
}

/// TIDAL's `--market-core-critical-fill-color`, the counter's fill
/// (measured on TIDAL 2.46.0: rgb(204, 0, 35)).
const FEED_COUNTER_FILL: egui::Color32 = egui::Color32::from_rgb(204, 0, 35);

/// The counter on the Feed row's pill `row`, as TIDAL 2.46.0 draws
/// `span._badgeCounter_bd84d2f`: an 18-point pill (at least 18 wide, 4 of
/// padding either side of the number) 8 in from the row's right end and
/// centred on it, the number white in 12-point regular on TIDAL's critical
/// red. A theme's look for the span and words a plugin writes over it are
/// drawn; a plugin that hides it (or the row) hides it.
fn feed_counter(ui: &mut egui::Ui, row: Rect, count: u32) {
    use crate::luna::dom_anchors::keys;
    let row_shown = super::plugin_dom::shown(&keys::sidebar_item("sidebar-feed"));
    if row.height() <= 0.0 || row_shown != super::plugin_dom::Shown::Drawn {
        return;
    }
    let native = count.to_string();
    let text = super::plugin_dom::text(keys::FEED_COUNTER, &native).into_owned();
    let font = theme::regular(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text, font, egui::Color32::WHITE);
    let width = (galley.size().x + 8.0).max(18.0);
    let rect = Rect::from_min_size(
        pos2(row.right() - 8.0 - width, row.center().y - 9.0),
        vec2(width, 18.0),
    );
    super::plugin_dom::note(|f| {
        f.sidebar.feed_counter = Some(crate::luna::dom_anchors::FeedCounter {
            text: native,
            rect: super::plugin_dom::rect(rect),
        });
    });
    if super::plugin_dom::shown(keys::FEED_COUNTER) != super::plugin_dom::Shown::Drawn
        || !ui.is_rect_visible(rect)
    {
        return;
    }
    let look = super::plugin_dom::paint_part(
        ui,
        keys::FEED_COUNTER,
        rect,
        CornerRadius::same(9),
        FEED_COUNTER_FILL,
    );
    let ink =
        super::plugin_dom::look_text(keys::FEED_COUNTER, look.as_deref(), egui::Color32::WHITE);
    let at = rect.center() - galley.size() / 2.0;
    ui.painter()
        .galley_with_override_text_color(at, galley, ink);
}

/// The counter in the narrowed sidebar (TIDAL's `_collapsed_f4061d3`): a
/// 6-point dot with no number, 9 in from the button's top and right.
fn feed_dot(ui: &mut egui::Ui, button: Rect) {
    let dot = Rect::from_min_size(
        pos2(button.right() - 9.0 - 6.0, button.top() + 9.0),
        Vec2::splat(6.0),
    );
    if ui.is_rect_visible(dot) {
        ui.painter()
            .circle_filled(dot.center(), 3.0, FEED_COUNTER_FILL);
    }
}

/// TIDAL 2.49.0's Studio row with the signed-in user's 24 px circular avatar.
/// Never hidden by `hide_uploads_tab` (Uploads now lives inside Studio).
fn studio_row(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    page: &Page,
    rail: bool,
) -> Rect {
    let test = "sidebar-studio";
    let key = crate::luna::dom_anchors::keys::sidebar_item(test);
    let shown = super::plugin_dom::shown(&key);
    if shown == super::plugin_dom::Shown::Gone {
        super::plugin_dom::nav_row_drawn(test, None);
        return ui
            .allocate_exact_size(vec2(ui.available_width(), 0.0), Sense::hover())
            .0;
    }
    let active = matches!(
        page,
        Page::Studio | Page::Insights | Page::Uploads | Page::UploadFolder(_)
    );
    let label = nav_label(test, std::borrow::Cow::Borrowed("Studio"));
    let avatar_url = app
        .studio
        .home
        .get()
        .and_then(|home| home.avatar_url.clone())
        .filter(|url| !url.is_empty())
        .or_else(|| {
            app.user
                .as_ref()
                .and_then(|user| pick_image(&user.images, app.art_px(24.0)).map(str::to_string))
        });
    if rail {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let rect = Rect::from_center_size(row.center(), vec2(RAIL_BUTTON_WIDTH, 40.0));
        ui.add_space(super::theme_boxes::entry_gap());
        super::plugin_dom::nav_row_drawn(test, Some(rect));
        let id = ui.id().with("rail-button-studio");
        if shown != super::plugin_dom::Shown::Drawn {
            let _ = ui.interact(rect, id, Sense::hover());
            return rect;
        }
        let response = ui.interact(rect, id, Sense::click());
        if ui.is_rect_visible(rect) {
            Pill::of(ui, palette, &response, active).paint(ui, &key, rect);
            let avatar_rect = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
            super::widgets::paint_cover(
                ui,
                palette,
                avatar_url.as_deref(),
                avatar_rect,
                12.0,
                Icon::User,
                Some(app.backend.art()),
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                ui.is_enabled(),
                active,
                label.as_ref(),
            )
        });
        theme::focus_ring(ui, &response);
        if response.on_hover_text(label.as_ref()).clicked() {
            app.actions.push(Action::Open(Page::Studio));
        }
        return rect;
    }

    let [above, _, below, _] = super::plugin_dom::margins(&key);
    if let Some(above) = above {
        ui.add_space(above);
    }
    let size = vec2(ui.available_width(), 40.0);
    let (row, response) = if shown == super::plugin_dom::Shown::Drawn {
        ui.allocate_exact_size(size, Sense::click())
    } else {
        ui.add_enabled_ui(false, |ui| ui.allocate_exact_size(size, Sense::hover()))
            .inner
    };
    ui.add_space(below.unwrap_or_else(super::theme_boxes::entry_gap));
    let rect = Rect::from_min_max(
        pos2(row.left() + 16.0, row.top()),
        pos2(row.right() - 16.0, row.bottom()),
    );
    super::plugin_dom::nav_row_drawn(test, Some(rect));
    if shown != super::plugin_dom::Shown::Drawn {
        return row;
    }
    let active = active && !super::plugin_dom::class_removed(&key, "_selected_");
    if ui.is_rect_visible(rect) {
        let pill = Pill::of(ui, palette, &response, active);
        super::plugin_dom::scaled(ui, &key, rect, |ui| {
            let color = pill.paint(ui, &key, rect);
            let avatar_rect = Rect::from_center_size(
                pos2(rect.left() + 20.0, rect.center().y),
                Vec2::splat(24.0),
            );
            super::widgets::paint_cover(
                ui,
                palette,
                avatar_url.as_deref(),
                avatar_rect,
                12.0,
                Icon::User,
                Some(app.backend.art()),
            );
            let label_key = crate::luna::dom_anchors::keys::sidebar_item_label(test);
            let words = super::plugin_dom::look_text(
                &label_key,
                super::plugin_dom::anchor_look(&label_key).as_deref(),
                color,
            );
            if super::plugin_dom::shown(&label_key) == super::plugin_dom::Shown::Drawn {
                ui.painter().text(
                    pos2(rect.left() + 40.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label.as_ref(),
                    theme::semibold(14.0),
                    words,
                );
            }
        });
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            active,
            label.as_ref(),
        )
    });
    theme::focus_ring(ui, &response);
    if response.clicked() {
        app.actions.push(Action::Open(Page::Studio));
    }
    row
}

/// The box of a navigation entry and the colour of its words, on its way
/// between rest, the pointer over it and its page being open (TIDAL's
/// `background-color .2s, color .2s`).
struct Pill {
    fill: egui::Color32,
    ink: egui::Color32,
    /// The native theme's own box.
    own: Option<super::theme_boxes::Entry>,
}

impl Pill {
    fn of(ui: &egui::Ui, palette: &Palette, response: &egui::Response, open: bool) -> Self {
        let towards = |name: &str, on: bool| {
            let id = response.id.with(name);
            crate::motion::progress(ui.ctx(), id, on, crate::motion::tidal::HOVER)
        };
        let hover = towards("hover", response.hovered());
        let selected = towards("selected", open);
        let own = native_sidebar_bg()
            .and_then(|under| super::theme_boxes::entry(palette, under, hover, selected));
        if let Some(own) = own {
            return Self {
                fill: own.fill,
                ink: own.ink,
                own: Some(own),
            };
        }
        let (hover_fill, selected_fill) = row_fills(palette);
        let dark_root = sidebar_is_dark(ui.ctx(), palette);
        let [idle, lit, open] = [
            idle_nav_ink(palette, dark_root),
            hover_nav_ink(palette),
            selected_nav_ink(palette, dark_root),
        ];
        let blend = crate::motion::blend;
        Self {
            fill: blend(hover_fill.gamma_multiply(hover), selected_fill, selected),
            ink: blend(blend(idle, lit, hover), open, selected),
            own: None,
        }
    }

    /// Draws the entry's box, or the one a theme's or plugin's rules for `key`
    /// give it (`._navigationItem_`: fill, gradients, corners, borders,
    /// shadows and the inset glow, in its `:hover` and `_selected_` states).
    /// Returns the colour of its words.
    fn paint(&self, ui: &egui::Ui, key: &str, rect: Rect) -> egui::Color32 {
        let corners = native_nav_radius(12);
        let look = super::plugin_dom::anchor_look(key);
        match &self.own {
            Some(own) if look.as_ref().is_none_or(|l| !l.paints_box()) => {
                own.paint(ui, key, rect, corners);
            }
            _ => {
                super::plugin_dom::paint_part(ui, key, rect, corners, self.fill);
            }
        }
        super::plugin_dom::look_text(key, look.as_deref(), self.ink)
    }
}

/// One row of TIDAL's navigation group: 208 x 40 at 16 from the edge,
/// radius 12, a 24-point icon box and a 14-point semibold label at 56.
fn nav_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    test: &str,
    icon: Icon,
    label: &str,
    active: bool,
    chevron: bool,
) -> egui::Response {
    // A row a plugin hid is left out (`display: none`) or keeps its room
    // with nothing drawn and no clicks (`visibility: hidden`), as in TIDAL.
    let key = crate::luna::dom_anchors::keys::sidebar_item(test);
    let shown = super::plugin_dom::shown(&key);
    if shown == super::plugin_dom::Shown::Gone {
        super::plugin_dom::nav_row_drawn(test, None);
        return ui
            .allocate_exact_size(vec2(ui.available_width(), 0.0), Sense::hover())
            .1;
    }
    // The row's own margins a theme sets keep room above and below its pill
    // (the cotton candy family's `margin-bottom: .6em`: TIDAL's rows 48
    // points apart, not 40).
    let [above, _, below, _] = super::plugin_dom::margins(&key);
    if let Some(above) = above {
        ui.add_space(above);
    }
    let size = vec2(ui.available_width(), 40.0);
    let (row, response) = if shown == super::plugin_dom::Shown::Drawn {
        ui.allocate_exact_size(size, Sense::click())
    } else {
        // Hidden elements take no pointer: no hover, no click.
        ui.add_enabled_ui(false, |ui| ui.allocate_exact_size(size, Sense::hover()))
            .inner
    };
    ui.add_space(below.unwrap_or_else(super::theme_boxes::entry_gap));
    let rect = Rect::from_min_max(
        pos2(row.left() + 16.0, row.top()),
        pos2(row.right() - 16.0, row.bottom()),
    );
    super::plugin_dom::nav_row_drawn(test, Some(rect));
    if shown != super::plugin_dom::Shown::Drawn {
        return response;
    }
    super::plugin_dom::note_focus_widget(response.id, &key, false);
    // A plugin that took the row's `_selected_` class (AltPlay showing its
    // own page over this one) unselects it.
    let active = active
        && !super::plugin_dom::class_removed(
            &crate::luna::dom_anchors::keys::sidebar_item(test),
            "_selected_",
        );
    if ui.is_rect_visible(rect) {
        let pill = Pill::of(ui, palette, &response, active);
        // The row, its icon, words and chevron as the theme scales the
        // row (the cotton candy family's `scale(.98)`).
        super::plugin_dom::scaled(ui, &key, rect, |ui| {
            let color = pill.paint(ui, &key, rect);
            let icon_rect = Rect::from_center_size(
                pos2(rect.left() + 20.0, rect.center().y),
                Vec2::splat(18.0),
            );
            let icon_key = crate::luna::dom_anchors::keys::sidebar_item_icon(test);
            // A theme's colour for the row's `svg` (TidalCustomTheme's dark
            // red), else the row's.
            let ink = super::plugin_dom::sidebar_icon(&icon_key).unwrap_or(color);
            let shows =
                |key: &str| super::plugin_dom::shown(key) == super::plugin_dom::Shown::Drawn;
            if shows(&icon_key) {
                super::plugin_dom::paint_themed_icon(ui, &icon_key, icon, icon_rect, 18.0, ink);
            }
            // A theme's colour for the row's words themselves.
            let label_key = crate::luna::dom_anchors::keys::sidebar_item_label(test);
            let words = super::plugin_dom::look_text(
                &label_key,
                super::plugin_dom::anchor_look(&label_key).as_deref(),
                color,
            );
            if shows(&label_key) {
                ui.painter().text(
                    pos2(rect.left() + 40.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    theme::semibold(14.0),
                    words,
                );
            }
            let arrow_key = crate::luna::dom_anchors::keys::sidebar_item_arrow(test);
            if chevron && shows(&arrow_key) {
                // A theme's colour for TIDAL's `svg._arrowRight_` (Tidal
                // Light's black): its `fill`, else its `color`, as for the
                // row's icon.
                let ink = super::plugin_dom::sidebar_icon(&arrow_key).unwrap_or_else(|| {
                    if let Some(own) = &pill.own {
                        if own.has_ramp() {
                            color
                        } else {
                            native_sidebar_bg().map_or(color, |bg| {
                                let under =
                                    crate::native_theme::resolve::composite_over(pill.fill, bg);
                                crate::native_theme::ensure_contrast(
                                    color.gamma_multiply(0.75),
                                    under,
                                    3.0,
                                )
                            })
                        }
                    } else {
                        native_sidebar_bg().map_or_else(
                            || palette.tertiary(),
                            |bg| {
                                let under =
                                    crate::native_theme::resolve::composite_over(pill.fill, bg);
                                crate::native_theme::ensure_contrast(palette.tertiary(), under, 3.0)
                            },
                        )
                    }
                });
                super::plugin_dom::paint_themed_icon(
                    ui,
                    &arrow_key,
                    Icon::ChevronRight,
                    Rect::from_center_size(
                        pos2(rect.right() - 16.0, rect.center().y),
                        Vec2::splat(16.0),
                    ),
                    16.0,
                    ink,
                );
            }
        });
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label)
    });
    theme::focus_ring(ui, &response);
    response
}

/// What the sidebar's words lie on under an active `NativeTheme`.
fn native_sidebar_bg() -> Option<egui::Color32> {
    super::plugin_dom::shown_on(crate::native_theme::RegionKind::Sidebar)
}

/// Whether the sidebar is dark. A `NativeTheme` gives it a palette of its
/// own, whichever mode the window is in.
fn sidebar_is_dark(ctx: &egui::Context, palette: &Palette) -> bool {
    if crate::native_theme::is_active() {
        palette.dark
    } else {
        ctx.theme() == egui::Theme::Dark
    }
}

/// Nav pill corner radius respecting active `NativeTheme` button corners
/// (including `CornerStyle::Sharp` -> `0`).
fn native_nav_radius(fallback: u8) -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(fallback), |nt| {
        if nt.corners.button <= 0.5 {
            CornerRadius::ZERO
        } else {
            CornerRadius::same(nt.corners.button.clamp(0.0, f32::from(fallback)).round() as u8)
        }
    })
}

/// Card/tile corner radius respecting active `NativeTheme` card corners
/// (including `CornerStyle::Sharp` -> `0`).
fn native_card_radius(fallback: u8) -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(fallback), |nt| {
        if nt.corners.card <= 0.5 {
            CornerRadius::ZERO
        } else {
            CornerRadius::same(nt.corners.card.clamp(0.0, f32::from(fallback)).round() as u8)
        }
    })
}

fn hover_nav_ink(palette: &Palette) -> egui::Color32 {
    native_sidebar_bg().map_or(palette.text, |bg| {
        crate::native_theme::ensure_contrast(palette.text, bg, 4.5)
    })
}

/// The words of an idle navigation row. Under a theme they are TIDAL's own
/// `--market-core-text-20-color` (`._navigationItem_ { color }`), `#ffffff8c`
/// on its dark root unless the theme sets that token: not the panel's
/// second-line colour (Meteor Night's 70 % `[class*="subtitle"]` made them
/// brighter than TIDAL's), nor a share of the panel's words (Sugarcoat's
/// black `--market-core-text-10-color` left TIDAL's rows white at 55 %),
/// unless the theme's rules colour the row. `dark_root`: TIDAL's root is in
/// its dark mode (a light one keeps 55 % of the panel's words).
pub(crate) fn idle_nav_ink(palette: &Palette, dark_root: bool) -> egui::Color32 {
    if let Some(bg) = native_sidebar_bg() {
        let base_idle = if palette.secondary == palette.text {
            crate::motion::blend(palette.text, bg, 0.28)
        } else {
            palette.secondary
        };
        return crate::native_theme::ensure_contrast(base_idle, bg, 4.5);
    }
    if !palette.themed {
        return palette.secondary;
    }
    let own = super::plugin_dom::root_token("--market-core-text-20-color");
    match own {
        Some(ink) => ink,
        None if dark_root => egui::Color32::from_white_alpha(0x8c),
        None => palette.text.gamma_multiply(0.55),
    }
}

/// The words of the selected navigation row: TIDAL's
/// `--market-core-fill-white-color` (`._navigationItem_._selected_`) under
/// a theme on its dark root, unless the theme sets that token; else the
/// panel's words.
fn selected_nav_ink(palette: &Palette, dark_root: bool) -> egui::Color32 {
    if let Some(bg) = native_sidebar_bg() {
        let pill_bg = crate::native_theme::resolve::composite_over(palette.nav_selected(), bg);
        return crate::native_theme::ensure_contrast(palette.text, pill_bg, 4.5);
    }
    if !(palette.themed && dark_root) {
        return palette.text;
    }
    super::plugin_dom::root_token("--market-core-fill-white-color").unwrap_or(egui::Color32::WHITE)
}

/// A navigation row of the icon rail: the icon alone in a 40 x 40 box.
/// A navigation row of the narrowed sidebar (TIDAL's `data-test` `test`):
/// its icon in a 40-point button. A row a plugin hid is left out or keeps
/// its room, as `nav_row`.
fn rail_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    test: &str,
    icon: Icon,
    label: &str,
    active: bool,
) -> egui::Response {
    let key = crate::luna::dom_anchors::keys::sidebar_item(test);
    let shown = super::plugin_dom::shown(&key);
    if shown == super::plugin_dom::Shown::Gone {
        super::plugin_dom::nav_row_drawn(test, None);
        return ui
            .allocate_exact_size(vec2(ui.available_width(), 0.0), Sense::hover())
            .1;
    }
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let rect = Rect::from_center_size(row.center(), vec2(RAIL_BUTTON_WIDTH, 40.0));
    ui.add_space(super::theme_boxes::entry_gap());
    super::plugin_dom::nav_row_drawn(test, Some(rect));
    let id = ui.id().with(("rail-button", std::mem::discriminant(&icon)));
    if shown != super::plugin_dom::Shown::Drawn {
        // Hidden elements take no pointer: no hover, no click.
        return ui.interact(rect, id, Sense::hover());
    }
    let response = ui.interact(rect, id, Sense::click());
    super::plugin_dom::note_focus_widget(response.id, &key, false);
    let active = active && !super::plugin_dom::class_removed(&key, "_selected_");
    if ui.is_rect_visible(rect) {
        let pill = Pill::of(ui, palette, &response, active);
        super::plugin_dom::scaled(ui, &key, rect, |ui| {
            let color = pill.paint(ui, &key, rect);
            let icon_key = crate::luna::dom_anchors::keys::sidebar_item_icon(test);
            if super::plugin_dom::shown(&icon_key) == super::plugin_dom::Shown::Drawn {
                let ink = super::plugin_dom::sidebar_icon(&icon_key).unwrap_or(color);
                super::plugin_dom::paint_themed_icon(
                    ui,
                    &icon_key,
                    icon,
                    Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                    18.0,
                    ink,
                );
            }
        });
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label)
    });
    theme::focus_ring(ui, &response);
    response.on_hover_text(label)
}

/// TIDAL's navigation rows (`div#sidebar-content` in TIDAL 2.46.0's `Dqe`)
/// for the anchors: their `data-test`, words, address and whether the page
/// is theirs, with where each was drawn this frame; `fallback(i, last)` is
/// the box of row `i` of `last + 1` that did not say. The rail has the same
/// rows: TIDAL's collapsed sidebar keeps them and hides their words.
fn note_nav_items(app: &App, page: &Page, fallback: impl Fn(usize, usize) -> Rect) {
    let locale = app.locale;
    let items = [
        (
            "sidebar-music",
            gettext(locale, "Home"),
            "/",
            *page == Page::Home,
        ),
        (
            "sidebar-feed",
            gettext(locale, "Feed"),
            "/feed",
            *page == Page::Feed,
        ),
        (
            "sidebar-explore",
            gettext(locale, "Explore"),
            "/explore",
            super::explore::is_explore(page),
        ),
        (
            "sidebar-collection-menu",
            gettext(locale, "Collection"),
            "/my-collection",
            collection_active(page),
        ),
        (
            "sidebar-studio",
            std::borrow::Cow::Borrowed("Studio"),
            "/studio",
            matches!(
                page,
                Page::Studio | Page::Insights | Page::Uploads | Page::UploadFolder(_)
            ),
        ),
    ];
    let last = items.len() - 1;
    let drawn: Vec<_> = items
        .iter()
        .map(|(test, ..)| super::plugin_dom::nav_row_rect(test))
        .collect();
    super::plugin_dom::note(|f| {
        for (i, ((test, label, href, selected), drawn)) in items.into_iter().zip(drawn).enumerate()
        {
            // Where the row drew itself; a row a plugin left out has no
            // box.
            let r = drawn.unwrap_or_else(|| Some(fallback(i, last)));
            f.sidebar.items.push(crate::luna::dom_anchors::SidebarItem {
                test: test.into(),
                label: label.into_owned(),
                href: Some(href.into()),
                selected,
                rect: r.and_then(super::plugin_dom::rect),
            });
        }
    });
}

/// A 16-point icon in TIDAL's text-30 grey that turns white under the
/// pointer, inside a slightly larger hit box; `themed` is a theme's colour
/// for the icon (Tidal Light's black), which it keeps under the pointer.
fn sidebar_icon_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    rect: Rect,
    icon: Icon,
    tooltip: &str,
    themed: Option<egui::Color32>,
) -> egui::Response {
    let response = ui.interact(
        rect,
        ui.id().with(("sidebar-icon", tooltip)),
        Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    let color = crate::motion::color(
        ui.ctx(),
        response.id.with("tint"),
        response.hovered(),
        palette.tertiary(),
        palette.text,
        crate::motion::tidal::HOVER,
    );
    let color = themed.filter(|c| c.a() > 0).unwrap_or(color);
    icon.image(color, 16.0)
        .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(16.0)));
    theme::focus_ring(ui, &response);
    response.on_hover_text(tooltip)
}

/// The row ids of the collection pages in the sidebar, in the order of
/// [`collection_items`] (static: no formatting per frame), for the pages
/// TIDAL has no row of its own for (Downloaded); the others are TIDAL's
/// ([`submenu_test`]).
const COLLECTION_ROW_IDS: [&str; 9] = [
    "sidebar-collection-0",
    "sidebar-collection-1",
    "sidebar-collection-2",
    "sidebar-collection-3",
    "sidebar-collection-4",
    "sidebar-collection-5",
    "sidebar-collection-6",
    "sidebar-collection-7",
    "sidebar-collection-8",
];

/// My Collection's pages in TIDAL's order (Purchases before Save for
/// Later), as the flyout lists them and, with TIDAL's "Show collection in
/// sidebar", as sidebar rows. Downloaded is Tidalfast's own, so it comes
/// last.
fn collection_items(
    locale: crate::i18n::Locale,
) -> [(Icon, std::borrow::Cow<'static, str>, Page); 9] {
    [
        (Icon::Radio, gettext(locale, "Mixes & Radio"), Page::Mixes),
        (
            Icon::ListMusic,
            gettext(locale, "Playlists"),
            Page::Playlists,
        ),
        (Icon::Disc, gettext(locale, "Albums"), Page::Albums),
        (Icon::Music, gettext(locale, "Tracks"), Page::LikedSongs),
        (Icon::CirclePlay, gettext(locale, "Videos"), Page::Videos),
        (Icon::Mic, gettext(locale, "Profiles"), Page::Artists),
        (Icon::Tag, gettext(locale, "Purchases"), Page::Purchases),
        (
            Icon::Bookmark,
            gettext(locale, "Save for Later"),
            Page::SaveForLater,
        ),
        (
            Icon::Download,
            gettext(locale, "Downloaded"),
            Page::Downloaded,
        ),
    ]
}

/// TIDAL's `data-test` of a page of its Collection submenu
/// (`sidebar-collection-albums`); Downloaded is Tidalfast's own.
fn submenu_test(page: &Page) -> Option<&'static str> {
    Some(match page {
        Page::Mixes => "sidebar-collection-mixes-and-radio",
        Page::Playlists => "sidebar-collection-playlists",
        Page::Albums => "sidebar-collection-albums",
        Page::LikedSongs => "sidebar-collection-tracks",
        Page::Videos => "sidebar-collection-videos",
        Page::Artists => "sidebar-collection-artists",
        Page::Purchases => "sidebar-collection-purchases",
        Page::SaveForLater => "sidebar-collection-save-for-later",
        _ => return None,
    })
}

/// TIDAL's Collection submenu for plugins, in the document whether it is
/// open or not: its pages, where the open flyout drew them (`drawn`, in
/// [`collection_items`]' order) and its box.
fn note_submenu(app: &App, drawn: &[Rect], open: Option<Rect>) {
    if !super::plugin_dom::on() {
        return;
    }
    let current = app.page();
    let items: Vec<_> = collection_items(app.locale)
        .into_iter()
        .enumerate()
        .filter_map(|(i, (_, label, page))| {
            Some(crate::luna::dom_anchors::SubmenuItem {
                test: submenu_test(&page)?.into(),
                label: label.into_owned(),
                href: super::plugin_dom::tidal_path(&page),
                active: *current == page,
                rect: drawn.get(i).copied().and_then(super::plugin_dom::rect),
            })
        })
        .collect();
    let open = open.and_then(super::plugin_dom::rect);
    super::plugin_dom::note(|f| {
        f.sidebar.submenu = items;
        f.sidebar.submenu_rect = open;
    });
}

/// My Collection's flyout: it opens beside the row while the pointer is on
/// the row or on the flyout itself, as TIDAL's does. `in_page`: TIDAL's
/// Collection submenu is in the plugins' page with the row (the expanded
/// sidebar's); without it nothing is noted for plugins and the pages show
/// their own names.
fn collection_flyout(
    app: &mut App,
    ui: &mut egui::Ui,
    row: &egui::Response,
    anchor_x: f32,
    in_page: bool,
) {
    let in_page = in_page && super::plugin_dom::on();
    let palette = app.palette;
    let locale = app.locale;
    let id = egui::Id::new("collection-flyout");
    let open_id = id.with("open");
    let rect_id = id.with("rect");
    let dismissed_id = id.with("dismissed");
    let restore_id = id.with("restore-focus");
    let child_focus_id = id.with("child-focused");
    let items = collection_items(locale);
    let item_id = |index: usize| id.with(("item", index));
    let was_open = ui
        .data(|data| data.get_temp::<bool>(open_id))
        .unwrap_or(false);
    let mut dismissed = ui
        .data(|data| data.get_temp::<bool>(dismissed_id))
        .unwrap_or(false);
    let mut restore_focus = ui.data(|data| data.get_temp::<u8>(restore_id)).unwrap_or(0);
    let was_child_focused = ui
        .data(|data| data.get_temp::<bool>(child_focus_id))
        .unwrap_or(false);
    let last_rect = ui.data(|data| data.get_temp::<Rect>(rect_id));
    let pointer = ui.ctx().pointer_hover_pos();
    let over_flyout = was_open
        && pointer
            .zip(last_rect)
            .is_some_and(|(pos, rect)| rect.expand(4.0).contains(pos));
    let child_focused =
        was_open && (0..items.len()).any(|index| ui.ctx().memory(|m| m.has_focus(item_id(index))));
    let escape = was_open && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
    if escape {
        dismissed = true;
        if child_focused || was_child_focused {
            // egui clears focus on Escape; restore focus to the Collection row
            // on the next frame while keeping the flyout dismissed.
            restore_focus = 2;
            ui.ctx().request_repaint();
        }
    } else if restore_focus == 2 {
        ui.ctx().memory_mut(|m| m.request_focus(row.id));
        restore_focus = 1;
        dismissed = true;
    } else if restore_focus == 1 {
        restore_focus = 0;
        dismissed = true;
    } else if row.gained_focus()
        || (!row.hovered() && !row.has_focus() && !over_flyout && !child_focused)
    {
        dismissed = false;
    }
    let open = !dismissed && (row.hovered() || row.has_focus() || over_flyout || child_focused);
    if row.clicked() {
        app.actions.push(Action::Open(Page::LikedSongs));
    }
    ui.data_mut(|data| {
        data.insert_temp(open_id, open);
        data.insert_temp(dismissed_id, dismissed);
        data.insert_temp(restore_id, restore_focus);
        data.insert_temp(child_focus_id, open && child_focused);
    });
    if !open {
        if in_page {
            note_submenu(app, &[], None);
        }
        return;
    }
    let current = app.page().clone();
    let mut drawn = Vec::with_capacity(items.len());
    let hover_fill = super::widgets::action_hover(&palette);
    let menu_text = super::widgets::menu_text_color(&palette);
    let menu_secondary = super::widgets::menu_secondary_color(&palette);
    let mut activated = false;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(anchor_x, row.rect.top()))
        .show(ui.ctx(), |ui| {
            super::widgets::menu_frame(&palette).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (index, (icon, label, page)) in items.into_iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(vec2(190.0, 40.0), Sense::hover());
                    let response = ui.interact(rect, item_id(index), Sense::click());
                    drawn.push(rect);
                    let active = current == page;
                    // The page's name as plugins wrote it in TIDAL's
                    // submenu (a translation, uwu-ifier's).
                    let label = match submenu_test(&page).filter(|_| in_page) {
                        Some(test) => super::plugin_dom::text(
                            &crate::luna::dom_anchors::keys::sidebar_item_label(test),
                            label.as_ref(),
                        )
                        .into_owned(),
                        None => label.into_owned(),
                    };
                    // TIDAL's flyout items: `background-color .2s`.
                    let hover = crate::motion::progress(
                        ui.ctx(),
                        response.id.with("hover"),
                        response.hovered(),
                        crate::motion::tidal::HOVER,
                    );
                    if hover > 0.0 {
                        ui.painter().rect_filled(
                            rect,
                            native_nav_radius(12),
                            hover_fill.gamma_multiply(hover),
                        );
                    }
                    let color = if active {
                        menu_text
                    } else {
                        crate::motion::blend(menu_secondary, menu_text, hover)
                    };
                    icon.image(color, 16.0).paint_at(
                        ui,
                        Rect::from_center_size(
                            pos2(rect.left() + 20.0, rect.center().y),
                            Vec2::splat(16.0),
                        ),
                    );
                    ui.painter().text(
                        pos2(rect.left() + 40.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        label.as_str(),
                        theme::semibold(14.0),
                        color,
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            true,
                            active,
                            label.as_str(),
                        )
                    });
                    theme::focus_ring(ui, &response);
                    if response.clicked() {
                        app.actions.push(Action::Open(page));
                        activated = true;
                    }
                }
            });
        });
    if activated {
        ui.data_mut(|data| {
            data.insert_temp(open_id, false);
            data.insert_temp(dismissed_id, true);
        });
    }
    ui.data_mut(|data| data.insert_temp(rect_id, area.response.rect));
    if in_page {
        note_submenu(app, &drawn, Some(area.response.rect));
        // It lies over the page: the pointer on it is over the submenu for
        // `:hover`, clicks and right-clicks, not over the page beneath.
        super::plugin_dom::float_host(
            crate::luna::dom_anchors::keys::COLLECTION_SUBMENU,
            area.response.rect,
        );
    }
}

/// [`navigation`] moved by a theme's `translate` on its box
/// (`div#sidebar-content._fixedNavigation_`: the cotton candy family lifts
/// the rows 7 points), its room kept.
fn navigation_moved(app: &mut App, ui: &mut egui::Ui) {
    let shift = super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::SIDEBAR_CONTENT)
        .map_or(Vec2::ZERO, |l| l.moved());
    super::topbar::moved(ui, shift, |ui| navigation(app, ui));
}

/// The navigation group: Home, Feed, Explore, Collection (its flyout, or with
/// TIDAL's "Show collection in sidebar" its pages as rows), and Studio.
fn navigation(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let page = app.page().clone();
    let locale = app.locale;
    if nav_row(
        ui,
        &palette,
        "sidebar-music",
        Icon::Music,
        &nav_label("sidebar-music", gettext(locale, "Home")),
        page == Page::Home,
        false,
    )
    .clicked()
    {
        app.actions.push(Action::Open(Page::Home));
    }
    feed_row(app, ui, &palette, &page, false);
    if nav_row(
        ui,
        &palette,
        "sidebar-explore",
        Icon::Globe,
        &nav_label("sidebar-explore", gettext(locale, "Explore")),
        super::explore::is_explore(&page),
        false,
    )
    .clicked()
    {
        app.actions.push(Action::Open(super::explore::page()));
    }
    let collection_active = collection_active(&page);
    // TIDAL's "Show collection in sidebar": the collection's pages as rows of
    // their own instead of the Collection row and its flyout.
    if app.settings.collection_in_sidebar {
        // TIDAL heads the rows with "Collection", styled as "All playlists",
        // in the words plugins left on its heading.
        let (heading, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
        let title = gettext(locale, "Collection");
        ui.painter().text(
            pos2(heading.left() + 18.0, heading.top() + 35.0),
            egui::Align2::LEFT_CENTER,
            super::plugin_dom::text(
                crate::luna::dom_anchors::keys::COLLECTION_SECTION_HEADER,
                &title,
            ),
            theme::medium(14.0),
            palette.tertiary(),
        );
        let dom = super::plugin_dom::on();
        let mut rows = Vec::new();
        for (index, (icon, label, target)) in collection_items(locale).into_iter().enumerate() {
            // TIDAL's own rows are `a[data-test=sidebar-collection-<page>]`,
            // whose names plugins rewrite; Downloaded is Tidalfast's.
            let tidal = submenu_test(&target);
            let test = tidal.unwrap_or(COLLECTION_ROW_IDS[index]);
            let selected = page == target;
            let row = nav_row(
                ui,
                &palette,
                test,
                icon,
                &nav_label(test, label.clone()),
                selected,
                false,
            );
            if dom && let Some(test) = tidal {
                rows.push(crate::luna::dom_anchors::SidebarItem {
                    test: test.into(),
                    label: label.into_owned(),
                    href: Some(super::plugin_dom::tidal_path(&target)),
                    selected,
                    rect: super::plugin_dom::nav_row_rect(test)
                        .flatten()
                        .and_then(super::plugin_dom::rect),
                });
            }
            if row.clicked() {
                app.actions.push(Action::Open(target));
            }
        }
        if dom {
            // TIDAL renders these rows, and no Collection submenu, with
            // the collection in the sidebar.
            let section = crate::luna::dom_anchors::CollectionSection {
                title: title.into_owned(),
                heading: super::plugin_dom::rect(heading),
                rows,
            };
            super::plugin_dom::note(|f| f.sidebar.collection = Some(section));
        }
    } else {
        let row = nav_row(
            ui,
            &palette,
            "sidebar-collection-menu",
            // TIDAL desktop's slant and two bars.
            Icon::Collection,
            &nav_label("sidebar-collection-menu", gettext(locale, "Collection")),
            collection_active,
            true,
        );
        collection_flyout(app, ui, &row, row.rect.right() - 16.0 + 4.0, true);
    }
    if super::plugin_dom::on() {
        // Plugin links inserted directly after the Collection entry (e.g.
        // AltPlay after its wrapper) sit right below Collection, before Studio.
        let after_collection = [
            (
                crate::luna::dom_anchors::keys::COLLECTION_WRAPPER.to_string(),
                crate::luna::dom::Position::After,
            ),
            (
                crate::luna::dom_anchors::keys::sidebar_item("sidebar-collection-menu"),
                crate::luna::dom::Position::After,
            ),
        ];
        if after_collection
            .iter()
            .any(|(key, position)| super::plugin_slots::any_at(key, *position))
        {
            ui.add_space(-ui.spacing().item_spacing.y);
            for (key, position) in after_collection {
                super::plugin_slots::inline(ui, &key, position);
            }
        }
    }
    let studio_rect = studio_row(app, ui, &palette, &page, false);
    if super::plugin_dom::on() {
        // The rows just drawn, top to bottom, end at the Studio row.
        note_nav_items(app, &page, |i, last| {
            studio_rect
                .translate(vec2(0.0, -studio_rect.height() * (last - i) as f32))
                .shrink2(vec2(16.0, 0.0))
        });
        // `div#sidebar-content._fixedNavigation_` append slot (e.g.
        // miniplayer's button at the end of fixed navigation).
        let fixed_nav = crate::luna::dom_anchors::keys::FIXED_NAV;
        if super::plugin_slots::any_at(fixed_nav, crate::luna::dom::Position::Append) {
            ui.add_space(-ui.spacing().item_spacing.y);
            if super::plugin_slots::any(fixed_nav) {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    super::plugin_slots::inline(ui, fixed_nav, crate::luna::dom::Position::Append);
                });
            }
        }
    }
}

/// A line of a library row's words: the text column's width, `height` tall
/// round the line's centre `y`.
fn library_line(left: f32, right: f32, y: f32, height: f32) -> Rect {
    Rect::from_min_max(
        pos2(left, y - height / 2.0),
        pos2(right.max(left), y + height / 2.0),
    )
}

/// A sidebar row's fill under the pointer and while its page is open: under
/// a theme TIDAL's own, which the theme's colours do not change (with none,
/// the app's own, as with Luna off).
fn row_fills(palette: &Palette) -> (egui::Color32, egui::Color32) {
    if crate::native_theme::is_active() {
        return (palette.nav_hover(), palette.nav_selected());
    }
    super::plugin_dom::library_row_fills()
        .filter(|_| palette.themed)
        .unwrap_or((palette.nav_hover(), palette.nav_selected()))
}

/// The box of the "All playlists" heading in `header`: TIDAL's
/// `_sectionHeader_`, 10 in from the left, 12 from the right.
fn heading_box(ui: &egui::Ui, palette: &Palette, header: Rect) {
    let r = Rect::from_min_max(
        pos2(header.left() + 10.0, header.top()),
        pos2(header.right() - 12.0, header.bottom()),
    );
    let noted = super::plugin_dom::rect(r);
    super::plugin_dom::note(|f| f.sidebar.heading_box = noted);
    // A heading a plugin hides draws no box; native themes own the sidebar's
    // background/glass surface directly.
    let hidden = super::plugin_dom::on()
        && super::plugin_dom::hidden(crate::luna::dom_anchors::keys::LIB_HEADING);
    if !hidden
        && !crate::native_theme::is_active()
        && let Some(fill) = super::plugin_dom::library_heading_box(palette.dark)
    {
        ui.painter().rect_filled(r, 0.0, fill);
    }
}

/// The "All playlists" heading with its create and sort buttons.
fn list_header(app: &mut App, ui: &mut egui::Ui, filter: Filter, sort: LibrarySort) {
    let palette = app.palette;
    let locale = app.locale;
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    heading_box(ui, &palette, header);
    // TIDAL's grey, or a theme's colour for the heading's words.
    let color = super::plugin_dom::library_heading(
        Rect::from_min_size(
            pos2(header.left() + 16.0, header.top() + 24.0),
            vec2((header.width() - 80.0).max(0.0), 22.0),
        ),
        palette.text,
    )
    .unwrap_or(palette.tertiary());
    // TIDAL's heading is DOM text: a plugin's words for it (uwu-ifier,
    // translators), none when it hid it.
    let title_key = crate::luna::dom_anchors::keys::LIB_HEADING_TITLE;
    if super::plugin_dom::shown(title_key) == super::plugin_dom::Shown::Drawn {
        let native = gettext(locale, "All playlists");
        let words = ui.painter().text(
            pos2(header.left() + 18.0, header.top() + 24.0 + 11.0),
            egui::Align2::LEFT_CENTER,
            super::plugin_dom::text(title_key, &native),
            theme::medium(14.0),
            color,
        );
        // The title's box is its words', on TIDAL's 22-point line.
        let line =
            Rect::from_x_y_ranges(words.x_range(), header.top() + 24.0..=header.top() + 46.0);
        let noted = super::plugin_dom::rect(line);
        super::plugin_dom::note(|f| f.sidebar.heading = noted);
    }
    let sort_x = (header.right() - 20.0).max(header.left() + 20.0);
    let create_x = (header.right() - 48.0).max(header.left() + 20.0);
    let create = Rect::from_center_size(pos2(create_x, header.top() + 35.0), Vec2::splat(24.0));
    // A button a plugin hides keeps its room and draws nothing.
    let hidden = |key: &str| super::plugin_dom::on() && super::plugin_dom::hidden(key);
    use crate::luna::dom_anchors::keys::{LIB_CREATE, LIB_SORT};
    // TIDAL's plus offers a playlist or a folder.
    let create_button = ui
        .scope(|ui| {
            if hidden(LIB_CREATE) {
                ui.set_invisible();
            }
            sidebar_icon_button(
                ui,
                &palette,
                create,
                Icon::CirclePlusFilled,
                &gettext(locale, "Create a playlist"),
                super::plugin_dom::color(crate::luna::dom_anchors::keys::LIB_CREATE_ICON),
            )
        })
        .inner;
    super::widgets::show_menu_popup(&create_button, None, palette, |ui| {
        ui.set_min_width(super::menus::MENU_WIDTH);
        ui.set_max_width(super::menus::MENU_WIDTH);
        if super::widgets::menu_icon_row(ui, &palette, Icon::NotePlus, &gettext(locale, "Playlist"))
        {
            app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
                name: String::new(),
                public: false,
                add_uris: Vec::new(),
                description: String::new(),
            }));
        }
        if super::widgets::menu_icon_row(ui, &palette, Icon::FolderPlus, &gettext(locale, "Folder"))
        {
            app.actions.push(Action::ShowDialog(Dialog::FolderName {
                id: None,
                name: String::new(),
                move_playlist: None,
            }));
        }
    });
    let sort_rect = Rect::from_center_size(pos2(sort_x, header.top() + 35.0), Vec2::splat(24.0));
    // The buttons' boxes as TIDAL's: their 16-point icons.
    let icon_box =
        |r: Rect| super::plugin_dom::rect(Rect::from_center_size(r.center(), Vec2::splat(16.0)));
    let boxes = [icon_box(create), icon_box(sort_rect)];
    super::plugin_dom::note(|f| f.sidebar.heading_buttons = boxes);
    let sort_button = ui
        .scope(|ui| {
            if hidden(LIB_SORT) {
                ui.set_invisible();
            }
            sidebar_icon_button(
                ui,
                &palette,
                sort_rect,
                Icon::ArrowUpDown,
                &gettext(locale, "Sort playlists"),
                super::plugin_dom::color(crate::luna::dom_anchors::keys::LIB_SORT_ICON),
            )
        })
        .inner;
    sort_menu(app, &sort_button, filter, sort);
}

/// The room the fixed navigation takes: rows of 40 points, a theme's room
/// between them, and with TIDAL's "Show collection in sidebar" the
/// "Collection" heading above the nine collection rows.
fn navigation_height(app: &App) -> f32 {
    let (rows, heading) = if app.settings.collection_in_sidebar {
        (COLLECTION_ROW_IDS.len(), COLLECTION_HEADING_HEIGHT)
    } else {
        (1, 0.0)
    };
    (4 + rows) as f32 * (NAV_ROW_HEIGHT + super::theme_boxes::entry_gap()) + heading
}

const NAV_ROW_HEIGHT: f32 = 40.0;
const COLLECTION_HEADING_HEIGHT: f32 = 54.0;
/// The least the playlists keep below the fixed navigation: their heading
/// and three rows.
const MIN_LIST_HEIGHT: f32 = 54.0 + 3.0 * DEFAULT_ROW_HEIGHT;

/// Draw Library navigation, shelf controls, search, and the visible rows.
/// Playlist ownership and text filters are applied before ordering and pin placement.
fn contents(app: &mut App, ui: &mut egui::Ui, grid_art: Option<Rect>) {
    let palette = app.palette;
    let locale = app.locale;
    ui.spacing_mut().item_spacing.y = 0.0;
    // TIDAL's sidebar: the mark and the collapse arrow, the navigation
    // group, then "All playlists" and the account's playlists.
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    let mark = pos2(head.left() + 36.0, head.top() + 30.0);
    // A part a plugin hid paints nothing (its anchors are TIDAL's
    // `sidebar-logo` and `sidebar-collapse`, the header's).
    use crate::luna::dom_anchors::keys::{SIDEBAR_COLLAPSE, SIDEBAR_LOGO};
    if !super::plugin_dom::hidden(SIDEBAR_LOGO) {
        theme::logo(ui, mark, 24.0, palette.text);
    }
    let collapse = Rect::from_min_size(
        pos2(head.right() - 28.0 - 6.0, head.top() + 22.0 - 6.0),
        Vec2::splat(28.0),
    );
    // The header's mark and arrow (the arrow's 16-point icon centred in
    // its button) for TIDAL's sidebar header anchors.
    let header = [
        super::plugin_dom::rect(Rect::from_center_size(mark, Vec2::splat(24.0))),
        super::plugin_dom::rect(Rect::from_center_size(collapse.center(), Vec2::splat(16.0))),
    ];
    super::plugin_dom::note(|f| f.sidebar.header = header);
    if !super::plugin_dom::hidden(SIDEBAR_COLLAPSE)
        && sidebar_icon_button(
            ui,
            &palette,
            collapse,
            Icon::ArrowLeftToLine,
            super::keys::platform_shortcut(
                &gettext(locale, "Hide sidebar (Ctrl+B)"),
                &gettext(locale, "Hide sidebar (Cmd+B)"),
            ),
            None,
        )
        .clicked()
    {
        app.actions.push(Action::ToggleSidebar);
    }
    let nav_height = navigation_height(app);
    let beside_art = grid_art.map_or(0.0, |rect| ui.max_rect().bottom() - rect.top());
    // TIDAL keeps its navigation fixed above the playlists. Only when the
    // window or the cover leaves the playlists too little room does the
    // navigation scroll with them, so that every row stays reachable.
    let scrolls_with_list = ui.available_height() - beside_art - nav_height < MIN_LIST_HEIGHT;
    if !scrolls_with_list {
        navigation_moved(app, ui);
    }
    let filter = Filter::Playlists;
    let sort = selected_sort(app, filter);
    if !scrolls_with_list {
        list_header(app, ui, filter, sort);
    }

    // Make sure the selected shelf is loading.
    match filter {
        Filter::Playlists => {}
        Filter::Albums => {
            if !app.library.albums.loading
                && app.library.albums.error.is_none()
                && (!app.library.albums.loaded_once
                    || (sort != LibrarySort::Library && app.library.albums.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Albums));
            }
        }
        Filter::Artists => {
            if !app.library.artists.loading
                && app.library.artists.error.is_none()
                && (!app.library.artists.loaded_once
                    || (sort != LibrarySort::Library && app.library.artists.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Artists));
            }
        }
        Filter::Mixes => {
            if !app.library.mixes.loading
                && app.library.mixes.error.is_none()
                && (!app.library.mixes.loaded_once
                    || (sort != LibrarySort::Library && app.library.mixes.can_load_more()))
            {
                app.actions.push(Action::LoadMore(Page::Mixes));
            }
        }
    }

    let mut loading = false;
    let mut error: Option<String> = None;
    let mut more_page: Option<Page> = None;
    match filter {
        Filter::Playlists => match &app.library.playlists {
            Loadable::Loaded(_) => {}
            Loadable::Loading | Loadable::NotLoaded => loading = true,
            Loadable::Failed(message) => error = Some(message.clone()),
        },
        Filter::Albums => {
            loading = app.library.albums.loading && app.library.albums.items.is_empty();
            error = app.library.albums.error.clone();
            if app.library.albums.error.is_none() && app.library.albums.can_load_more() {
                more_page = Some(Page::Albums);
            }
        }
        Filter::Artists => {
            loading = app.library.artists.loading && app.library.artists.items.is_empty();
            error = app.library.artists.error.clone();
            if app.library.artists.error.is_none() && app.library.artists.can_load_more() {
                more_page = Some(Page::Artists);
            }
        }
        Filter::Mixes => {
            loading = app.library.mixes.loading && app.library.mixes.items.is_empty();
            error = app.library.mixes.error.clone();
            if app.library.mixes.error.is_none() && app.library.mixes.can_load_more() {
                more_page = Some(Page::Mixes);
            }
        }
    }

    let filter_empty = app.library.filter.trim().is_empty();
    let (entries, pinned_rows) = cached_entries(
        app,
        filter,
        sort,
        &app.library.filter,
        app.settings.sidebar_grid,
        false,
    );
    let custom_order = filter == Filter::Playlists && sort == LibrarySort::Local;
    let pins = app.settings.library_pins();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let playing_name = palette.playing_name(super::player_bar::playing_quality(app));
    let current_page = app.page().clone();

    let prev_scroll_style = super::apply_scrollbar_theme(ui);
    crate::autoscroll::show(
        ui,
        egui::ScrollArea::vertical()
            .id_salt("sidebar-list")
            .auto_shrink([false, false]),
        egui::Vec2b::new(false, true),
        |ui| {
            if let Some(prev) = &prev_scroll_style {
                *ui.style_mut() = (**prev).clone();
            }
            if scrolls_with_list {
                navigation_moved(app, ui);
                list_header(app, ui, filter, sort);
            }
            if dragging_item(ui.ctx())
                || egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx())
            {
                super::widgets::scroll_during_drag(ui);
            }
            if loading && entries.is_empty() {
                super::skeleton::list_rows(ui, &palette, 8, 52.0, 36.0, false);
            }
            if let Some(error) = &error {
                super::widgets::error_row(ui, app, error, None);
            }
            if entries.is_empty() && !loading && error.is_none() {
                ui.add_space(12.0);
                theme::subtle(
                    ui,
                    &palette,
                    &if filter_empty {
                        gettext(app.locale, "Nothing here yet.")
                    } else {
                        gettext(app.locale, "No matches.")
                    },
                );
            }
            if app.settings.sidebar_grid {
                library_grid(
                    app,
                    ui,
                    &entries,
                    filter,
                    custom_order,
                    pinned_rows,
                    grid_art,
                );
                if let Some(page) = more_page {
                    super::widgets::load_more_when_near_end(ui, app, page, true);
                }
                ui.add_space(grid_art.map_or(0.0, |rect| ui.max_rect().bottom() - rect.top()));
                return;
            }

            let row_height = DEFAULT_ROW_HEIGHT;
            // Calculate drop positions from fixed row height because rows shift
            // before drawing.
            let list_top = ui.cursor().top();
            let pointer = ui.ctx().pointer_latest_pos().filter(|pos| {
                ui.clip_rect().contains(*pos) && ui.rect_contains_pointer(ui.clip_rect())
            });
            // Tracks may drop on Liked Songs or playlists that take songs
            // from this account.
            let dragging_song = dragging_item(ui.ctx());
            let dragged_context = egui::DragAndDrop::payload::<DragContext>(ui.ctx());
            let drop_target = dragging_song
                .then_some(pointer)
                .flatten()
                .map(|pos| ((pos.y - list_top) / row_height).floor())
                .filter(|row| *row >= 0.0 && *row < entries.len() as f32)
                .map(|row| row as usize)
                .filter(|row| accepts_drop(&entries[*row], dragged_context.as_deref()));
            // Sidebar entries, including Liked Songs, drop between rows.
            let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
            let reorder_slot = reordering.then_some(pointer).flatten().map(|pos| {
                (((pos.y - list_top) / row_height).round().max(0.0) as usize).min(entries.len())
            });
            let art = app.backend.art().clone();
            super::widgets::virtual_rows(ui, entries.len(), row_height, |ui, index| {
                let entry = &entries[index];
                want_creator(app, entry);
                if let Some(image) = &entry.image {
                    // Prepare the enlarged preview before this row is opened.
                    app.softened_covers.texture(ui.ctx(), &art, image);
                }
                let droppable = accepts_drop(entry, dragged_context.as_deref());
                let drop_hover = drop_target == Some(index);
                let active = entry.folder.is_none() && entry.page == current_page;
                // Liked Songs has no URI of its own here; TIDAL plays it
                // as the account's collection context.
                let current = entry_is_playing_context(entry, playing_context.as_deref());
                let playing = context_playing && current;
                let pinned = pins.iter().any(|key| key == entry.ordering_key());
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), row_height));
                // TIDAL's rows run from 10 to 230 in the 240-point sidebar.
                let rect = rect.shrink2(vec2(10.0, 0.0));
                let id = ui.id().with((
                    "library-row",
                    &entry.uri,
                    entry.liked,
                    entry.folder.as_ref().map(|(id, _, _)| id),
                ));
                // A row a plugin hid keeps its place in the list with
                // nothing drawn and takes no pointer.
                let veiled = ui.is_rect_visible(rect)
                    && super::plugin_dom::next_library_row_shown()
                        != super::plugin_dom::Shown::Drawn;
                let response = if veiled {
                    ui.add_enabled_ui(false, |ui| ui.interact(rect, id, Sense::hover()))
                        .inner
                } else {
                    ui.interact(rect, id, Sense::click_and_drag())
                };
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Button,
                        ui.is_enabled(),
                        active,
                        if let Some((_, collapsed, _)) = &entry.folder {
                            app.locale.folder_state_label(&entry.name, *collapsed)
                        } else {
                            entry.name.clone()
                        },
                    )
                });
                // Animate rows around the current track or entry drop target.
                let shift = ui.ctx().animate_value_with_time(
                    ui.id().with(("drop-shift", index)),
                    if let Some(slot) = reorder_slot {
                        if index < slot { -4.0 } else { 4.0 }
                    } else {
                        match drop_target {
                            Some(target) if index < target => -4.0,
                            Some(target) if index > target => 4.0,
                            _ => 0.0,
                        }
                    },
                    crate::motion::seconds(ui.ctx(), 0.12),
                );
                let rect = rect.translate(vec2(0.0, shift));
                // Set when the cover play button takes a click, so a double
                // click on it does not also play from the row.
                let mut cover_took_click = false;
                if ui.is_rect_visible(rect) {
                    // TIDAL's playlist rows: `background-color .2s`.
                    let hover = crate::motion::progress(
                        ui.ctx(),
                        response.id.with("hover"),
                        response.hovered(),
                        crate::motion::tidal::HOVER,
                    );
                    // A theme's rules for the row (`._contentItem_ { background;
                    // border-radius; color }`, its `:hover` and `_selected_`).
                    let themed = super::plugin_dom::library_row(rect, active, playing);
                    let (name, subtitle) =
                        super::plugin_dom::library_row_words(&entry.name, &entry.subtitle);
                    let mut veil;
                    let ui: &mut egui::Ui = if veiled {
                        veil = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                        veil.set_invisible();
                        &mut veil
                    } else {
                        ui
                    };
                    let (hover_fill, selected_fill) = row_fills(&palette);
                    let fill = if active {
                        selected_fill
                    } else {
                        hover_fill.gamma_multiply(hover)
                    };
                    let fill = if active || hover > 0.0 {
                        fill
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    // The theme's whole box for the row, else TIDAL's.
                    super::plugin_dom::paint_library_row(ui, rect, native_nav_radius(12), fill);
                    let card_radius = native_card_radius(6);
                    if drop_hover {
                        ui.painter().rect_filled(
                            rect,
                            card_radius,
                            palette.accent.gamma_multiply(0.18),
                        );
                        ui.painter().rect_stroke(
                            rect,
                            card_radius,
                            egui::Stroke::new(1.5, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // The playing playlist's name is TIDAL's accent, unless
                    // the theme colours the name itself (the cotton candy
                    // family's `#sidebar ._marketText_` rules keep it the
                    // other names' colour, even with no value).
                    let name_color = if playing {
                        match themed {
                            Some(t) if t.title_color.is_some() => {
                                t.title_color.unwrap_or(palette.text)
                            }
                            Some(t) if t.title_inherits => t.color.unwrap_or(palette.text),
                            _ => playing_name,
                        }
                    } else {
                        themed.and_then(|t| t.color).unwrap_or(palette.text)
                    };
                    let subtitle_color = themed
                        .and_then(|t| t.secondary)
                        .unwrap_or(palette.secondary);
                    // A theme's size and weight for the name, else TIDAL's.
                    let name_font = |native: egui::FontId, weight: u16| match themed {
                        Some(t) if t.title_size.is_some() || t.title_weight.is_some() => {
                            super::plugin_dom::font_at(
                                t.title_size.unwrap_or(native.size),
                                t.title_weight.unwrap_or(weight),
                            )
                        }
                        _ => native,
                    };
                    let indent = f32::from(entry.depth) * 14.0;
                    if let Some((_, collapsed, _)) = &entry.folder {
                        // TIDAL's `._thumbnail_` with its folder glyph.
                        // TIDAL opens a folder as a page; here it opens in
                        // the list, and the glyph is the chevron while open.
                        let left = rect.left() + LIBRARY_ITEM_PADDING + indent;
                        let plate = Rect::from_center_size(
                            pos2(left + ROW_ART / 2.0, rect.center().y),
                            Vec2::splat(ROW_ART),
                        );
                        let (fill, ink) = folder_plate(&palette);
                        ui.painter().rect_filled(plate, native_card_radius(2), fill);
                        let (glyph, size) = folder_glyph(*collapsed);
                        glyph.image(ink, size).paint_at(
                            ui,
                            Rect::from_center_size(plate.center(), Vec2::splat(size)),
                        );
                        let text_left = plate.right() + 12.0;
                        let text_right = (rect.right() - LIBRARY_ITEM_PADDING)
                            .min(ui.clip_rect().right() - LIBRARY_ITEM_PADDING)
                            .max(text_left);
                        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                            pos2(text_left, rect.top()),
                            pos2(text_right, rect.bottom()),
                        ));
                        super::plugin_dom::library_row_text(
                            library_line(text_left, text_right, rect.center().y - 9.0, 20.0),
                            library_line(text_left, text_right, rect.center().y + 10.0, 16.0),
                        );
                        paint_ellipsized_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y - 9.0,
                            &name,
                            name_font(theme::medium(14.0), 500),
                            name_color,
                        );
                        paint_ellipsized_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y + 10.0,
                            &subtitle,
                            theme::regular(12.5),
                            subtitle_color,
                        );
                    } else {
                        let cover_rect = Rect::from_center_size(
                            pos2(
                                rect.left() + LIBRARY_ITEM_PADDING + indent + ROW_ART / 2.0,
                                rect.center().y,
                            ),
                            Vec2::splat(ROW_ART),
                        );
                        if entry.liked {
                            liked_cover(ui, cover_rect, f32::from(native_card_radius(2).nw));
                        } else {
                            super::widgets::paint_thumbnail(
                                ui,
                                &palette,
                                entry.image.as_deref(),
                                cover_rect,
                                if entry.round { ROW_ART / 2.0 } else { 2.0 },
                                if entry.round { Icon::User } else { Icon::Music },
                                Some(app.backend.art()),
                            );
                        }
                        let text_left = cover_rect.right() + 12.0;
                        let text_right = (rect.right()
                            - if playing || pinned {
                                28.0
                            } else {
                                LIBRARY_ITEM_PADDING
                            })
                        .min(ui.clip_rect().right() - LIBRARY_ITEM_PADDING)
                        .max(text_left);
                        let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                            pos2(text_left, rect.top()),
                            pos2(text_right, rect.bottom()),
                        ));
                        // Title 14/20 and subtitle 12/16 stacked in the
                        // 36-point box beside the cover.
                        super::plugin_dom::library_row_text(
                            library_line(text_left, text_right, rect.center().y - 8.0, 20.0),
                            library_line(text_left, text_right, rect.center().y + 10.0, 16.0),
                        );
                        paint_ellipsized_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y - 8.0,
                            &name,
                            name_font(theme::semibold(14.0), 600),
                            name_color,
                        );
                        paint_ellipsized_line(
                            &painter,
                            text_left,
                            text_right,
                            rect.center().y + 10.0,
                            &subtitle,
                            theme::regular(12.0),
                            subtitle_color,
                        );
                        // Hovering the art offers to play right from here.
                        cover_took_click = cover_play_button(
                            app, ui, entry, index, cover_rect, &response, current,
                        );
                    }
                    if playing {
                        let icon_rect = Rect::from_center_size(
                            pos2(rect.right() - 16.0, rect.center().y),
                            Vec2::splat(16.0),
                        );
                        Icon::Volume2
                            .image(playing_name, 16.0)
                            .paint_at(ui, icon_rect);
                    } else if pinned {
                        let icon_rect = Rect::from_center_size(
                            pos2(rect.right() - 16.0, rect.center().y),
                            Vec2::splat(13.0),
                        );
                        Icon::Pin
                            .image(palette.secondary, 13.0)
                            .paint_at(ui, icon_rect);
                    }
                    // A folder a dragged playlist would go into.
                    if entry.folder.is_some()
                        && egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx())
                        && response.contains_pointer()
                    {
                        ui.painter().rect_stroke(
                            rect,
                            card_radius,
                            egui::Stroke::new(2.0, palette.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // Rows that cannot take the song step back a little.
                    if dragging_song && !droppable {
                        ui.painter().rect_filled(
                            rect,
                            card_radius,
                            palette.panel.gamma_multiply(0.5),
                        );
                    }
                }
                finish_entry_interaction(
                    app,
                    ui,
                    &response,
                    entry,
                    cover_took_click,
                    custom_order,
                    true,
                );
            });
            if let Some(slot) = reorder_slot {
                // A line in the gap the rows opened, so the eye lands
                // where the row will.
                let y = list_top + slot as f32 * row_height;
                ui.painter().hline(
                    ui.max_rect().x_range().shrink(6.0),
                    y,
                    egui::Stroke::new(2.0, palette.accent),
                );
                if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
                    && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
                {
                    if filter == Filter::Playlists {
                        drop_playlist_row(app, &entries, pinned_rows, slot, &drag.uri);
                    } else {
                        drop_row(app, &entries, pinned_rows, slot, &drag.uri);
                    }
                }
            }
            if let Some(page) = more_page {
                super::widgets::load_more_when_near_end(ui, app, page, true);
            }
        },
    );
    if let Some(prev) = prev_scroll_style {
        *ui.style_mut() = (*prev).clone();
    }
}

const EXPANDED_ART_GAP: f32 = 10.0;
const LIBRARY_ITEM_PADDING: f32 = 8.0;

/// A folder row's plate and its glyph's ink: TIDAL's `._thumbnail_` (#1c1c1c)
/// and `._fallbackIcon_` (white at 35 %).
fn folder_plate(palette: &Palette) -> (egui::Color32, egui::Color32) {
    if palette.tidal_dark() {
        (
            egui::Color32::from_rgb(28, 28, 28),
            egui::Color32::from_white_alpha(89),
        )
    } else {
        (palette.surface, palette.secondary)
    }
}

/// A folder row's glyph and its size: TIDAL's folder, 32 points, while
/// rolled up.
fn folder_glyph(collapsed: bool) -> (Icon, f32) {
    if collapsed {
        (Icon::Folder, 32.0)
    } else {
        (Icon::ChevronDown, 16.0)
    }
}
/// The cover of a list row.
const ROW_ART: f32 = 36.0;
const GRID_MIN_CARD_WIDTH: f32 = 108.0;
const GRID_MAX_COLUMNS: usize = 4;
const GRID_TEXT_HEIGHT: f32 = 44.0;

#[derive(Clone, Copy)]
struct GridLayout {
    columns: usize,
    card_width: f32,
    card_height: f32,
    row_height: f32,
}

fn grid_layout(width: f32) -> GridLayout {
    let columns = ((width / GRID_MIN_CARD_WIDTH).floor() as usize).clamp(2, GRID_MAX_COLUMNS);
    let card_width = (width / columns as f32).max(1.0);
    let card_height = card_width + GRID_TEXT_HEIGHT;
    GridLayout {
        columns,
        card_width,
        card_height,
        row_height: card_height,
    }
}

/// Paints one line of text vertically centered on `y` within `left..=right`,
/// truncating cleanly with an ellipsis when wider than the column instead of
/// hard-clipping the final glyph (e.g. inside narrowed floating sidebars).
fn paint_ellipsized_line(
    painter: &egui::Painter,
    left: f32,
    right: f32,
    y: f32,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let width = (right - left).max(0.0);
    if width <= 1.0 || text.is_empty() {
        return;
    }
    let galley = crate::bidi::layout(
        painter,
        text,
        font,
        color,
        width,
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    let top = y - galley.size().y * 0.5;
    let rect = Rect::from_min_max(pos2(left, top), pos2(right, top + galley.size().y));
    painter.galley(crate::bidi::galley_pos(rect, &galley), galley, color);
}

fn paint_grid_text(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let galley = crate::bidi::layout(
        ui.painter(),
        text,
        font,
        color,
        rect.width(),
        1,
        Some(crate::bidi::ELLIPSIS),
    );
    ui.painter()
        .galley(crate::bidi::galley_pos(rect, &galley), galley, color);
}

fn grid_reorder_slot(
    pointer: egui::Pos2,
    origin: egui::Pos2,
    layout: GridLayout,
    count: usize,
) -> usize {
    let row = ((pointer.y - origin.y) / layout.row_height)
        .floor()
        .max(0.0) as usize;
    let column = ((pointer.x - origin.x) / layout.card_width)
        .floor()
        .max(0.0)
        .min((layout.columns - 1) as f32) as usize;
    let after = pointer.x - origin.x - column as f32 * layout.card_width > layout.card_width / 2.0;
    (row * layout.columns + column + usize::from(after)).min(count)
}

fn library_grid(
    app: &mut App,
    ui: &mut egui::Ui,
    entries: &[Entry],
    filter: Filter,
    custom_order: bool,
    pinned_rows: usize,
    grid_art: Option<Rect>,
) {
    if entries.is_empty() {
        return;
    }
    let palette = app.palette;
    let pins = app.settings.library_pins();
    let playing_context = app.playing_context_uri();
    let context_playing = app.believed_playing();
    let playing_name = palette.playing_name(super::player_bar::playing_quality(app));
    let current_page = app.page().clone();
    let layout = grid_layout(ui.available_width());
    let origin = ui.cursor().min;
    let pointer = ui.ctx().pointer_latest_pos().filter(|pos| {
        ui.clip_rect().contains(*pos)
            && ui.rect_contains_pointer(ui.clip_rect())
            && !grid_art.is_some_and(|art| art.contains(*pos))
    });
    let dragging_song = dragging_item(ui.ctx());
    let dragged_context = egui::DragAndDrop::payload::<DragContext>(ui.ctx());
    let reordering = egui::DragAndDrop::has_payload_of_type::<DragEntry>(ui.ctx());
    let reorder_slot = reordering
        .then_some(pointer)
        .flatten()
        .map(|pointer| grid_reorder_slot(pointer, origin, layout, entries.len()));
    let row_count = entries.len().div_ceil(layout.columns);
    let grid_id = ui.unique_id().with("library-grid");

    super::widgets::virtual_rows(ui, row_count, layout.row_height, |ui, row| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let start = row * layout.columns;
            let end = (start + layout.columns).min(entries.len());
            for index in start..end {
                let entry = &entries[index];
                want_creator(app, entry);
                let entry_id = (
                    entry.ordering_key(),
                    entry.liked,
                    entry.folder.as_ref().map(|(id, _, _)| id.as_str()),
                );
                ui.scope_builder(egui::UiBuilder::new().id(grid_id.with(entry_id)), |ui| {
                    let active = entry.folder.is_none() && entry.page == current_page;
                    let playing_here = entry_is_playing_context(entry, playing_context.as_deref());
                    let playing = context_playing && playing_here;
                    let pinned = pins.iter().any(|key| key == entry.ordering_key());
                    let droppable = accepts_drop(entry, dragged_context.as_deref());
                    let (rect, response) = ui.allocate_exact_size(
                        vec2(layout.card_width, layout.card_height),
                        Sense::click_and_drag(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            ui.is_enabled(),
                            active,
                            if let Some((_, collapsed, _)) = &entry.folder {
                                app.locale.folder_state_label(&entry.name, *collapsed)
                            } else {
                                entry.name.clone()
                            },
                        )
                    });
                    let cover_rect = Rect::from_min_size(
                        rect.min + Vec2::splat(LIBRARY_ITEM_PADDING),
                        Vec2::splat(layout.card_width - LIBRARY_ITEM_PADDING * 2.0),
                    );
                    let mut cover_took_click = false;
                    if ui.is_rect_visible(rect) {
                        let grid_radius = native_card_radius(6);
                        if active {
                            ui.painter().rect_filled(rect, grid_radius, palette.surface);
                        } else if response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                grid_radius,
                                palette.surface_hover.gamma_multiply(0.6),
                            );
                        }
                        if entry.liked {
                            liked_cover(ui, cover_rect, f32::from(grid_radius.nw));
                        } else if entry.folder.is_some() {
                            ui.painter()
                                .rect_filled(cover_rect, grid_radius, palette.surface);
                            Icon::Library
                                .image(palette.secondary, layout.card_width * 0.3)
                                .paint_at(
                                    ui,
                                    Rect::from_center_size(
                                        cover_rect.center(),
                                        Vec2::splat(layout.card_width * 0.3),
                                    ),
                                );
                        } else {
                            super::widgets::paint_cover(
                                ui,
                                &palette,
                                entry.grid_image.as_deref().or(entry.image.as_deref()),
                                cover_rect,
                                if entry.round {
                                    layout.card_width / 2.0
                                } else {
                                    6.0
                                },
                                if entry.round { Icon::User } else { Icon::Music },
                                Some(app.backend.art()),
                            );
                        }

                        cover_took_click =
                            grid_play_button(app, ui, entry, cover_rect, &response, playing_here);

                        let text_left = rect.left() + LIBRARY_ITEM_PADDING;
                        let text_width = (rect.width() - LIBRARY_ITEM_PADDING * 2.0).max(0.0);
                        paint_grid_text(
                            ui,
                            Rect::from_min_size(
                                pos2(text_left, cover_rect.bottom() + 4.0),
                                vec2(text_width, 18.0),
                            ),
                            &entry.name,
                            theme::medium(13.5),
                            if playing { playing_name } else { palette.text },
                        );
                        paint_grid_text(
                            ui,
                            Rect::from_min_size(
                                pos2(text_left, cover_rect.bottom() + 23.0),
                                vec2(text_width, 17.0),
                            ),
                            &entry.grid_subtitle,
                            theme::regular(12.0),
                            palette.secondary,
                        );

                        if pinned {
                            let pin_rect = grid_pin_rect(cover_rect);
                            ui.painter().circle_filled(
                                pin_rect.center(),
                                pin_rect.width() / 2.0,
                                egui::Color32::from_black_alpha(170),
                            );
                            Icon::Pin.image(egui::Color32::WHITE, 12.0).paint_at(
                                ui,
                                Rect::from_center_size(pin_rect.center(), Vec2::splat(12.0)),
                            );
                        }
                        if dragging_song && !droppable {
                            ui.painter().rect_filled(
                                rect,
                                grid_radius,
                                palette.panel.gamma_multiply(0.5),
                            );
                        } else if dragging_song
                            && droppable
                            && pointer.is_some_and(|pos| rect.contains(pos))
                        {
                            ui.painter().rect_stroke(
                                cover_rect,
                                grid_radius,
                                egui::Stroke::new(2.0, palette.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if reorder_slot == Some(index) {
                            ui.painter().vline(
                                rect.left(),
                                rect.y_range(),
                                egui::Stroke::new(2.0, palette.accent),
                            );
                        }
                        if index + 1 == entries.len() && reorder_slot == Some(entries.len()) {
                            ui.painter().vline(
                                rect.right(),
                                rect.y_range(),
                                egui::Stroke::new(2.0, palette.accent),
                            );
                        }
                    }

                    finish_entry_interaction(
                        app,
                        ui,
                        &response,
                        entry,
                        cover_took_click,
                        custom_order,
                        pointer.is_some(),
                    );
                });
            }
        });
    });

    if let Some(slot) = reorder_slot
        && ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
        && let Some(drag) = egui::DragAndDrop::take_payload::<DragEntry>(ui.ctx())
    {
        if filter == Filter::Playlists {
            drop_playlist_row(app, entries, pinned_rows, slot, &drag.uri);
        } else {
            drop_row(app, entries, pinned_rows, slot, &drag.uri);
        }
    }
}

fn entry_menu(app: &mut App, response: &egui::Response, entry: &Entry, custom_order: bool) {
    if !entry.uri.is_empty() {
        super::widgets::show_context_menu(response, None, app.palette, |ui| {
            let owned_playlist = entry
                .owned
                .then_some(entry.playlist_index)
                .flatten()
                .and_then(|index| {
                    app.library
                        .playlists
                        .get()
                        .and_then(|list| list.get(index))
                        .cloned()
                });
            super::widgets::context_menu_items(
                ui,
                app,
                &entry.uri,
                &entry.name,
                owned_playlist.as_ref(),
            );
            pin_menu(app, ui, entry.ordering_key());
            if custom_order
                && super::widgets::menu_item(
                    ui,
                    &app.palette,
                    Some(Icon::Clock),
                    &gettext(app.locale, "Sort by recently played"),
                )
            {
                app.actions.push(Action::SetLibrarySort {
                    shelf: Filter::Playlists,
                    sort: LibrarySort::RecentlyPlayed,
                });
            }
        });
    } else if let Some((folder_id, _, _)) = &entry.folder {
        super::widgets::show_context_menu(response, None, app.palette, |ui| {
            ui.set_min_width(super::menus::MENU_WIDTH);
            ui.set_max_width(super::menus::MENU_WIDTH);
            if super::widgets::menu_item(
                ui,
                &app.palette,
                Some(Icon::Pencil),
                &gettext(app.locale, "Rename"),
            ) {
                app.actions.push(Action::ShowDialog(Dialog::FolderName {
                    id: Some(folder_id.clone()),
                    name: entry.name.clone(),
                    move_playlist: None,
                }));
            }
            if super::widgets::menu_item(
                ui,
                &app.palette,
                Some(Icon::Trash),
                &gettext(app.locale, "Delete folder"),
            ) {
                app.actions.push(Action::DeleteFolder(folder_id.clone()));
            }
        });
    } else if entry.liked {
        super::widgets::show_context_menu(response, None, app.palette, |ui| {
            // The same width as every other menu; without it the menu
            // stretches as wide as the window.
            ui.set_min_width(super::menus::MENU_WIDTH);
            ui.set_max_width(super::menus::MENU_WIDTH);
            if super::widgets::menu_item(
                ui,
                &app.palette,
                Some(Icon::Play),
                &gettext(app.locale, "Play now"),
            ) && app.user.is_some()
            {
                app.actions.push(Action::PlayContext {
                    uri: crate::settings::LIKED_SONGS_KEY.to_string(),
                    offset_uri: None,
                    offset_index: None,
                });
            }
            pin_menu(app, ui, entry.ordering_key());
        });
    }
}

fn pin_menu(app: &mut App, ui: &mut egui::Ui, key: &str) {
    let mut pins = app.settings.library_pins();
    let pinned = pins.iter().any(|held| held == key);
    let label = if pinned {
        gettext(app.locale, "Unpin")
    } else {
        gettext(app.locale, "Pin to top")
    };
    if super::widgets::menu_item(
        ui,
        &app.palette,
        Some(if pinned { Icon::PinOff } else { Icon::Pin }),
        &label,
    ) {
        if pinned {
            pins.retain(|held| held != key);
        } else {
            pins.push(key.to_string());
        }
        app.actions.push(Action::ArrangeLibrary {
            pinned: pins,
            playlist_order: None,
        });
    }
}

/// Drops within the pin block arrange pins. Below it, a drop unpins the
/// moved row and saves the full playlist arrangement at the chosen gap.
fn drop_playlist_row(app: &mut App, entries: &[Entry], pinned_rows: usize, slot: usize, key: &str) {
    if key != LIKED_SONGS_KEY
        && !app
            .library
            .playlists
            .get()
            .is_some_and(|playlists| playlists.iter().any(|playlist| playlist.uri == key))
    {
        return;
    }
    // A drop between rows of another folder, or at the top level, moves the
    // playlist there as well as placing it.
    if let Some(playlist_id) = playlist_id_of(key)
        && !app.library.folders.is_empty()
    {
        let current = app
            .library
            .folders
            .iter()
            .find(|folder| folder.playlist_ids.iter().any(|held| held == playlist_id))
            .map(|folder| folder.id.clone());
        let target = folder_at_slot(app, entries, slot);
        if current != target {
            app.actions.push(Action::MoveToFolder {
                playlist_id: playlist_id.to_string(),
                folder_id: target.clone(),
            });
            if target.is_some() {
                return;
            }
        } else if target.is_some() {
            // Folder contents keep TIDAL's order.
            return;
        }
    }
    let was_pinned = app.settings.library_pins().iter().any(|held| held == key);
    if slot < pinned_rows || (was_pinned && slot == pinned_rows) {
        drop_row(app, entries, pinned_rows, slot, key);
        return;
    }
    let mut pins = app.settings.library_pins();
    pins.retain(|held| held != key);
    let mut order = full_playlist_order(app);
    let anchor = entries
        .iter()
        .skip(slot)
        .find_map(|entry| {
            let held = entry.ordering_key();
            (!held.is_empty() && held != key).then_some(held)
        })
        .map(str::to_string);
    order.retain(|held| held != key);
    let at = anchor
        .and_then(|anchor| order.iter().position(|held| *held == anchor))
        .unwrap_or(order.len());
    order.insert(at, key.to_string());
    app.actions.push(Action::ArrangeLibrary {
        pinned: pins,
        playlist_order: Some(order),
    });
}

/// Every unpinned loaded playlist in the selected shelf order, including
/// rows hidden by a search or collapsed folder. A drag snapshots this
/// whole arrangement before applying its new local position.
fn full_playlist_order(app: &App) -> Vec<String> {
    let Some(playlists) = app.library.playlists.get() else {
        return Vec::new();
    };
    let mut entries: Vec<_> = playlists
        .iter()
        .enumerate()
        .map(|(index, playlist)| {
            playlist_entry(
                app.locale,
                playlist,
                index,
                app.user_id().unwrap_or(""),
                false,
                0,
                EntryArt::of(app),
            )
        })
        .collect();
    entries.push(liked_entry(app));
    order_entries(
        app,
        Filter::Playlists,
        selected_sort(app, Filter::Playlists),
        &mut entries,
    );
    let pins = app.settings.library_pins();
    entries
        .iter()
        .map(|entry| entry.ordering_key().to_string())
        .filter(|key| !pins.contains(key))
        .collect()
}

/// Reorders the pin block without disturbing pins on another shelf.
fn drop_row(app: &mut App, entries: &[Entry], pinned_rows: usize, slot: usize, key: &str) {
    let mut pins = app.settings.library_pins();
    pins.retain(|held| held != key);
    if slot <= pinned_rows {
        let anchor = entries[..pinned_rows]
            .iter()
            .skip(slot)
            .map(Entry::ordering_key)
            .find(|held| *held != key);
        let at = anchor
            .and_then(|anchor| pins.iter().position(|held| held == anchor))
            .unwrap_or(pins.len());
        pins.insert(at, key.to_string());
    }
    app.actions.push(Action::ArrangeLibrary {
        pinned: pins,
        playlist_order: None,
    });
}

/// The purple-to-blue Liked Songs tile.
pub fn liked_cover(ui: &egui::Ui, rect: Rect, radius: f32) {
    let texture_id = egui::Id::new("liked-cover-gradient");
    let texture = ui
        .data(|data| data.get_temp::<egui::TextureHandle>(texture_id))
        .unwrap_or_else(|| {
            let size = 64;
            let lerp = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t) as u8;
            let top_left = [0x45, 0x0a, 0xf5];
            let top_right = [0x6a, 0x3a, 0xe8];
            let bottom_left = [0x8e, 0x9f, 0xe5];
            let bottom_right = [0xc4, 0xef, 0xd9];
            let pixels = (0..size)
                .flat_map(|y| {
                    let y = y as f32 / (size - 1) as f32;
                    (0..size).map(move |x| {
                        let x = x as f32 / (size - 1) as f32;
                        egui::Color32::from_rgb(
                            lerp(
                                lerp(top_left[0], top_right[0], x),
                                lerp(bottom_left[0], bottom_right[0], x),
                                y,
                            ),
                            lerp(
                                lerp(top_left[1], top_right[1], x),
                                lerp(bottom_left[1], bottom_right[1], x),
                                y,
                            ),
                            lerp(
                                lerp(top_left[2], top_right[2], x),
                                lerp(bottom_left[2], bottom_right[2], x),
                                y,
                            ),
                        )
                    })
                })
                .collect();
            let texture = ui.ctx().load_texture(
                "liked-cover-gradient",
                egui::ColorImage::new([size, size], pixels),
                egui::TextureOptions::LINEAR,
            );
            ui.data_mut(|data| data.insert_temp(texture_id, texture.clone()));
            texture
        });
    egui::Image::new(&texture)
        .corner_radius(CornerRadius::same(radius.min(127.0) as u8))
        .paint_at(ui, rect);
    let size = rect.width() * 0.45;
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
    Icon::HeartFilled
        .image(egui::Color32::WHITE, size)
        .paint_at(ui, icon_rect);
}

#[cfg(all(test, feature = "demo"))]
mod ordering_tests {
    use super::*;
    use crate::api::models::Playlist;
    use crate::settings::Settings;

    const TEST_ART: EntryArt = EntryArt { row: 64, grid: 300 };

    /// Create an isolated demo application with deliberately nonalphabetical rows
    /// and known recent plays so ordering tests can distinguish each sort mode.
    fn app(name: &str) -> App {
        let root =
            std::env::temp_dir().join(format!("tidalfast-order-{name}-{}", std::process::id()));
        let mut app = App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        crate::demo::populate(&mut app);
        app.library.playlists = Loadable::Loaded(
            [
                ("a", "Zebra"),
                ("b", "Alpha"),
                ("c", "alpha"),
                ("d", "Beta"),
            ]
            .into_iter()
            .map(|(id, name)| Playlist {
                id: id.into(),
                name: name.into(),
                uri: format!("tidal:playlist:{id}"),
                ..Default::default()
            })
            .collect(),
        );
        app.recent_contexts = vec![uri("d"), uri("a")];
        app
    }

    fn folder(id: &str, name: &str, playlists: &[&str]) -> crate::api::models::PlaylistFolder {
        crate::api::models::PlaylistFolder {
            id: id.into(),
            name: name.into(),
            parent_id: None,
            playlist_ids: playlists.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn grouped(app: &App) -> Vec<(String, u8)> {
        let mut entries = Vec::new();
        playlist_rows(app, LibrarySort::Library, "", &mut entries);
        entries.retain(|entry| !entry.liked);
        group_folders(app, &mut entries, 0);
        entries
            .iter()
            .map(|entry| (entry.name.clone(), entry.depth))
            .collect()
    }

    #[test]
    fn a_rolled_up_folder_row_is_tidals_plate_and_glyph() {
        use egui::Color32;
        assert_eq!(
            folder_plate(&Palette::dark()),
            (Color32::from_rgb(28, 28, 28), Color32::from_white_alpha(89))
        );
        assert_eq!(folder_glyph(true).1, 32.0);
        assert!(matches!(folder_glyph(true).0, Icon::Folder));
        assert!(matches!(folder_glyph(false).0, Icon::ChevronDown));
        let svg = include_str!("../../assets/icons/sidebar-folder.svg");
        assert!(svg.contains("M9.457 4.004A7 7 0 0 0 9.133 4H5.24"));
    }

    #[test]
    fn folders_hold_their_playlists_and_roll_up() {
        let mut app = app("folders-group");
        app.library.folders = vec![folder("f1", "Road trip", &["b", "d"])];
        assert_eq!(
            grouped(&app),
            [
                ("Road trip".to_string(), 0),
                ("Alpha".to_string(), 1),
                ("Beta".to_string(), 1),
                ("Zebra".to_string(), 0),
                ("alpha".to_string(), 0),
            ]
        );
        app.settings.collapsed_folders = vec!["f1".into()];
        assert_eq!(
            grouped(&app),
            [
                ("Road trip".to_string(), 0),
                ("Zebra".to_string(), 0),
                ("alpha".to_string(), 0)
            ],
            "a rolled-up folder hides its playlists, not the others"
        );
        app.backend.shutdown();
    }

    #[test]
    fn a_drop_before_a_folders_playlist_lands_in_that_folder() {
        let mut app = app("folders-slot");
        app.library.folders = vec![folder("f1", "Road trip", &["b", "d"])];
        let mut entries = Vec::new();
        playlist_rows(&app, LibrarySort::Library, "", &mut entries);
        entries.retain(|entry| !entry.liked);
        group_folders(&app, &mut entries, 0);
        // Rows: folder, Alpha, Beta, Zebra, alpha.
        assert_eq!(folder_at_slot(&app, &entries, 2).as_deref(), Some("f1"));
        assert_eq!(
            folder_at_slot(&app, &entries, 3),
            None,
            "after the folder's last row"
        );
        assert_eq!(folder_at_slot(&app, &entries, 5), None);
        // Dragging a folder's playlist out to the top level moves it.
        drop_playlist_row(&mut app, &entries, 0, 4, &uri("b"));
        assert!(matches!(
            app.actions.first(),
            Some(Action::MoveToFolder { playlist_id, folder_id: None }) if playlist_id == "b"
        ));
        app.actions.clear();
        // And dropping a top-level playlist between folder rows moves it in.
        drop_playlist_row(&mut app, &entries, 0, 2, &uri("a"));
        assert!(matches!(
            app.actions.first(),
            Some(Action::MoveToFolder { playlist_id, folder_id: Some(folder) })
                if playlist_id == "a" && folder == "f1"
        ));
        app.backend.shutdown();
    }

    /// Drain queued UI actions through the real handler before checking the
    /// resulting saved order, pin state, or filter preference.
    fn apply_actions(app: &mut App) {
        for action in std::mem::take(&mut app.actions) {
            app.apply(action, &egui::Context::default());
        }
    }

    /// Give a fixture playlist the same URI key used by saved order and pins.
    fn uri(id: &str) -> String {
        format!("tidal:playlist:{id}")
    }

    /// Project every fixture playlist as a flat row, retaining its library index
    /// and leaving ownership and edit permissions disabled for ordering-only tests.
    fn rows(app: &App) -> Vec<Entry> {
        app.library
            .playlists
            .get()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, playlist)| {
                playlist_entry(Locale::English, playlist, index, "", false, 0, TEST_ART)
            })
            .collect()
    }

    /// Extract compact playlist IDs in display order for assertions.
    /// Liked Songs has an empty URI, so its position is represented by an empty ID.
    fn ids(entries: &[Entry]) -> Vec<&str> {
        entries
            .iter()
            .map(|entry| entry.uri.rsplit(':').next().unwrap())
            .collect()
    }

    /// Build a mixed library with two owned playlists, a foreign collaborative
    /// playlist, and an unknown owner, retaining their original library indices.
    fn ownership_app(name: &str) -> App {
        let mut app = app(name);
        let id = app.user_id().unwrap().to_string();
        let playlists = app.library.playlists.get_mut().unwrap();
        playlists[0].owner.id = Some(id.clone());
        playlists[1].owner.id = Some("someone-else".into());
        playlists[1].collaborative = true;
        playlists[2].owner.id = Some(id);
        // The last playlist has no known owner.
        app
    }

    /// Run the production playlist projection and ordering together so assertions
    /// observe the same filtered, sorted, and pinned rows as the sidebar.
    fn projected(app: &App, needle: &str) -> Vec<Entry> {
        let mut entries = Vec::new();
        playlist_rows(
            app,
            selected_sort(app, Filter::Playlists),
            needle,
            &mut entries,
        );
        order_entries(
            app,
            Filter::Playlists,
            selected_sort(app, Filter::Playlists),
            &mut entries,
        );
        entries
    }

    /// Verify that ownership filtering composes with search and pins while
    /// retaining source indices, sort selection, and the saved local arrangement.
    #[test]
    fn by_you_uses_account_ownership_and_composes_with_search_sort_and_pins() {
        let mut app = ownership_app("by-you");
        app.settings.sidebar_order = [uri("b"), uri("c"), uri("a"), uri("d")].to_vec();
        app.settings.pinned_contexts = [uri("b"), uri("a")].to_vec();
        app.apply(Action::SetLibraryByYou(true), &egui::Context::default());
        let entries = projected(&app, "");
        assert!(entries.iter().any(|entry| entry.liked));
        assert_eq!(
            ids(&entries)
                .into_iter()
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.uri == uri("c"))
                .unwrap()
                .playlist_index,
            Some(2)
        );
        assert_eq!(ids(&projected(&app, "alpha")), ["c"]);
        assert!(projected(&app, "no match").is_empty());
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(ids(&projected(&app, "alpha")), ["c"]);
        app.settings.pinned_contexts.clear();
        let named = projected(&app, "");
        assert_eq!(
            named
                .iter()
                .filter(|entry| !entry.liked)
                .map(|entry| entry.uri.as_str())
                .collect::<Vec<_>>(),
            [uri("c"), uri("a")]
        );
        app.apply(Action::SetLibraryByYou(false), &egui::Context::default());
        assert_eq!(projected(&app, "").len(), 5);
        assert_eq!(
            app.settings.sidebar_order,
            [uri("b"), uri("c"), uri("a"), uri("d")]
        );
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Name);
        app.backend.shutdown();
    }

    /// Ensure changing accounts reevaluates ownership and that missing or empty
    /// account identities never match playlists whose owners are unknown.
    #[test]
    fn by_you_rechecks_ownership_after_account_changes_and_keeps_missing_owners_out() {
        let mut app = ownership_app("by-you-account");
        app.settings.library_by_you = true;
        app.user.as_mut().unwrap().id = "someone-else".into();
        assert_eq!(ids(&projected(&app, "alpha")), ["b"]);
        app.user = None;
        assert!(projected(&app, "").iter().all(|entry| entry.liked));
        app.library.playlists.get_mut().unwrap()[3].owner.id = Some(String::new());
        assert!(projected(&app, "beta").is_empty());
        app.backend.shutdown();
    }

    /// Check that pre-filter settings load with By You disabled and an enabled
    /// preference survives serialization without requiring a settings migration.
    #[test]
    fn by_you_defaults_off_in_older_settings_and_round_trips() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.library_by_you);
        settings.library_by_you = true;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(restored.library_by_you);
    }

    #[test]
    fn grid_cards_use_smaller_art_than_page_headers() {
        let images = [64, 300, 640]
            .map(|width| crate::api::models::Image {
                url: width.to_string(),
                width: Some(width),
                height: Some(width),
            })
            .to_vec();
        let playlist = Playlist {
            images: images.clone(),
            ..Default::default()
        };
        let entry = playlist_entry(Locale::English, &playlist, 0, "", false, 0, TEST_ART);
        assert_eq!(entry.image.as_deref(), Some("64"));
        assert_eq!(entry.grid_image.as_deref(), Some("300"));
        assert_eq!(pick_image(&images, 640), Some("640"));
    }

    #[test]
    fn library_grid_adds_columns_as_the_sidebar_grows() {
        let narrow = grid_layout(230.0);
        let medium = grid_layout(360.0);
        let wide = grid_layout(500.0);
        assert_eq!(narrow.columns, 2);
        assert_eq!(medium.columns, 3);
        assert_eq!(wide.columns, 4);
        for (width, layout) in [(230.0, narrow), (360.0, medium), (500.0, wide)] {
            let filled = layout.card_width * layout.columns as f32;
            assert!((filled - width).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn grid_pin_and_play_controls_keep_opposite_corners() {
        let cover = Rect::from_min_size(pos2(10.0, 20.0), Vec2::splat(GRID_MIN_CARD_WIDTH));
        let pin = grid_pin_rect(cover);
        let play = grid_play_rect(cover);
        assert!(pin.center().x < cover.center().x && pin.center().y < cover.center().y);
        assert!(play.center().x > cover.center().x && play.center().y > cover.center().y);
        assert!(!pin.intersects(play));
    }

    #[test]
    fn grid_drop_positions_follow_visual_row_order() {
        let layout = grid_layout(360.0);
        let origin = pos2(20.0, 40.0);
        assert_eq!(grid_reorder_slot(pos2(21.0, 41.0), origin, layout, 8), 0);
        assert_eq!(
            grid_reorder_slot(
                pos2(origin.x + layout.card_width, origin.y + 1.0),
                origin,
                layout,
                8,
            ),
            1
        );
        assert_eq!(
            grid_reorder_slot(
                pos2(origin.x + 1.0, origin.y + layout.row_height + 1.0),
                origin,
                layout,
                8,
            ),
            3
        );
    }

    #[test]
    fn name_and_recent_sorts_keep_pins_and_do_not_rewrite_library_data() {
        let mut app = app("sorts");
        let mut entries = rows(&app);
        order_entries(
            &app,
            Filter::Playlists,
            LibrarySort::RecentlyPlayed,
            &mut entries,
        );
        assert_eq!(ids(&entries), ["d", "a", "b", "c"]);
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        assert_eq!(ids(&entries), ["b", "c", "d", "a"]);
        app.settings.pinned_contexts = vec![uri("a")];
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        assert_eq!(ids(&entries), ["a", "b", "c", "d"]);
        assert_eq!(ids(&rows(&app)), ["a", "b", "c", "d"]);
        app.backend.shutdown();
    }

    /// Duplicate saved keys keep their first rank, while rows absent from
    /// the saved order keep their relative positions without changing source data.
    #[test]
    fn ranked_sorts_keep_first_duplicate_and_stable_order_for_missing_entries() {
        let mut app = app("ranked-sorts");
        app.settings.liked_songs_pinned = false;
        app.settings.pinned_contexts.clear();
        app.recent_contexts = ["c", "a", "c"].map(uri).to_vec();
        app.settings.sidebar_order = ["c", "a", "c"].map(uri).to_vec();

        for (sort, expected) in [
            (LibrarySort::RecentlyPlayed, ["c", "a", "b", "d"]),
            (LibrarySort::Local, ["b", "d", "c", "a"]),
            (LibrarySort::Tidal, ["a", "b", "c", "d"]),
        ] {
            let mut entries = rows(&app);
            order_entries(&app, Filter::Playlists, sort, &mut entries);
            assert_eq!(ids(&entries), expected, "{sort:?}");
        }

        app.settings.pinned_contexts = ["c", "a", "c"].map(uri).to_vec();
        let mut entries = rows(&app);
        order_entries(&app, Filter::Playlists, LibrarySort::Library, &mut entries);
        assert_eq!(ids(&entries), ["c", "a", "b", "d"]);
        assert_eq!(ids(&rows(&app)), ["a", "b", "c", "d"]);
        app.backend.shutdown();
    }

    #[test]
    fn switching_sort_and_filtered_drag_preserve_the_full_local_arrangement() {
        let mut app = app("saved");
        app.settings.sidebar_order = ["c", "a", "b", "d"].map(uri).to_vec();
        let saved = app.settings.sidebar_order.clone();
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(full_playlist_order(&app), ["b", "c", "d", "a"].map(uri));
        assert_eq!(app.settings.sidebar_order, saved);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Local);
        assert_eq!(
            full_playlist_order(&app),
            saved,
            "switching back restores the chosen local order"
        );
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        let filtered: Vec<_> = rows(&app)
            .into_iter()
            .filter(|row| row.uri == uri("c") || row.uri == uri("a"))
            .rev()
            .collect();
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        assert_eq!(
            selected_sort(&app, Filter::Playlists),
            LibrarySort::Local,
            "recreating a saved arrangement still leaves the automatic sort"
        );
        app.backend.shutdown();
    }

    #[test]
    fn unpinning_by_drop_keeps_the_drop_position() {
        let mut app = app("unpin-drop");
        app.settings.sidebar_order.clear();
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        app.settings.pinned_contexts = vec![uri("a")];
        let mut entries = rows(&app);
        order_entries(&app, Filter::Playlists, LibrarySort::Name, &mut entries);
        drop_playlist_row(&mut app, &entries, 1, 2, &uri("a"));
        apply_actions(&mut app);
        assert_eq!(app.settings.library_pins(), [LIKED_SONGS_KEY]);
        assert_eq!(app.settings.sidebar_order, ["b", "a", "c", "d"].map(uri));
        app.backend.shutdown();
    }

    #[test]
    fn added_sort_uses_actual_instants_and_keeps_missing_dates_last() {
        let mut app = app("dates");
        let mut entries = rows(&app);
        for (row, value) in entries.iter_mut().zip([
            Some("2026-09-09T09:00:00Z"),
            Some("2026-09-09T10:00:00+02:00"),
            None,
            Some("unknown"),
        ]) {
            row.added_at = saved_time(value);
        }
        entries.swap(0, 1);
        order_entries(
            &app,
            Filter::Albums,
            LibrarySort::RecentlyAdded,
            &mut entries,
        );
        assert_eq!(ids(&entries), ["a", "b", "c", "d"]);
        assert!(!LibrarySort::RecentlyAdded.supports(Filter::Playlists));
        assert!(!LibrarySort::RecentlyAdded.supports(Filter::Artists));
        assert!(LibrarySort::RecentlyAdded.supports(Filter::Mixes));
        app.backend.shutdown();
    }

    #[test]
    fn preferences_round_trip_and_new_playlists_still_precede_saved_order() {
        let mut app = app("migration");
        app.settings = serde_json::from_str(
            r#"{"sidebar_order":["tidal:playlist:c","tidal:playlist:a","tidal:playlist:b"]}"#,
        )
        .unwrap();
        assert_eq!(selected_sort(&app, Filter::Playlists), LibrarySort::Local);
        assert_eq!(selected_sort(&app, Filter::Albums), LibrarySort::Library);
        assert_eq!(full_playlist_order(&app), ["d", "c", "a", "b"].map(uri));
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Tidal);
        app.settings
            .library_sort
            .insert(Filter::Albums, LibrarySort::RecentlyAdded);
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&app.settings).unwrap()).unwrap();
        assert_eq!(restored, app.settings);
        app.backend.shutdown();
    }

    #[test]
    fn dropping_at_the_end_of_the_pin_block_keeps_the_item_pinned() {
        let mut app = app("pin-boundary");
        app.settings.pinned_contexts = [uri("d"), uri("a")].to_vec();
        let mut entries = rows(&app);
        entries.push(liked_entry(&app));
        order_entries(
            &app,
            Filter::Playlists,
            selected_sort(&app, Filter::Playlists),
            &mut entries,
        );

        drop_playlist_row(&mut app, &entries, 3, 3, LIKED_SONGS_KEY);
        apply_actions(&mut app);

        assert_eq!(
            app.settings.library_pins(),
            [uri("d"), uri("a"), LIKED_SONGS_KEY.into()]
        );
        app.backend.shutdown();
    }

    #[test]
    fn liked_songs_moves_among_pins_and_retains_its_local_position() {
        let mut app = app("liked-position");
        app.settings.pinned_contexts = [uri("d"), uri("a")].to_vec();
        let ordered = |app: &App| {
            let mut entries = rows(app);
            entries.push(liked_entry(app));
            order_entries(
                app,
                Filter::Playlists,
                selected_sort(app, Filter::Playlists),
                &mut entries,
            );
            entries
        };
        let entries = ordered(&app);
        assert_eq!(entries[0].ordering_key(), LIKED_SONGS_KEY);
        drop_playlist_row(&mut app, &entries, 3, 2, LIKED_SONGS_KEY);
        assert_eq!(
            app.settings.library_pins()[0],
            LIKED_SONGS_KEY,
            "the view only emits an action"
        );
        apply_actions(&mut app);
        assert_eq!(
            app.settings.library_pins(),
            [uri("d"), LIKED_SONGS_KEY.into(), uri("a")]
        );
        assert!(app.settings.sidebar_order.is_empty());
        let entries = ordered(&app);
        drop_playlist_row(&mut app, &entries, 3, 4, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert!(!app.settings.liked_songs_pinned);
        let saved = [uri("b"), LIKED_SONGS_KEY.into(), uri("c")];
        assert_eq!(full_playlist_order(&app), saved);
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Name);
        assert_eq!(
            full_playlist_order(&app),
            [uri("b"), uri("c"), LIKED_SONGS_KEY.into()]
        );
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Local);
        app.user.as_mut().unwrap().id = "another-account".into();
        app.settings =
            serde_json::from_str(&serde_json::to_string(&app.settings).unwrap()).unwrap();
        assert_eq!(
            full_playlist_order(&app),
            saved,
            "restart and account changes preserve the local placement"
        );
        let filtered: Vec<_> = ordered(&app)
            .into_iter()
            .filter(|entry| entry.uri == uri("c") || entry.uri == uri("b"))
            .collect();
        drop_playlist_row(&mut app, &filtered, 0, 0, &uri("c"));
        apply_actions(&mut app);
        assert_eq!(
            full_playlist_order(&app),
            [uri("c"), uri("b"), LIKED_SONGS_KEY.into()],
            "a hidden Liked Songs keeps its place in the full arrangement"
        );
        assert!(
            liked_entry(&app).uri.is_empty(),
            "the ordering key is never a TIDAL URI"
        );
        app.backend.shutdown();
    }

    #[test]
    fn unpinned_liked_songs_follows_recent_play_and_tidal_order() {
        let mut app = app("liked-sorts");
        app.settings.liked_songs_pinned = false;
        app.recent_contexts = vec![
            uri("a"),
            crate::settings::LIKED_SONGS_KEY.to_string(),
            uri("c"),
        ];
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::RecentlyPlayed);
        assert_eq!(
            full_playlist_order(&app),
            [
                uri("a"),
                LIKED_SONGS_KEY.into(),
                uri("c"),
                uri("b"),
                uri("d")
            ]
        );
        app.settings
            .library_sort
            .insert(Filter::Playlists, LibrarySort::Tidal);
        let mut entries = rows(&app);
        entries.insert(0, liked_entry(&app));
        order_entries(&app, Filter::Playlists, LibrarySort::Tidal, &mut entries);
        assert!(entries.last().unwrap().liked);
        assert_eq!(entries.last().unwrap().depth, 0);
        drop_playlist_row(&mut app, &entries, 0, 0, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert_eq!(
            full_playlist_order(&app),
            [
                LIKED_SONGS_KEY.into(),
                uri("a"),
                uri("b"),
                uri("c"),
                uri("d")
            ]
        );
        let mut entries = rows(&app);
        entries.push(liked_entry(&app));
        let end = entries.len();
        drop_playlist_row(&mut app, &entries, 0, end, LIKED_SONGS_KEY);
        apply_actions(&mut app);
        assert_eq!(full_playlist_order(&app).last().unwrap(), LIKED_SONGS_KEY);
        app.backend.shutdown();
    }
}

#[cfg(test)]
mod rail_tests {
    use super::*;

    /// A navigation row's fills under a theme are TIDAL's tokens, whatever
    /// the theme's colours are, as a library row's are: white at 15 % on the
    /// open row (Sunken Tidal's Collection row was the palette's own grey).
    #[test]
    fn a_navigation_rows_fills_are_tidals_under_a_theme() {
        use crate::ui::plugin_dom as pd;
        let mut palette = Palette::dark();
        palette.themed = true;
        palette.own_surfaces = false;
        pd::test_overlay(Some(crate::luna::dom::DomOverlay {
            version: 1,
            ..Default::default()
        }));
        let (hover, selected) = row_fills(&palette);
        let tidal = pd::library_row_fills().expect("Luna is on");
        pd::test_overlay(None);
        assert_eq!((hover, selected), tidal);
        assert_eq!(selected, egui::Color32::from_white_alpha(38));
    }

    /// Under a theme an idle navigation row is TIDAL's own white at 55 %
    /// (`--market-core-text-20-color` on its dark root), whatever the
    /// panel's words and second lines are; without one it keeps the
    /// palette's grey.
    #[test]
    fn idle_navigation_rows_keep_tidals_dim_words_under_a_theme() {
        let plain = Palette::dark();
        assert_eq!(idle_nav_ink(&plain, true), plain.secondary);
        let themed = Palette {
            themed: true,
            text: egui::Color32::WHITE,
            secondary: egui::Color32::from_white_alpha(179),
            ..plain
        };
        assert_eq!(
            idle_nav_ink(&themed, true),
            egui::Color32::from_white_alpha(140)
        );
        // TIDAL's own token, not a share of a dark panel's words.
        let dark_words = Palette {
            text: egui::Color32::from_rgb(2, 0, 14),
            ..themed
        };
        assert_eq!(
            idle_nav_ink(&dark_words, true),
            egui::Color32::from_white_alpha(140)
        );
    }

    /// tidal.com's collapsed sidebar: 72 wide, 40-wide navigation buttons
    /// 16 from the edge, 52-square playlist boxes 10 from it.
    #[test]
    fn the_rail_has_tidals_measurements() {
        assert_eq!(RAIL_WIDTH, 72.0);
        assert_eq!(RAIL_BUTTON_WIDTH, 40.0);
        assert_eq!((RAIL_WIDTH - RAIL_BUTTON_WIDTH) / 2.0, 16.0);
        assert_eq!(RAIL_ROW_BOX, 52.0);
        assert_eq!((RAIL_WIDTH - RAIL_ROW_BOX) / 2.0, 10.0);
    }

    struct NativeGuard;
    impl Drop for NativeGuard {
        fn drop(&mut self) {
            crate::native_theme::clear();
        }
    }

    #[test]
    fn native_light_theme_nav_ink_stays_high_contrast_even_on_dark_host() {
        let _guard = NativeGuard;
        let light_theme = crate::native_theme::presets::by_id("builtin:cotton-candy").unwrap();
        let resolved = crate::native_theme::resolve(light_theme, false, 1).unwrap();
        let palette = resolved.palette;
        let sidebar_bg = crate::native_theme::resolve::composite_over(
            resolved
                .region(crate::native_theme::RegionKind::Sidebar)
                .fill,
            palette.window,
        );
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));

        // Even if the host context is Dark (`dark_root == true`), nav inks on
        // a Light native theme must contrast >= 4.5:1 against the light sidebar.
        let idle = idle_nav_ink(&palette, true);
        let selected = selected_nav_ink(&palette, true);
        assert!(
            crate::native_theme::contrast_ratio(idle, sidebar_bg) >= 4.5,
            "idle ink {idle:?} must contrast against light sidebar {sidebar_bg:?}"
        );
        assert!(
            crate::native_theme::contrast_ratio(selected, sidebar_bg) >= 4.5,
            "selected ink {selected:?} must contrast against light sidebar {sidebar_bg:?}"
        );
        assert_eq!(
            row_fills(&palette),
            (palette.nav_hover(), palette.nav_selected())
        );
    }

    /// The app's divider over a theme's own right edge would hide it.
    #[test]
    fn a_themes_own_sidebar_edge_is_not_covered_by_the_divider() {
        use crate::native_theme::schema::{EdgeSpec, EdgesSpec};
        let _guard = NativeGuard;
        let lines = |edges: Option<EdgesSpec>| {
            let v = crate::native_theme::ThemeVariant {
                edges,
                ..crate::native_theme::ThemeVariant::default()
            };
            let resolved = crate::native_theme::resolve_variant("test:edge".into(), &v, true, 1);
            let palette = resolved.palette;
            crate::native_theme::clear();
            crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let edge = Rect::from_min_size(egui::Pos2::ZERO, vec2(240.0, 600.0));
                edge_line(ui, &palette, edge, None, None, true);
            });
            out.textures_delta.clear();
            out.shapes.len()
        };
        assert_eq!(lines(None), 1);
        let red = EdgeSpec {
            width: 1.0,
            color: egui::Color32::RED,
            sides: 2,
        };
        assert_eq!(
            lines(Some(EdgesSpec {
                sidebar: Some(red),
                ..EdgesSpec::default()
            })),
            0
        );
    }

    #[test]
    fn native_sharp_corners_yield_zero_nav_radius() {
        let _guard = NativeGuard;
        assert_eq!(native_nav_radius(12), CornerRadius::same(12));
        let mono = crate::native_theme::presets::by_id("builtin:monospace-terminal").unwrap();
        let resolved = crate::native_theme::resolve(mono, true, 1).unwrap();
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        assert_eq!(native_nav_radius(12), CornerRadius::ZERO);
        assert_eq!(native_card_radius(6), CornerRadius::ZERO);
    }

    fn demo_app(name: &str) -> (App, std::path::PathBuf) {
        let root = crate::paths::unique_test_dir(name);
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
        (app, root)
    }

    /// The room a theme leaves between its entries counts when the sidebar
    /// sees whether its navigation fits above the playlists.
    #[test]
    fn the_navigations_height_has_a_themes_gaps() {
        use crate::native_theme::boxes::{BoxesSpec, EntriesSpec};
        let _guard = NativeGuard;
        let (mut app, root) = demo_app("sidebar-gaps");
        for gap in [0.0, 8.0] {
            let look = crate::native_theme::ThemeVariant {
                boxes: BoxesSpec {
                    entries: Some(EntriesSpec {
                        gap,
                        ..EntriesSpec::default()
                    }),
                    ..BoxesSpec::default()
                },
                ..crate::native_theme::ThemeVariant::default()
            };
            let id = format!("test:gap-{gap}");
            let resolved = crate::native_theme::resolve_variant(id, &look, true, 1);
            crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
            for open in [false, true] {
                app.settings.collection_in_sidebar = open;
                let ctx = egui::Context::default();
                theme::install(&ctx);
                let mut taken = 0.0;
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let top = ui.cursor().top();
                    navigation_moved(&mut app, ui);
                    taken = ui.cursor().top() - top;
                });
                out.textures_delta.clear();
                let said = navigation_height(&app);
                assert!(
                    (taken - said).abs() < 2.0,
                    "{gap} {open}: {taken}, not {said}"
                );
            }
        }
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The cover is fixed over the foot of the grid. A see-through sidebar
    /// must not be filled a second time to hide the rows behind it, and the
    /// rows must still not show below the cover.
    #[test]
    fn a_see_through_sidebar_is_filled_once_behind_the_grid_art() {
        let _guard = NativeGuard;
        let (mut app, root) = demo_app("sidebar-grid-art");
        app.backend.set_offline(true);
        app.settings.sidebar_grid = true;
        app.settings.art_expanded = true;
        // Enough rows to run on behind the cover and past the window's end.
        app.library.playlists = Loadable::Loaded(
            (0..40)
                .map(|i| crate::api::models::Playlist {
                    id: format!("pl-{i}"),
                    name: format!("Playlist {i}"),
                    uri: format!("tidal:playlist:pl-{i}"),
                    ..Default::default()
                })
                .collect(),
        );
        assert!(has_expanded_art(&app));

        let mut variant = crate::native_theme::ThemeVariant::default();
        variant.regions.sidebar.fill = Some(egui::Color32::from_rgb(34, 51, 68));
        variant.regions.sidebar.opacity = 0.5;
        let resolved =
            crate::native_theme::resolve_variant("test:grid-art".into(), &variant, true, 1);
        let fill = resolved
            .region(crate::native_theme::RegionKind::Sidebar)
            .fill;
        assert!(fill.a() > 0 && fill.a() < 255);
        app.palette = resolved.palette;
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));

        fn paints(shape: &egui::Shape, fill: egui::Color32) -> usize {
            match shape {
                egui::Shape::Vec(v) => v.iter().map(|s| paints(s, fill)).sum(),
                egui::Shape::Rect(r) => usize::from(r.fill == fill),
                egui::Shape::Mesh(mesh) => {
                    usize::from(mesh.vertices.iter().any(|v| v.color == fill))
                }
                _ => 0,
            }
        }
        let mut behind = 0;
        // Window heights that put the cover's foot at different places in a row.
        for height in [740.0, 770.0, 800.0, 830.0, 860.0] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            pos2(0.0, 0.0),
                            vec2(1280.0, height),
                        )),
                        ..Default::default()
                    },
                    |ui| show(&mut app, ui),
                );
                output.textures_delta.clear();
                shapes = output.shapes;
            }
            let filled: usize = shapes.iter().map(|c| paints(&c.shape, fill)).sum();
            assert_eq!(filled, 1, "the sidebar's one fill, and no mask over it");

            // The foot of the cover: the panel's bottom less the gap under it.
            let foot = height - EXPANDED_ART_GAP;
            // What a grid tile draws there, no wider than half the sidebar.
            let tiles: Vec<_> = shapes
                .iter()
                .filter(|c| !matches!(c.shape, egui::Shape::LineSegment { .. }))
                .map(|c| (c.shape.visual_bounding_rect(), c.clip_rect))
                .filter(|(rect, _)| {
                    rect.is_positive() && rect.width() < 200.0 && rect.bottom() > foot + 0.5
                })
                .collect();
            behind += tiles.len();
            let below: Vec<_> = tiles
                .iter()
                .map(|(rect, clip)| rect.intersect(*clip))
                .filter(|seen| seen.is_positive() && seen.bottom() > foot + 0.5)
                .collect();
            assert!(below.is_empty(), "grid tiles below the cover: {below:?}");
        }
        assert!(behind > 0, "the grid runs on behind the cover");
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod nav_label_tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, HostOverride};

    /// TIDAL's collection lists Purchases before Save for Later, in the
    /// flyout and as sidebar rows; Downloaded is Tidalfast's and comes last.
    #[test]
    fn collection_pages_follow_tidals_order() {
        let pages: Vec<Page> = collection_items(crate::i18n::Locale::default())
            .into_iter()
            .map(|(_, _, page)| page)
            .collect();
        assert_eq!(
            pages,
            [
                Page::Mixes,
                Page::Playlists,
                Page::Albums,
                Page::LikedSongs,
                Page::Videos,
                Page::Artists,
                Page::Purchases,
                Page::SaveForLater,
                Page::Downloaded,
            ]
        );
    }

    /// A translation plugin (korean-translation) replaces the text of the
    /// navigation anchors; the native rows and the header pills show it.
    #[test]
    fn a_plugin_text_on_a_navigation_anchor_is_the_rows_label() {
        let native = || std::borrow::Cow::Borrowed("Explore");
        assert_eq!(nav_label("sidebar-explore", native()), "Explore");
        let mut overlay = DomOverlay::default();
        overlay.hosts.insert(
            crate::luna::dom_anchors::keys::sidebar_item("sidebar-explore"),
            HostOverride {
                text: Some("탐색".into()),
                ..HostOverride::default()
            },
        );
        overlay.hosts.insert(
            crate::luna::dom_anchors::keys::PAGE_PLAY_LABEL.into(),
            HostOverride {
                text: Some("재생".into()),
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(overlay));
        assert_eq!(nav_label("sidebar-explore", native()), "탐색");
        assert_eq!(nav_label("sidebar-music", "Music".into()), "Music");
        assert_eq!(super::super::plugin_dom::pill_label(true, "Play"), "재생");
        assert_eq!(
            super::super::plugin_dom::pill_label(false, "Shuffle"),
            "Shuffle"
        );
        super::super::plugin_dom::test_overlay(None);
    }

    /// The selected navigation row is painted with its anchor's whole look:
    /// a theme's inset glow and outer shadow on `._navigationItem_._selected_`
    /// (the cotton candy family's glowing pill) are drawn round its fill.
    /// Only the fill, corners and words were read, so the pill was flat.
    #[test]
    fn a_navigation_rows_glow_and_shadow_are_drawn() {
        use crate::luna::dom::Style;
        let shapes = |shadow: Option<&str>| {
            let mut overlay = DomOverlay {
                version: 7,
                ..DomOverlay::default()
            };
            overlay.hosts.insert(
                crate::luna::dom_anchors::keys::sidebar_item("sidebar-music"),
                HostOverride {
                    style: Style {
                        background_color: Some("rgb(250, 200, 240)".into()),
                        box_shadow: shadow.map(str::to_string),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            super::super::plugin_dom::test_overlay(Some(overlay));
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                nav_row(
                    ui,
                    &Palette::dark(),
                    "sidebar-music",
                    Icon::Music,
                    "Music",
                    true,
                    false,
                );
            });
            out.textures_delta.clear();
            super::super::plugin_dom::test_overlay(None);
            let pink = |c: egui::Color32| c.r() > 200 && c.g() < 230 && c.b() > 200;
            let fills = out
                .shapes
                .iter()
                .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if pink(r.fill)))
                .count();
            fn mesh_verts(shape: &egui::Shape) -> usize {
                match shape {
                    egui::Shape::Mesh(m) => m.vertices.len(),
                    egui::Shape::Vec(v) => v.iter().map(mesh_verts).sum(),
                    _ => 0,
                }
            }
            let verts: usize = out.shapes.iter().map(|c| mesh_verts(&c.shape)).sum();
            (out.shapes.len(), verts, fills)
        };
        let (flat, flat_verts, fills) = shapes(None);
        assert_eq!(fills, 1, "the theme's fill");
        let (glowing, glowing_verts, _) = shapes(Some("inset 0px 0px .9em rgb(255, 120, 220)"));
        assert!(
            glowing > flat && glowing_verts > flat_verts + 50,
            "inset glow: {flat} ({flat_verts}v) -> {glowing} ({glowing_verts}v)"
        );
        let (shadowed, shadowed_verts, _) = shapes(Some("0 0 1em rgba(0, 0, 0, .4)"));
        assert!(
            shadowed > flat && shadowed_verts > flat_verts + 100,
            "outer shadow: {flat} ({flat_verts}v) -> {shadowed} ({shadowed_verts}v)"
        );
    }

    /// A theme's `transform` on `._navigationItem_` (the cotton candy
    /// family's and Sugarcoat's `scale(.98) translateX(-.1em)`) scales the
    /// whole row about its `transform-origin`, its centre unless set, and
    /// moves it: its pill and its words, as Chromium draws a transformed
    /// box. The scale was read and never drawn, so the rows kept their full
    /// size and place.
    #[test]
    fn a_navigation_rows_scale_draws_the_row_and_its_words_smaller() {
        use crate::luna::dom::Style;
        let pink = |c: egui::Color32| c.r() > 200 && c.g() < 230 && c.b() > 200;
        let drawn = |transform: Option<&str>, origin: Option<&str>| {
            let mut overlay = DomOverlay {
                version: 5101,
                ..DomOverlay::default()
            };
            overlay.hosts.insert(
                crate::luna::dom_anchors::keys::sidebar_item("sidebar-music"),
                HostOverride {
                    style: Style {
                        background_color: Some("rgb(250, 200, 240)".into()),
                        transform: transform.map(str::to_string),
                        transform_origin: origin.map(str::to_string),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
            super::super::plugin_dom::test_overlay(Some(overlay));
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                nav_row(
                    ui,
                    &Palette::dark(),
                    "sidebar-music",
                    Icon::Music,
                    "Music",
                    true,
                    false,
                );
            });
            out.textures_delta.clear();
            super::super::plugin_dom::test_overlay(None);
            let pill = out
                .shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if pink(r.fill) => Some(r.rect),
                    _ => None,
                })
                .expect("the theme's fill");
            let words = out
                .shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Music" => {
                        Some(t.galley.rect.size())
                    }
                    _ => None,
                })
                .expect("the row's words");
            (pill, words)
        };
        let (own, own_words) = drawn(None, None);
        let (half, half_words) = drawn(Some("scale(.5)"), None);
        assert!(
            (half.width() - own.width() / 2.0).abs() < 0.5
                && (half.height() - own.height() / 2.0).abs() < 0.5,
            "half the size: {own:?} -> {half:?}"
        );
        assert!(
            (half.center() - own.center()).length() < 0.5,
            "about its centre: {own:?} -> {half:?}"
        );
        assert!(
            (half_words.x - own_words.x / 2.0).abs() < 1.0,
            "its words too: {own_words:?} -> {half_words:?}"
        );
        // The `scale` property, which the runtime folds into the transform,
        // and the corner `transform-origin` names.
        let (corner, _) = drawn(Some("scale(.5) translateX(0px)"), Some("left top"));
        assert!(
            (corner.min - own.min).length() < 0.5
                && (corner.width() - own.width() / 2.0).abs() < 0.5,
            "about its top left corner: {own:?} -> {corner:?}"
        );
        // A translation after the scale moves the row by the scaled
        // length, as a transform list applies (Sugarcoat's `scale(.98)
        // translateX(-.1em)`).
        let (moved, _) = drawn(Some("scale(.5) translateX(10px)"), None);
        assert!(
            (moved.center().x - own.center().x - 5.0).abs() < 0.5
                && (moved.width() - own.width() / 2.0).abs() < 0.5,
            "moved by half its translation: {own:?} -> {moved:?}"
        );
    }

    /// Collection's chevron is an icon: TIDAL paints it in its `fill` (the
    /// cotton candy family's `._navigationItem_ { ._icon_77f3f89 { fill:
    /// rgba(255, 255, 255, .831) } }`), which outweighs its `color`. The
    /// chevron took only a `color`, so a fill left it grey.
    #[test]
    fn collections_chevron_is_drawn_in_its_fill() {
        use crate::luna::dom::Style;
        let green = egui::Color32::from_rgb(10, 200, 100);
        let mut overlay = DomOverlay {
            version: 7,
            ..DomOverlay::default()
        };
        overlay.hosts.insert(
            crate::luna::dom_anchors::keys::sidebar_item_arrow("sidebar-collection-menu"),
            HostOverride {
                style: Style {
                    fill: Some("rgb(10, 200, 100)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(overlay));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            nav_row(
                ui,
                &Palette::dark(),
                "sidebar-collection-menu",
                Icon::Collection,
                "Collection",
                false,
                true,
            );
        });
        out.textures_delta.clear();
        super::super::plugin_dom::test_overlay(None);
        // The icons are textured rects tinted with their ink.
        let tinted = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Rect(r) => r.fill == green,
            egui::Shape::Mesh(m) => m.vertices.iter().any(|v| v.color == green),
            _ => false,
        });
        assert!(tinted, "the chevron in the theme's fill");
    }

    #[test]
    fn collections_chevron_contrasts_with_native_entry_pill() {
        use crate::native_theme::boxes::{BoxSpec, BoxesSpec, EntriesSpec};
        use crate::native_theme::resolve::{composite_over, contrast_ratio};
        use crate::native_theme::{
            self, BackgroundSpec, RegionGlassSpec, RegionsSpec, ThemeVariant,
        };
        use std::sync::Arc;

        struct Clean;
        impl Drop for Clean {
            fn drop(&mut self) {
                native_theme::clear();
            }
        }
        let _clean = Clean;

        let sidebar_bg = egui::Color32::from_rgb(16, 18, 28);
        let light_pill = egui::Color32::from_rgb(242, 236, 250);
        let pill_spec = BoxSpec {
            fill: Some(light_pill),
            ink: Some(egui::Color32::BLACK),
            radius: Some(12.0),
            ..BoxSpec::default()
        };
        let variant = ThemeVariant {
            background: BackgroundSpec::Solid(sidebar_bg),
            regions: RegionsSpec {
                sidebar: RegionGlassSpec {
                    fill: Some(sidebar_bg),
                    opacity: 1.0,
                    ..RegionGlassSpec::default()
                },
                ..RegionsSpec::default()
            },
            boxes: BoxesSpec {
                entries: Some(EntriesSpec {
                    idle: pill_spec,
                    hover: pill_spec,
                    open: pill_spec,
                    gap: 4.0,
                }),
                ..BoxesSpec::default()
            },
            ..ThemeVariant::default()
        };
        let resolved = native_theme::resolve_variant("test:chevron-pill".into(), &variant, true, 1);
        let palette =
            resolved.palette_on(native_theme::RegionKind::Sidebar, &resolved.palette, None);
        native_theme::set(Some(Arc::new(resolved)));

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let mut row_rect = Rect::NOTHING;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(240.0, 120.0))),
                ..Default::default()
            },
            |ui| {
                ui.set_width(240.0);
                row_rect = nav_row(
                    ui,
                    &palette,
                    "sidebar-collection-menu",
                    Icon::Collection,
                    "Collection",
                    true,
                    true,
                )
                .rect;
            },
        );
        out.textures_delta.clear();
        let pill_rect = Rect::from_min_max(
            pos2(row_rect.left() + 16.0, row_rect.top()),
            pos2(row_rect.right() - 16.0, row_rect.bottom()),
        );
        let chevron_center = pos2(pill_rect.right() - 16.0, pill_rect.center().y);
        let chevron_ink = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Rect(r)
                    if r.rect.contains(chevron_center)
                        && (r.rect.width() - 16.0).abs() <= 1.5
                        && (r.rect.height() - 16.0).abs() <= 1.5 =>
                {
                    Some(r.fill)
                }
                _ => None,
            })
            .expect("painted collection chevron");
        let shown = composite_over(chevron_ink, light_pill);
        let ratio = contrast_ratio(shown, light_pill);
        assert!(
            ratio >= 3.0,
            "collection chevron {chevron_ink:?} must contrast against light entry pill {light_pill:?}, got {ratio:.2}"
        );
    }
}

#[cfg(test)]
mod feed_counter_tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, HostOverride, Style};
    use crate::luna::dom_anchors::keys;

    fn app(name: &str, count: u32) -> App {
        let root = crate::paths::unique_test_dir(&format!("feed-counter-{name}"));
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
        let serial = app.feed_badge.feed_requested();
        app.feed_badge.feed_answered(serial, Some(count));
        app
    }

    /// One frame of the Feed row in a sidebar `width` wide: its shapes.
    fn feed_frame(app: &mut App, width: f32, rail: bool) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 40.0))),
                ..Default::default()
            },
            |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                feed_row(app, ui, &Palette::dark(), &Page::Home, rail);
            },
        );
        out.textures_delta.clear();
        fn flat(shape: &egui::Shape, into: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat(s, into)),
                other => into.push(other.clone()),
            }
        }
        let mut shapes = Vec::new();
        for clipped in &out.shapes {
            flat(&clipped.shape, &mut shapes);
        }
        shapes
    }

    fn counter_pill(shapes: &[egui::Shape]) -> Option<egui::epaint::RectShape> {
        shapes.iter().find_map(|shape| match shape {
            egui::Shape::Rect(r) if r.fill == FEED_COUNTER_FILL => Some(r.clone()),
            _ => None,
        })
    }

    fn text<'a>(shapes: &'a [egui::Shape], words: &str) -> Option<&'a egui::epaint::TextShape> {
        shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(t) if t.galley.job.text == words => Some(t),
            _ => None,
        })
    }

    /// TIDAL 2.46.0 at 1440 x 900: the Feed row 208 x 40 at 16, its
    /// counter 18 x 18, 8 in from the row's right end and centred on it,
    /// rgb(204, 0, 35) with the number white; nothing at 0.
    #[test]
    fn the_feed_row_draws_tidals_counter_with_the_number_and_none_at_zero() {
        let mut app = app("one", 1);
        let shapes = feed_frame(&mut app, 240.0, false);
        let pill = counter_pill(&shapes).expect("the counter's pill");
        assert_eq!(
            pill.rect,
            Rect::from_min_size(pos2(198.0, 11.0), vec2(18.0, 18.0))
        );
        assert_eq!(pill.corner_radius, CornerRadius::same(9));
        let number = text(&shapes, "1").expect("the number");
        let at = number.galley.rect.translate(number.pos.to_vec2()).center();
        assert!((at.x - pill.rect.center().x).abs() < 1.0, "{at:?}");
        assert!((at.y - pill.rect.center().y).abs() < 2.0, "{at:?}");
        assert_eq!(number.override_text_color, Some(egui::Color32::WHITE));
        assert_eq!(
            number.galley.job.sections[0].format.font_id,
            theme::regular(12.0)
        );
        app.backend.shutdown();

        // More than one digit widens the pill to the left.
        let mut app = super::feed_counter_tests::app("many", 128);
        let shapes = feed_frame(&mut app, 240.0, false);
        let pill = counter_pill(&shapes).expect("the counter's pill");
        assert_eq!(pill.rect.right(), 216.0);
        assert!(pill.rect.width() > 18.0, "{:?}", pill.rect);
        assert!(text(&shapes, "128").is_some());
        app.backend.shutdown();

        let mut app = super::feed_counter_tests::app("none", 0);
        let shapes = feed_frame(&mut app, 240.0, false);
        assert!(counter_pill(&shapes).is_none(), "no counter at 0");
        assert!(text(&shapes, "0").is_none());
        app.backend.shutdown();
    }

    /// The narrowed sidebar's counter (`_collapsed_f4061d3`): a 6-point dot,
    /// no number, 9 in from the button's top and right.
    #[test]
    fn the_rails_feed_button_has_tidals_dot() {
        let mut app = app("rail", 3);
        let shapes = feed_frame(&mut app, RAIL_WIDTH, true);
        let dot = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Circle(c) if c.fill == FEED_COUNTER_FILL => Some(*c),
                _ => None,
            })
            .expect("the dot");
        let button =
            Rect::from_center_size(pos2(RAIL_WIDTH / 2.0, 20.0), vec2(RAIL_BUTTON_WIDTH, 40.0));
        assert_eq!(dot.radius, 3.0);
        assert_eq!(dot.center, pos2(button.right() - 12.0, button.top() + 12.0));
        assert!(text(&shapes, "3").is_none(), "no number in the dot");
        app.backend.shutdown();
        let mut app = super::feed_counter_tests::app("rail-none", 0);
        let shapes = feed_frame(&mut app, RAIL_WIDTH, true);
        assert!(
            !shapes.iter().any(
                |shape| matches!(shape, egui::Shape::Circle(c) if c.fill == FEED_COUNTER_FILL)
            )
        );
        app.backend.shutdown();
    }

    /// The counter is TIDAL's span to plugins: noted where it is drawn with
    /// its number; words a plugin writes over it are drawn, a theme's fill
    /// for `._badgeCounter_` paints it, and hiding it (element-hider) hides
    /// it.
    #[test]
    fn plugins_see_the_counter_and_their_rules_reach_it() {
        // Each overlay its own version: a theme's looks are read once per
        // version.
        let overlay = |version: u64, style: Style, text: Option<&str>| {
            let mut overlay = DomOverlay {
                version,
                ..DomOverlay::default()
            };
            overlay.hosts.insert(
                keys::FEED_COUNTER.into(),
                HostOverride {
                    style,
                    text: text.map(str::to_string),
                    ..HostOverride::default()
                },
            );
            overlay
        };
        let mut app = app("plugins", 2);
        super::super::plugin_dom::test_overlay(Some(overlay(7, Style::default(), Some("2 new"))));
        let shapes = feed_frame(&mut app, 240.0, false);
        let noted = super::super::plugin_dom::test_feed_counter().expect("noted");
        assert_eq!(noted.text, "2", "the span's own text is the number");
        let pill = counter_pill(&shapes).expect("drawn");
        assert_eq!(
            noted.rect,
            Some([
                pill.rect.left(),
                pill.rect.top(),
                pill.rect.width(),
                pill.rect.height()
            ])
        );
        assert!(text(&shapes, "2 new").is_some(), "the plugin's words");

        let green = egui::Color32::from_rgb(10, 200, 100);
        super::super::plugin_dom::test_overlay(Some(overlay(
            8,
            Style {
                background_color: Some("rgb(10, 200, 100)".into()),
                ..Style::default()
            },
            None,
        )));
        let shapes = feed_frame(&mut app, 240.0, false);
        assert!(
            shapes
                .iter()
                .any(|shape| matches!(shape, egui::Shape::Rect(r) if r.fill == green)),
            "the theme's fill"
        );

        super::super::plugin_dom::test_overlay(Some(overlay(
            9,
            Style {
                display: Some("none".into()),
                ..Style::default()
            },
            None,
        )));
        let shapes = feed_frame(&mut app, 240.0, false);
        assert!(counter_pill(&shapes).is_none(), "hidden");
        assert!(text(&shapes, "2").is_none());
        super::super::plugin_dom::test_overlay(None);
        app.backend.shutdown();
    }

    #[test]
    fn collapsing_parent_folder_hides_nested_subfolder_playlists_and_counts_recursively() {
        let mut app = app("nested-folders", 0);
        app.library.playlists = crate::model::Loadable::Loaded(vec![
            crate::api::models::Playlist {
                id: "p1".into(),
                name: "Direct".into(),
                ..Default::default()
            },
            crate::api::models::Playlist {
                id: "p2".into(),
                name: "Nested".into(),
                ..Default::default()
            },
            crate::api::models::Playlist {
                id: "p3".into(),
                name: "TopLevel".into(),
                ..Default::default()
            },
        ]);
        app.library.folders = vec![
            crate::api::models::PlaylistFolder {
                id: "parent".into(),
                name: "Parent".into(),
                parent_id: None,
                playlist_ids: vec!["p1".into()],
            },
            crate::api::models::PlaylistFolder {
                id: "child".into(),
                name: "Child".into(),
                parent_id: Some("parent".into()),
                playlist_ids: vec!["p2".into()],
            },
        ];

        // Expanded: parent counts both direct and nested playlists.
        let mut entries = Vec::new();
        playlist_rows(&app, LibrarySort::Library, "", &mut entries);
        entries.retain(|entry| !entry.liked);
        group_folders(&app, &mut entries, 0);
        let parent_entry = entries
            .iter()
            .find(|entry| entry.name == "Parent")
            .expect("parent folder");
        assert_eq!(parent_entry.subtitle, "2 items");
        assert_eq!(parent_entry.folder, Some(("parent".into(), false, 2)));

        // Collapsed: neither direct nor nested subfolder playlists leak to top level.
        app.settings.collapsed_folders = vec!["parent".into()];
        let mut collapsed = Vec::new();
        playlist_rows(&app, LibrarySort::Library, "", &mut collapsed);
        collapsed.retain(|entry| !entry.liked);
        group_folders(&app, &mut collapsed, 0);
        let names: Vec<(&str, u8)> = collapsed
            .iter()
            .map(|entry| (entry.name.as_str(), entry.depth))
            .collect();
        assert_eq!(
            names,
            vec![("Parent", 0), ("TopLevel", 0)],
            "collapsing a parent folder must hide nested subfolder playlists"
        );
        app.backend.shutdown();
    }

    #[test]
    fn collection_flyout_supports_keyboard_focus_escape_and_light_colors() {
        let mut app = app("flyout-a11y", 0);
        app.palette = Palette::light();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0));
        let row_id = egui::Id::new("test-collection-row");
        let flyout_item0 = egui::Id::new("collection-flyout").with(("item", 0usize));

        let run_step = |app: &mut App, focus_target: Option<egui::Id>, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let rect = Rect::from_min_size(pos2(8.0, 40.0), vec2(200.0, 40.0));
                    let row = ui.interact(rect, row_id, Sense::click());
                    collection_flyout(app, ui, &row, rect.right() + 4.0, false);
                    if let Some(target) = focus_target {
                        ui.ctx().memory_mut(|m| m.request_focus(target));
                    }
                },
            );
            out.textures_delta.clear();
            out.shapes
        };

        // Frame 0: register the Collection row widget and request keyboard focus inside the pass.
        let _ = run_step(&mut app, Some(row_id), vec![]);
        // Frame 1: Collection row has focus -> opens flyout; Frame 2 lays out auto-sized Area.
        let _ = run_step(&mut app, None, vec![]);
        let shapes = run_step(&mut app, None, vec![]);
        fn find_text_color(
            shapes: &[egui::epaint::ClippedShape],
            needle: &str,
        ) -> Option<egui::Color32> {
            fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Color32> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == needle => {
                        Some(t.galley.job.sections[0].format.color)
                    }
                    egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                    _ => None,
                }
            }
            shapes.iter().find_map(|c| walk(&c.shape, needle))
        }
        let tracks_color = find_text_color(&shapes, "Tracks")
            .expect("flyout must open when Collection row has focus");
        let light_menu_bg = super::super::widgets::effective_menu_bg(&app.palette);
        assert!(
            super::super::plugin_dom::contrast(tracks_color, light_menu_bg) >= 4.5,
            "Light-mode flyout label {tracks_color:?} must contrast on {light_menu_bg:?}"
        );

        // Move keyboard focus to a flyout child: row loses focus, flyout stays open.
        let _ = run_step(&mut app, Some(flyout_item0), vec![]);
        let shapes = run_step(&mut app, None, vec![]);
        assert!(
            find_text_color(&shapes, "Tracks").is_some(),
            "flyout must stay open while a child row has keyboard focus"
        );

        // Pressing Escape closes the flyout and restores focus to the Collection row.
        let shapes = run_step(
            &mut app,
            None,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            find_text_color(&shapes, "Tracks").is_none(),
            "Escape must close the collection flyout"
        );
        // Next frame requests focus back on the Collection row; following frame confirms it
        // landed on the row while keeping the flyout dismissed.
        let shapes_after1 = run_step(&mut app, None, vec![]);
        assert!(find_text_color(&shapes_after1, "Tracks").is_none());
        let shapes_after2 = run_step(&mut app, None, vec![]);
        assert!(
            find_text_color(&shapes_after2, "Tracks").is_none(),
            "restoring focus to the Collection row must not immediately reopen the flyout"
        );
        assert!(
            ctx.memory(|m| m.has_focus(row_id)),
            "Escape from a focused flyout item must restore focus to the Collection row"
        );
        app.backend.shutdown();
    }

    #[test]
    fn rail_button_exposes_label_and_grid_mask_uses_panel_fill() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let mut app = app("rail-and-mask", 0);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                rail_button(
                    ui,
                    &app.palette,
                    "sidebar-explore",
                    Icon::Globe,
                    "Explore",
                    false,
                );
            },
        );
        out.textures_delta.clear();
        let update = out
            .platform_output
            .accesskit_update
            .expect("accesskit update");
        let has_explore = update
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Explore"));
        assert!(
            has_explore,
            "rail_button must expose its localized label to accessibility"
        );

        // paint_grid_art_mask must use panel_fill rather than palette.panel.
        let themed_sidebar = egui::Color32::from_rgb(0x22, 0x33, 0x44);
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            crate::luna::dom_anchors::keys::SIDEBAR.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(34, 51, 68)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let mut mask_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(240.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                let art_rect = Rect::from_min_size(pos2(0.0, 200.0), vec2(180.0, 180.0));
                paint_grid_art_mask(&app, ui, art_rect);
            },
        );
        mask_out.textures_delta.clear();
        super::super::plugin_dom::test_overlay(None);
        let uses_panel_fill = mask_out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Rect(r) => r.fill == themed_sidebar,
            _ => false,
        });
        assert!(
            uses_panel_fill,
            "paint_grid_art_mask must use panel_fill so themed sidebars have no corner seam"
        );
        app.backend.shutdown();
    }

    #[test]
    fn cached_entries_reuses_arc_on_identical_inputs_and_invalidates_on_change() {
        let mut app = app("sidebar-cache", 3);
        app.library.playlists = Loadable::Loaded(vec![
            crate::api::models::Playlist {
                id: "pl-1".into(),
                name: "Playlist 1".into(),
                ..Default::default()
            },
            crate::api::models::Playlist {
                id: "pl-2".into(),
                name: "Playlist 2".into(),
                ..Default::default()
            },
        ]);
        let (a, _) = cached_entries(
            &app,
            Filter::Playlists,
            LibrarySort::Library,
            "",
            false,
            false,
        );
        let (b, _) = cached_entries(
            &app,
            Filter::Playlists,
            LibrarySort::Library,
            "",
            false,
            false,
        );
        assert!(
            std::sync::Arc::ptr_eq(&a, &b),
            "unchanged sidebar inputs must reuse cached Vec<Entry> without reallocating"
        );
        // Changing filter text invalidates the cache.
        let (filtered, _) = cached_entries(
            &app,
            Filter::Playlists,
            LibrarySort::Library,
            "1",
            false,
            false,
        );
        assert!(!std::sync::Arc::ptr_eq(&a, &filtered));
        assert_ne!(a.len(), filtered.len());
        // Mutating playlists invalidates the cache.
        app.library.playlists_generation += 1;
        let (after_gen, _) = cached_entries(
            &app,
            Filter::Playlists,
            LibrarySort::Library,
            "",
            false,
            false,
        );
        assert!(!std::sync::Arc::ptr_eq(&a, &after_gen));
        app.backend.shutdown();
    }
}
