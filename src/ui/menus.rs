//! TIDAL's context menus, entry for entry.
//!
//! Measured on TIDAL's web player: a 240-point menu (#2d2d2d, radius 12,
//! padding 4 0, shadow 0 4 20 black 30 %, no border, no separators, no
//! transition); 42-point rows of 12-point semibold white text 12 in, white
//! 15 % under the pointer; submenus 200 wide beside their row, a grey
//! chevron closing the row that opens one. Album and playlist menus open
//! with the item's cover, title and subtitle; artist and mix menus do not.
//!
//! The entries follow TIDAL's order for each kind of item. Tidalfast's own
//! entries sit where TIDAL keeps its equivalents: Download next to My
//! Collection, Luna plugins' entries at the bottom, as TidaLuna adds them.

use std::borrow::Cow;

use egui::{Color32, Rect, Sense, Ui, pos2, vec2};

use super::plugin_dom::MenuRow;
use super::widgets::{
    self, MENU_ITEM_HEIGHT, menu_item, menu_row, menu_submenu, menu_submenu_with_field,
    paint_cover, playlist_picker,
};
use crate::api::models::*;
use crate::app::App;
use crate::i18n::{gettext, ngettext, pgettext};
use crate::luna::ContextTarget;
use crate::model::{Action, ArtistSection, Dialog, NowPlayingTab, Page, RowContext};
use crate::theme::{self, Icon, Palette};
use crate::util;

/// A menu's content width: TIDAL's 240 less the 4 on either side.
pub const MENU_WIDTH: f32 = 232.0;
/// A submenu's content width: TIDAL's 200 less its 4 on either side.
pub const SUBMENU_WIDTH: f32 = 192.0;
/// The Share submenu with its "Share with anyone" heading is wider.
const SHARE_WIDTH: f32 = 345.0;
/// How many playlists "Recent" lists in Add to playlist.
const RECENT_PLAYLISTS: usize = 4;

/// A menu's column: its fixed width, and TIDAL's rows touching (egui
/// would put 6 points between them).
pub(crate) fn fixed_width(ui: &mut Ui, width: f32) {
    ui.set_min_width(width);
    ui.set_max_width(width);
    ui.spacing_mut().item_spacing.y = 0.0;
}

/// Bounds a context menu inside the viewport vertically ONLY when its natural
/// content height actually exceeds the viewport (e.g. a plugin injecting many
/// async rows). Normal menus render unwrapped so egui's `Popup` measures their
/// true height and automatically flips upwards when opened near the bottom.
fn menu_scroll(ui: &mut Ui, width: f32, body: impl FnOnce(&mut Ui)) {
    let max_h = (ui.ctx().content_rect().height() - 24.0).max(200.0);
    let scroll_id = ui.id().with("menu-overflow-h");
    let overflow = ui.data(|d| d.get_temp::<bool>(scroll_id)).unwrap_or(false);
    if overflow {
        let out = egui::ScrollArea::vertical()
            .max_height(max_h)
            .auto_shrink([true, true])
            .show(ui, |ui| {
                fixed_width(ui, width);
                body(ui);
            });
        let still_overflow = out.content_size.y > max_h + 1.0;
        if !still_overflow {
            ui.data_mut(|d| d.insert_temp(scroll_id, false));
        }
    } else {
        let top = ui.cursor().top();
        fixed_width(ui, width);
        body(ui);
        let h = ui.cursor().top() - top;
        if h > max_h + 1.0 {
            ui.data_mut(|d| d.insert_temp(scroll_id, true));
        }
    }
}

/// What a menu opens with: the item's cover, title and subtitle.
pub struct MenuHead {
    pub image: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub artists: Vec<ArtistRef>,
    /// A round cover: an artist's picture.
    pub round: bool,
}

impl MenuHead {
    pub fn artist(app: &App, artist: &Artist, target: u32) -> Self {
        Self {
            image: pick_image(&artist.images, target).map(str::to_string),
            title: artist.name.clone(),
            subtitle: pgettext(app.locale, "menu head", "Artist").into_owned(),
            artists: Vec::new(),
            round: true,
        }
    }

    pub fn mix(mix: &Mix, target: u32) -> Self {
        Self {
            image: pick_image(&mix.images, target).map(str::to_string),
            title: mix.name.clone(),
            subtitle: mix.subtitle.clone().unwrap_or_default(),
            artists: Vec::new(),
            round: false,
        }
    }

    pub fn album(album: &Album, target: u32) -> Self {
        Self {
            image: pick_image(&album.images, target).map(str::to_string),
            title: album.name.clone(),
            subtitle: join_names(album.artists.iter().map(|artist| artist.name.as_str())),
            artists: album.artists.clone(),
            round: false,
        }
    }

    pub fn playlist(app: &App, playlist: &Playlist, target: u32) -> Self {
        let count = playlist.track_total();
        // TIDAL: "19 Items (46:59)".
        let subtitle = match playlist.duration_secs {
            Some(secs) if count > 0 => ngettext(
                app.locale,
                "{count} Item ({duration})",
                "{count} Items ({duration})",
                count,
            )
            .replace("{count}", &count.to_string())
            .replace(
                "{duration}",
                &util::format_duration_ms(secs.saturating_mul(1000)),
            ),
            _ => ngettext(app.locale, "{count} track", "{count} tracks", count)
                .replace("{count}", &count.to_string()),
        };
        Self {
            image: pick_image(&playlist.images, target).map(str::to_string),
            title: playlist.name.clone(),
            subtitle,
            artists: Vec::new(),
            round: false,
        }
    }
}

/// A video's menu heading: its thumbnail, name and artists.
pub fn video_head(ui: &mut Ui, app: &App, video: &Video) {
    let subtitle = if video.artists.is_empty() {
        video.artist.clone()
    } else {
        join_names(video.artists.iter().map(|artist| artist.name.as_str()))
    };
    head(
        ui,
        app,
        pick_image(&video.images, app.art_px(38.0)),
        &video.name,
        &subtitle,
        Icon::ListVideo,
        false,
    );
}

/// TIDAL's menu heading: the 38-point cover (radius 2) 12 in and 20
/// down, the title in 14-point semibold white and the subtitle in 12-point
/// semibold #afafb6 beside it; 74 high.
fn head(
    ui: &mut Ui,
    app: &App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    fallback: Icon,
    round: bool,
) {
    let palette = app.palette;
    let (title_words, subtitle_words) = (title, subtitle);
    let width = ui.available_width().max(MENU_WIDTH);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 74.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let cover = Rect::from_min_size(rect.min + vec2(12.0, 20.0), egui::Vec2::splat(38.0));
    paint_cover(
        ui,
        &palette,
        image,
        cover,
        if round { 19.0 } else { 2.0 },
        fallback,
        Some(app.backend.art()),
    );
    let left = cover.right() + 12.0;
    let text_width = (rect.right() - 12.0 - left).max(0.0);
    // TIDAL's title is in its contrast token as the menu has it, staying
    // readable if a theme darkened body text over an unstyled dark menu.
    let words = widgets::menu_text_color(&palette);
    let title = widgets::ellipsized(ui, title, theme::semibold(14.0), words, text_width, 1);
    let title_height = title.size().y;
    ui.painter().galley(
        pos2(left, cover.top() + (20.0 - title_height) / 2.0),
        title,
        words,
    );
    let secondary = subtitle_color(&palette);
    let subtitle = widgets::ellipsized(
        ui,
        subtitle,
        theme::semibold(12.0),
        secondary,
        text_width,
        1,
    );
    let subtitle_height = subtitle.size().y;
    ui.painter().galley(
        pos2(left, cover.top() + 20.0 + (18.0 - subtitle_height) / 2.0),
        subtitle,
        secondary,
    );
    if super::plugin_dom::on() {
        let line = |top: f32, height: f32| {
            super::plugin_dom::rect(Rect::from_min_size(
                pos2(left, top),
                vec2(text_width, height),
            ))
        };
        super::plugin_dom::menu_header(
            ui,
            crate::luna::dom_anchors::MenuHeader {
                rect: super::plugin_dom::rect(rect),
                image: super::plugin_dom::rect(cover),
                title: title_words.to_string(),
                title_rect: line(cover.top(), 20.0),
                subtitle: subtitle_words.to_string(),
                subtitle_rect: (!subtitle_words.is_empty())
                    .then(|| line(cover.top() + 20.0, 18.0))
                    .flatten(),
            },
        );
    }
}

fn subtitle_color(palette: &Palette) -> Color32 {
    widgets::menu_secondary_color(palette)
}

/// A row with a leading icon: Add to playlist's "Create new playlist" (48
/// high, a 24-point plus) and Share's links (42 high, 16-point glyphs, the
/// label 36 in).
pub(crate) fn icon_row(ui: &mut Ui, palette: &Palette, icon: Icon, label: &str, big: bool) -> bool {
    let row = MenuRow {
        icon: Some(icon),
        ..MenuRow::default()
    };
    if super::plugin_dom::menu_row_gone(ui, palette, label, row).is_some() {
        return false;
    }
    super::plugin_dom::menu_row_start(ui, palette);
    let native = label;
    let label = super::plugin_dom::next_menu_label(ui, native);
    let label = label.as_ref();
    let height = if big { 48.0 } else { MENU_ITEM_HEIGHT };
    let (rect, response) = ui.allocate_exact_size(
        vec2(widgets::menu_row_width(ui, 0.0), height),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            super::plugin_dom::paint_menu_hover(ui, rect, widgets::action_hover(palette));
        }
        let glyph = if big { 24.0 } else { 16.0 };
        let icon_rect = Rect::from_min_size(
            pos2(rect.left() + 12.0, rect.center().y - glyph / 2.0),
            egui::Vec2::splat(glyph),
        );
        let words = widgets::menu_text_color(palette);
        let glyph_color = widgets::menu_leading_icon_color(palette, words);
        theme::paint_icon(ui, icon, icon_rect, glyph * 0.75, glyph_color);
        let x = icon_rect.right() + 8.0;
        let galley = crate::bidi::layout(
            ui.painter(),
            label,
            theme::semibold(12.0),
            words,
            (rect.right() - 12.0 - x).max(0.0),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let text_rect = Rect::from_min_max(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            pos2(rect.right() - 12.0, rect.center().y + galley.size().y / 2.0),
        );
        ui.painter()
            .galley(crate::bidi::galley_pos(text_rect, &galley), galley, words);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &response);
    let clicked = super::plugin_dom::menu_row(ui, native, row, &response) || response.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A menu row with TIDAL's green pill after its label ("Collaborators NEW"):
/// 22 high, black 10-point bold capitals tracked 0.5, 8 either side.
fn badged_row(ui: &mut Ui, palette: &Palette, label: &str, badge: &str) -> bool {
    let (response, clicked) = menu_row(ui, palette, None, label, true, false, true);
    if ui.is_rect_visible(response.rect) {
        let label_width = ui
            .painter()
            .layout_no_wrap(label.to_string(), theme::semibold(12.0), palette.text)
            .size()
            .x;
        let mut job = egui::text::LayoutJob::default();
        job.append(
            badge,
            0.0,
            egui::TextFormat {
                font_id: theme::bold(10.0),
                color: Color32::BLACK,
                extra_letter_spacing: 0.5,
                ..Default::default()
            },
        );
        let galley = ui.painter().layout_job(job);
        let size = vec2(galley.size().x + 16.0, 22.0);
        let pill = Rect::from_min_size(
            pos2(
                response.rect.left() + 12.0 + label_width + 8.0,
                response.rect.center().y - size.y / 2.0,
            ),
            size,
        );
        ui.painter()
            .rect_filled(pill, 11.0, Color32::from_rgb(0, 179, 59));
        ui.painter().galley(
            pos2(pill.left() + 8.0, pill.center().y - galley.size().y / 2.0),
            galley,
            Color32::BLACK,
        );
    }
    clicked
}

/// TIDAL's "RECENT" heading in Add to playlist: 12-point semibold capitals,
/// white 60 %, 12 in, in a 42-point row.
pub(crate) fn overline(ui: &mut Ui, palette: &Palette, text: &str) {
    let (rect, _) = ui.allocate_exact_size(
        vec2(widgets::menu_row_width(ui, 0.0), MENU_ITEM_HEIGHT),
        Sense::hover(),
    );
    let bg = widgets::effective_menu_bg(palette);
    let color = if widgets::menu_surface_is_dark(bg) {
        widgets::ensure_menu_contrast(Color32::from_white_alpha(153), bg, 4.5)
    } else {
        widgets::menu_secondary_color(palette)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_uppercase(), theme::semibold(12.0), color);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley(pos2(rect.left() + 8.0, y), galley, color);
}

/// Share's heading for what anyone can open: "Share with anyone" and the
/// line under it.
fn share_heading(ui: &mut Ui, app: &App) {
    let palette = app.palette;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
    let x = rect.left() + 12.0;
    let width = (rect.width() - 24.0).max(0.0);
    // In TIDAL's contrast token as the menu has it, as the menu's title.
    let words = widgets::menu_text_color(&palette);
    let title = widgets::ellipsized(
        ui,
        &gettext(app.locale, "Share with anyone"),
        theme::semibold(14.0),
        words,
        width,
        1,
    );
    ui.painter()
        .galley(pos2(x, rect.top() + 12.0), title, words);
    let secondary = subtitle_color(&palette);
    let line = widgets::ellipsized(
        ui,
        &gettext(
            app.locale,
            "Music shared from TIDAL can be opened on other services",
        ),
        theme::semibold(12.0),
        secondary,
        width,
        2,
    );
    ui.painter()
        .galley(pos2(x, rect.top() + 36.0), line, secondary);
}

/// A row of a Share menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShareRow {
    Invite,
    Link,
    Embed,
}

impl ShareRow {
    fn icon(self) -> Icon {
        match self {
            ShareRow::Invite => Icon::Users,
            ShareRow::Link => Icon::Link,
            ShareRow::Embed => Icon::Code,
        }
    }

    fn label(self, locale: crate::i18n::Locale) -> Cow<'static, str> {
        match self {
            ShareRow::Invite => gettext(locale, "Invite as collaborator"),
            ShareRow::Link => gettext(locale, "Copy link"),
            ShareRow::Embed => gettext(locale, "Copy embed code"),
        }
    }
}

/// What a Share menu offers for one thing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShareOpts {
    /// Opens with the "Share with anyone" heading (tracks, albums,
    /// artists, videos).
    pub heading: bool,
    /// "Copy embed code" (everything but an artist and an own playlist).
    pub embed: bool,
    /// The own playlist whose "Invite as collaborator" leads the menu.
    pub invite_playlist: Option<String>,
    /// What the embed card names.
    pub title: String,
    pub subtitle: String,
    pub duration_ms: u32,
}

impl ShareOpts {
    /// TIDAL's Share menu for a kind of thing: tracks, albums, artists and
    /// videos open with the heading, playlists and mixes do not; an artist
    /// cannot be embedded, and an own playlist offers an invite instead.
    pub fn for_uri(uri: &str, own_playlist: bool) -> Self {
        let kind = util::uri_kind(uri).unwrap_or("");
        let invite_playlist = if own_playlist && kind == "playlist" {
            util::uri_id(uri).map(str::to_string)
        } else {
            None
        };
        Self {
            heading: matches!(kind, "track" | "album" | "artist" | "video"),
            embed: !matches!(kind, "artist") && invite_playlist.is_none(),
            invite_playlist,
            ..Self::default()
        }
    }

    fn rows(&self) -> impl Iterator<Item = ShareRow> + use<> {
        [
            self.invite_playlist.is_some().then_some(ShareRow::Invite),
            Some(ShareRow::Link),
            self.embed.then_some(ShareRow::Embed),
        ]
        .into_iter()
        .flatten()
    }

    pub fn named(mut self, title: &str, subtitle: &str, duration_ms: u32) -> Self {
        self.title = title.to_string();
        self.subtitle = subtitle.to_string();
        self.duration_ms = duration_ms;
        self
    }

    fn width(&self) -> f32 {
        if self.heading || self.invite_playlist.is_some() {
            SHARE_WIDTH
        } else {
            SUBMENU_WIDTH
        }
    }
}

/// Own playlist's "Invite as collaborator": the people icon, the title and
/// the line saying every link works once.
fn invite_row(ui: &mut Ui, app: &App, label: &str) -> bool {
    let palette = app.palette;
    let row = MenuRow {
        icon: Some(Icon::Users),
        ..MenuRow::default()
    };
    if super::plugin_dom::menu_row_gone(ui, &palette, label, row).is_some() {
        return false;
    }
    super::plugin_dom::menu_row_start(ui, &palette);
    let native = label;
    let label = super::plugin_dom::next_menu_label(ui, native);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            super::plugin_dom::paint_menu_hover(ui, rect, widgets::action_hover(&palette));
        }
        let icon_rect = Rect::from_min_size(
            pos2(rect.left() + 12.0, rect.center().y - 8.0),
            egui::Vec2::splat(16.0),
        );
        let words = widgets::menu_text_color(&palette);
        let glyph_color = widgets::menu_leading_icon_color(&palette, words);
        theme::paint_icon(ui, Icon::Users, icon_rect, 12.0, glyph_color);
        let x = icon_rect.right() + 8.0;
        let width = (rect.right() - 12.0 - x).max(0.0);
        let title = widgets::ellipsized(ui, &label, theme::semibold(12.0), words, width, 1);
        ui.painter()
            .galley(pos2(x, rect.top() + 10.0), title, words);
        let secondary = subtitle_color(&palette);
        let line = widgets::ellipsized(
            ui,
            &gettext(app.locale, "Every invite link can be used once."),
            theme::regular(12.0),
            secondary,
            width,
            1,
        );
        ui.painter()
            .galley(pos2(x, rect.top() + 29.0), line, secondary);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Invite")
    });
    theme::focus_ring(ui, &response);
    let clicked = super::plugin_dom::menu_row(ui, native, row, &response) || response.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The rows of TIDAL's Share menu, in a submenu or under a header button.
pub fn share_items(ui: &mut Ui, app: &mut App, uri: &str, opts: &ShareOpts) {
    let palette = app.palette;
    fixed_width(ui, opts.width());
    if opts.heading {
        share_heading(ui, app);
    }
    for row in opts.rows() {
        let label = row.label(app.locale);
        if match row {
            ShareRow::Invite => invite_row(ui, app, &label),
            _ => icon_row(ui, &palette, row.icon(), &label, false),
        } {
            share(app, uri, opts, row);
        }
    }
}

/// Does what the Share menu's `row` says.
fn share(app: &mut App, uri: &str, opts: &ShareOpts, row: ShareRow) {
    let action = match row {
        ShareRow::Invite => match &opts.invite_playlist {
            Some(id) => Action::InviteCollaborator(id.clone()),
            None => return,
        },
        ShareRow::Link => Action::CopyLink(uri.to_string()),
        ShareRow::Embed => Action::ShowDialog(Dialog::Embed {
            uri: uri.to_string(),
            title: opts.title.clone(),
            subtitle: opts.subtitle.clone(),
            duration_ms: opts.duration_ms,
        }),
    };
    app.actions.push(action);
}

/// TIDAL's Share submenu.
pub fn share_submenu(ui: &mut Ui, app: &mut App, uri: &str, opts: ShareOpts) {
    let palette = app.palette;
    let label = gettext(app.locale, "Share");
    let shown = menu_submenu(ui, &palette, Some(Icon::Share), &label, |ui| {
        share_items(ui, app, uri, &opts);
    });
    if shown.is_some() {
        return;
    }
    let rows = || {
        opts.rows()
            .map(|row| (Some(row.icon()), row.label(app.locale)))
            .collect()
    };
    if let Some(i) = super::plugin_dom::closed_submenu(ui, rows)
        && let Some(row) = opts.rows().nth(i)
    {
        share(app, uri, &opts, row);
        ui.close();
    }
}

/// TIDAL's Add to playlist: "Create new playlist", "Show all playlists"
/// and the playlists added to most recently. Showing all of them swaps in
/// the filtered list of every playlist the user can edit.
pub(crate) fn add_to_playlist(ui: &mut Ui, app: &mut App, items: &[PlayableItem]) {
    let all_id = ui.make_persistent_id("add-to-playlist-all");
    let query_id = ui.make_persistent_id("add-to-playlist-query");
    let palette = app.palette;
    let opened = menu_submenu_with_field(
        ui,
        &palette,
        Some(Icon::ListPlus),
        &gettext(app.locale, "Add to playlist"),
        |ui| add_to_playlist_content(ui, app, items, all_id, query_id),
    );
    if opened.is_none() {
        forget_add_to_playlist(ui, all_id, query_id);
    }
}

fn forget_add_to_playlist(ui: &Ui, all_id: egui::Id, query_id: egui::Id) {
    ui.data_mut(|data| {
        data.remove::<u64>(all_id);
        data.remove::<(u64, String)>(query_id);
    });
}

/// Add to playlist on its own, for a row's "+" button.
pub fn add_to_playlist_menu(ui: &mut Ui, app: &mut App, items: &[PlayableItem]) {
    let all_id = ui.make_persistent_id("add-to-playlist-all");
    let query_id = ui.make_persistent_id("add-to-playlist-query");
    menu_scroll(ui, SUBMENU_WIDTH, |ui| {
        super::plugin_dom::menu_start(ui);
        add_to_playlist_content(ui, app, items, all_id, query_id);
        let target = match items {
            [item] => util::uri_id(item.uri()).map(|id| ContextTarget::AddTo(id.to_string())),
            _ => None,
        };
        plugin_entries(ui, app, target);
    });
}

fn add_to_playlist_content(
    ui: &mut Ui,
    app: &mut App,
    items: &[PlayableItem],
    all_id: egui::Id,
    query_id: egui::Id,
) {
    let palette = app.palette;
    fixed_width(ui, SUBMENU_WIDTH);
    let frame = ui.ctx().cumulative_frame_nr();
    let showing_all = ui
        .data(|data| data.get_temp::<u64>(all_id))
        .is_some_and(|last| frame.saturating_sub(last) <= 1);
    if showing_all {
        ui.data_mut(|data| data.insert_temp(all_id, frame));
        let previous = ui
            .data(|data| data.get_temp::<(u64, String)>(query_id))
            .filter(|(last_frame, _)| frame.saturating_sub(*last_frame) <= 1);
        let fresh = previous.is_none();
        let mut query = previous.map(|(_, query)| query).unwrap_or_default();
        let field = playlist_picker(ui, app, items, &mut query);
        if fresh {
            field.request_focus();
        }
        ui.data_mut(|data| data.insert_temp(query_id, (frame, query)));
        return;
    }
    if icon_row(
        ui,
        &palette,
        Icon::Plus,
        &gettext(app.locale, "Create new playlist"),
        true,
    ) {
        app.actions.push(Action::ShowDialog(Dialog::CreatePlaylist {
            name: String::new(),
            public: false,
            add_uris: items.iter().map(|item| item.uri().to_string()).collect(),
            description: String::new(),
        }));
    }
    let (_, show_all) = menu_row(
        ui,
        &palette,
        None,
        &gettext(app.locale, "Show all playlists"),
        true,
        false,
        false,
    );
    if show_all {
        ui.data_mut(|data| data.insert_temp(all_id, frame));
        ui.ctx().request_repaint();
    }
    let recent = app.recent_playlists(RECENT_PLAYLISTS);
    if !recent.is_empty() {
        overline(ui, &palette, &gettext(app.locale, "Recent"));
        for (id, name) in recent {
            ui.push_id(&id, |ui| {
                super::plugin_dom::next_menu_playlist(&id);
                if menu_item(ui, &palette, None, &name) {
                    app.actions.push(Action::AddToPlaylist {
                        playlist_id: id.clone(),
                        playlist_name: name.clone(),
                        items: items.to_vec(),
                    });
                }
            });
        }
    }
}

/// TIDAL's Move to folder: "Create folder", "Playlists" (out of its folder),
/// "Show all folders" and the folders under "Recent". Showing all of them
/// keeps "Create folder" and "Playlists" visible and scrolls all folders.
fn move_to_folder(ui: &mut Ui, app: &mut App, playlist_id: &str) {
    let all_id = ui.make_persistent_id("move-to-folder-all");
    let palette = app.palette;
    let opened = menu_submenu(
        ui,
        &palette,
        Some(Icon::FolderPlus),
        &gettext(app.locale, "Move to folder"),
        |ui| {
            fixed_width(ui, SUBMENU_WIDTH);
            let frame = ui.ctx().cumulative_frame_nr();
            let showing_all = ui
                .data(|data| data.get_temp::<u64>(all_id))
                .is_some_and(|last| frame.saturating_sub(last) <= 1);
            let current_folder: Option<String> = app
                .library
                .folders
                .iter()
                .find(|folder| folder.playlist_ids.iter().any(|id| id == playlist_id))
                .map(|folder| folder.id.clone());
            let folders: Vec<(String, String)> = app
                .library
                .folders
                .iter()
                .map(|folder| (folder.id.clone(), folder.name.clone()))
                .collect();
            if icon_row(
                ui,
                &palette,
                Icon::Plus,
                &gettext(app.locale, "Create folder"),
                true,
            ) {
                app.actions.push(Action::ShowDialog(Dialog::FolderName {
                    id: None,
                    name: String::new(),
                    move_playlist: Some(playlist_id.to_string()),
                }));
            }
            if widgets::menu_choice(
                ui,
                &palette,
                &gettext(app.locale, "Playlists"),
                current_folder.is_none(),
            ) {
                app.actions.push(Action::MoveToFolder {
                    playlist_id: playlist_id.to_string(),
                    folder_id: None,
                });
            }
            let shown = if showing_all {
                ui.data_mut(|data| data.insert_temp(all_id, frame));
                if !folders.is_empty() {
                    overline(ui, &palette, &gettext(app.locale, "Folders"));
                }
                folders.len()
            } else {
                if folders.len() > RECENT_PLAYLISTS {
                    let (_, show_all) = menu_row(
                        ui,
                        &palette,
                        None,
                        &gettext(app.locale, "Show all folders"),
                        true,
                        false,
                        false,
                    );
                    if show_all {
                        ui.data_mut(|data| data.insert_temp(all_id, frame));
                        ui.ctx().request_repaint();
                    }
                }
                if !folders.is_empty() {
                    overline(ui, &palette, &gettext(app.locale, "Recent"));
                }
                folders.len().min(RECENT_PLAYLISTS)
            };
            if shown > 0 {
                egui::ScrollArea::vertical()
                    .id_salt(("move-to-folder-scroll", playlist_id))
                    .max_height(260.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        fixed_width(ui, SUBMENU_WIDTH);
                        for (id, name) in folders.into_iter().take(shown) {
                            let selected = current_folder.as_deref() == Some(id.as_str());
                            ui.push_id(&id, |ui| {
                                if widgets::menu_choice(ui, &palette, &name, selected) {
                                    app.actions.push(Action::MoveToFolder {
                                        playlist_id: playlist_id.to_string(),
                                        folder_id: Some(id.clone()),
                                    });
                                }
                            });
                        }
                    });
            }
        },
    );
    if opened.is_none() {
        ui.data_mut(|data| data.remove::<u64>(all_id));
    }
}

/// "Go to artist": straight to the one artist, or a submenu naming each.
pub(crate) fn go_to_artist(ui: &mut Ui, app: &mut App, artists: &[ArtistRef]) {
    let palette = app.palette;
    let artists: Vec<&ArtistRef> = artists
        .iter()
        .filter(|artist| artist.id.is_some())
        .collect();
    let label = gettext(app.locale, "Go to artist");
    if artists.len() == 1 {
        if menu_item(ui, &palette, None, &label) {
            app.actions.push(Action::Open(Page::Artist(
                artists[0].id.clone().unwrap_or_default(),
            )));
        }
    } else if artists.len() > 1 {
        let shown = menu_submenu(ui, &palette, None, &label, |ui| {
            fixed_width(ui, SUBMENU_WIDTH);
            for artist in &artists {
                if menu_item(ui, &palette, None, &artist.name) {
                    app.actions.push(Action::Open(Page::Artist(
                        artist.id.clone().unwrap_or_default(),
                    )));
                }
            }
        });
        if shown.is_some() {
            return;
        }
        let names = || artists.iter().map(|a| (None, a.name.as_str())).collect();
        if let Some(i) = super::plugin_dom::closed_submenu(ui, names) {
            let id = artists[i].id.clone().unwrap_or_default();
            app.actions.push(Action::Open(Page::Artist(id)));
            ui.close();
        }
    }
}

/// A video's "Add to My Collection" or "Remove from My Collection". The
/// label comes from the saved set held in memory; a video not yet in it is
/// asked about once (`request_contains` remembers the answer and does not
/// ask again), so opening the menu again sends nothing.
pub(crate) fn video_collection_toggle(ui: &mut Ui, app: &mut App, video: &Video) {
    let uri = video.uri();
    if app.is_saved(&uri).is_none() {
        app.request_contains(vec![uri.clone()]);
    }
    let saved = app.is_saved(&uri).unwrap_or(false);
    let text = if saved {
        gettext(app.locale, "Remove from My Collection")
    } else {
        gettext(app.locale, "Add to My Collection")
    };
    if menu_item(ui, &app.palette.clone(), None, &text) {
        app.actions
            .push(Action::ToggleSavedVideo(Box::new(video.clone())));
    }
}

/// "Add to My Collection" or "Remove from My Collection".
fn collection_toggle(ui: &mut Ui, app: &mut App, uri: &str) {
    let saved = app.is_saved(uri).unwrap_or(false);
    let text = if saved {
        gettext(app.locale, "Remove from My Collection")
    } else {
        gettext(app.locale, "Add to My Collection")
    };
    if menu_item(ui, &app.palette.clone(), None, &text) {
        app.actions.push(Action::ToggleSaved(uri.to_string()));
    }
}

/// "Save for Later" or "Remove from Save for Later". `entry` is the item
/// when the caller holds it, so its row can show at once.
pub(crate) fn save_later_toggle(
    ui: &mut Ui,
    app: &mut App,
    uri: &str,
    entry: Option<crate::save_later::Saved>,
) {
    if crate::save_later::parse_uri(uri).is_none() {
        return;
    }
    // The set of saved ids (read at sign-in) says whether it is saved.
    let text = if app.is_save_later(uri).unwrap_or(false) {
        gettext(app.locale, "Remove from Save for Later")
    } else {
        gettext(app.locale, "Save for Later")
    };
    if menu_item(ui, &app.palette.clone(), None, &text) {
        app.actions.push(Action::ToggleSaveLater {
            uri: uri.to_string(),
            entry: entry.map(Box::new),
        });
    }
}

/// Download or Remove download, for a song kept in the app.
fn track_download(ui: &mut Ui, app: &mut App, uri: &str) {
    let palette = app.palette;
    let kept = app.downloads.is_kept(uri) || app.downloads.pending.contains_key(uri);
    if kept {
        if menu_item(ui, &palette, None, &gettext(app.locale, "Remove download")) {
            app.actions
                .push(Action::RemoveOffline(vec![uri.to_string()]));
        }
    } else if menu_item(ui, &palette, None, &gettext(app.locale, "Download")) {
        app.actions.push(Action::DownloadOffline {
            uris: vec![uri.to_string()],
            context: None,
        });
    }
}

/// Luna plugins' entries for this item, last as TidaLuna adds them (No
/// Remix's "treat as a remix", a downloader's "Download N tracks"), then
/// the elements plugins appended to the menu's DOM (element-hider's divider
/// and buttons), which TIDAL shows under every context menu.
pub(crate) fn plugin_entries(ui: &mut Ui, app: &mut App, target: Option<ContextTarget>) {
    luna_entries(ui, app, target);
    super::plugin_dom::menu_end(ui);
}

fn luna_entries(ui: &mut Ui, app: &mut App, target: Option<ContextTarget>) {
    let palette = app.palette;
    let (Some(target), Some(luna)) = (target, app.plugins.luna.as_ref()) else {
        return;
    };
    // Each opening is told to plugins, the same song's again too, there or
    // from another place: what they put in the last menu went with it, and
    // their words may have changed.
    // The menu closes when the page behind it changes, as TIDAL's.
    let seen = egui::Id::new("luna-menu-seen");
    let pass = ui.ctx().cumulative_pass_nr();
    let menu = ui.layer_id();
    let page = app.page().clone();
    let last: Option<(u64, egui::LayerId, Page)> = ui.data(|d| d.get_temp(seen));
    let open = last.filter(|(drawn, was, _)| drawn + 1 >= pass && *was == menu);
    if open.as_ref().is_some_and(|(_, _, was)| *was != page) {
        ui.close();
    }
    let open = open.is_some();
    ui.data_mut(|d| d.insert_temp(seen, (pass, menu, page)));
    match &app.luna_menu {
        Some((asked, version)) if open && *asked == target => {
            let snapshot = luna.snapshot();
            if snapshot.version > *version {
                let visible: Vec<_> = snapshot
                    .context_menu
                    .into_iter()
                    .filter(|entry| !entry.hidden)
                    .collect();
                if !visible.is_empty() {
                    widgets::menu_separator(ui, &palette);
                }
                for entry in visible {
                    let tint = plugin_entry_tint(entry.color.as_deref(), &palette);
                    let enabled = !entry.disabled;
                    ui.push_id(("luna-menu", entry.id), |ui| {
                        let clicked = luna_menu_row(
                            ui,
                            &palette,
                            &entry.text,
                            enabled,
                            tint,
                            entry.progress,
                            entry.icon_svg.as_deref(),
                        );
                        if clicked {
                            app.actions.push(Action::LunaMenuClick(entry.id));
                        }
                    });
                }
            } else {
                // Plugins answer on their own thread.
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        _ => app.actions.push(Action::OpenLunaMenu(target)),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn luna_menu_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    enabled: bool,
    tint: Option<Color32>,
    progress: Option<f32>,
    icon_svg: Option<&str>,
) -> bool {
    let progress = progress.filter(|p| p.is_finite() && *p > 0.0);
    let bg_slot = progress.map(|_| ui.painter().add(egui::Shape::Noop));
    let icon_color = if !enabled {
        widgets::menu_disabled_color(palette)
    } else {
        tint.unwrap_or_else(|| widgets::menu_text_color(palette))
    };
    let svg_icon = icon_svg.and_then(|svg| luna_menu_svg_image(svg, icon_color));
    let leading_pad = if svg_icon.is_some() { 24.0 } else { 0.0 };
    // The menu stays open under a click, as TIDAL's under one on a row Luna
    // put in: the plugin closes it (`contextMenu/CLOSE`), or tells in the row
    // how it goes ("Downloading 40%", "Link copied!").
    let (response, clicked) = widgets::menu_row_tinted_with_pad(
        ui,
        palette,
        None,
        label,
        enabled,
        false,
        false,
        tint,
        leading_pad,
        3,
    );
    if response.contains_pointer() {
        widgets::menu_row_stays(ui.ctx());
    }
    if let (Some(slot), Some(p)) = (bg_slot, progress)
        && ui.is_rect_visible(response.rect)
    {
        let frac = p.clamp(0.0, 1.0);
        let fill_rect = Rect::from_min_size(
            response.rect.min,
            vec2(response.rect.width() * frac, response.rect.height()),
        );
        let corner = crate::native_theme::active().map_or(egui::CornerRadius::same(9), |nt| {
            egui::CornerRadius::same(nt.corners.button.clamp(0.0, 9.0).round() as u8)
        });
        ui.painter().set(
            slot,
            egui::Shape::rect_filled(fill_rect, corner, palette.accent.gamma_multiply(0.22)),
        );
    }
    if let Some((uri, bytes)) = svg_icon
        && ui.is_rect_visible(response.rect)
    {
        let icon_rect = Rect::from_center_size(
            pos2(response.rect.left() + 20.0, response.rect.center().y),
            egui::Vec2::splat(16.0),
        );
        egui::Image::from_bytes(uri, bytes)
            .fit_to_exact_size(egui::Vec2::splat(16.0))
            .maintain_aspect_ratio(true)
            .paint_at(ui, icon_rect);
    }
    clicked
}

/// Returns `true` if `lower` (ASCII-lowercased SVG markup) contains any
/// `href` or `*:href` attribute (allowing whitespace around `=`) whose value
/// is not a quoted same-document `#fragment` reference.
fn has_unsafe_svg_href(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"href" {
            let boundary_before = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'-');
            if boundary_before {
                let mut j = i + 4;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'=' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let Some(&quote) = bytes.get(j) else {
                        return true;
                    };
                    if quote != b'"' && quote != b'\'' {
                        return true;
                    }
                    j += 1;
                    let start = j;
                    while j < bytes.len() && bytes[j] != quote {
                        j += 1;
                    }
                    if j >= bytes.len() {
                        return true;
                    }
                    let val = &bytes[start..j];
                    if val.len() < 2 || val[0] != b'#' {
                        return true;
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    false
}

fn luna_menu_svg_image(svg: &str, color: Color32) -> Option<(String, Vec<u8>)> {
    let trimmed = svg.trim();
    if trimmed.len() > 32 * 1024 || !trimmed.starts_with("<svg") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("<image")
        || lower.contains(":image")
        || lower.contains("<feimage")
        || lower.contains(":feimage")
        || lower.contains("<!doctype")
        || lower.contains("<!entity")
        || lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("file://")
        || has_unsafe_svg_href(&lower)
    {
        return None;
    }
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    let hex = format!("#{r:02x}{g:02x}{b:02x}");
    let mut out = String::with_capacity(trimmed.len() + 48);
    let bytes = trimmed.as_bytes();
    let needle = b"currentcolor";
    let mut i = 0;
    while i < bytes.len() {
        if i + needle.len() <= bytes.len()
            && bytes[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            out.push_str(&hex);
            i += needle.len();
        } else {
            let Some(ch) = trimmed[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    if !lower.contains("xmlns=") {
        out = out.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    out.hash(&mut hasher);
    let uri = format!("bytes://luna-menu-icon-{:016x}.svg", hasher.finish());
    Some((uri, out.into_bytes()))
}

/// The label colour a plugin gave its menu entry, when it can be read
/// against the menu (a colour made for TIDAL's dark menu is dropped on a
/// light one instead of leaving the label unreadable).
fn plugin_entry_tint(color: Option<&str>, palette: &Palette) -> Option<egui::Color32> {
    let [r, g, b] = crate::plugins::store_index::parse_color(color?)?;
    let tint = egui::Color32::from_rgb(r, g, b);
    let bg = widgets::effective_menu_bg(palette);
    super::plugin_dom::readable_text(tint, bg, bg)
}

#[cfg(test)]
mod plugin_entry_tests {
    use super::*;

    #[test]
    fn a_plugin_colour_tints_the_label_only_when_it_reads_on_the_menu() {
        let dark = Palette::dark();
        let light = Palette::light();
        let cyan = Some("#31d8ff");
        assert_eq!(
            plugin_entry_tint(cyan, &dark),
            Some(egui::Color32::from_rgb(0x31, 0xd8, 0xff))
        );
        assert_eq!(plugin_entry_tint(Some("rgb(10, 20, 30)"), &dark), None);
        assert_eq!(plugin_entry_tint(cyan, &light), None);
        assert_eq!(plugin_entry_tint(Some("not a colour"), &dark), None);
        assert_eq!(plugin_entry_tint(None, &dark), None);
    }

    #[test]
    fn plugin_entry_tint_checks_effective_menu_bg() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            crate::luna::dom_anchors::keys::THEME_MENU.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(245, 245, 247)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(o));
        // Dark palette with a light themed menu surface must drop pale cyan tint.
        assert_eq!(plugin_entry_tint(Some("#31d8ff"), &Palette::dark()), None);
        assert_eq!(
            plugin_entry_tint(Some("#1d4ed8"), &Palette::dark()),
            Some(egui::Color32::from_rgb(0x1d, 0x4e, 0xd8))
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    #[test]
    fn luna_menu_svg_image_blocks_external_and_local_refs() {
        let color = Color32::WHITE;
        // Safe inline icons and same-document `#fragment` refs are allowed.
        for ok in [
            r##"<svg viewBox="0 0 24 24"><path fill="currentColor" d="M0 0h24v24H0z"/></svg>"##,
            r##"<svg viewBox="0 0 24 24"><defs><path id="p" d="M0 0"/></defs><use href="#p"/><use xlink:href = '#p'/></svg>"##,
            r##"<svg viewBox="0 0 24 24"><title>日本語</title><path d="M0 0"/></svg>"##,
        ] {
            assert!(
                luna_menu_svg_image(ok, color).is_some(),
                "expected ok: {ok}"
            );
        }
        // Namespaced image tags, feImage, DTD/ENTITY, and any non-fragment href
        // (including UNC paths, Windows paths, file/http URLs, or data URIs) are rejected.
        for bad in [
            r##"<svg><image href="\\attacker\share\x.png"/></svg>"##,
            r##"<svg><svg:image href="\\attacker\share\x.png"/></svg>"##,
            r##"<svg><SVG:IMAGE xlink:href="C:\Windows\win.ini"/></svg>"##,
            r##"<svg><feImage href="\\attacker\share\x.png"/></svg>"##,
            r##"<svg><svg:feImage href="#p"/></svg>"##,
            r##"<svg><!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><path/></svg>"##,
            r##"<svg><!ENTITY a "b"><path/></svg>"##,
            r##"<svg><use href="\\attacker\share\x.svg#p"/></svg>"##,
            r##"<svg><use xlink:href = "C:\Windows\win.ini"/></svg>"##,
            r##"<svg><use href = '/etc/passwd'/></svg>"##,
            r##"<svg><use href="data:image/png;base64,AA=="/></svg>"##,
            r##"<svg><use href=""/></svg>"##,
            r##"<svg><use href="#"/></svg>"##,
            r##"<svg><use href = unquoted/></svg>"##,
            r##"<svg><use href="#ok"/><use href="\\evil\share\a"/></svg>"##,
        ] {
            assert!(
                luna_menu_svg_image(bad, color).is_none(),
                "expected reject: {bad}"
            );
        }
    }
}

#[cfg(test)]
mod menu_dom_tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, Injected, Position, Style, VNode};

    /// element-hider appends a divider (`margin: 4px 8px`) and buttons
    /// (`padding: 8px 16px`) to TIDAL's context menu, whose box is the
    /// whole menu: in TIDAL their labels line up with the rows' (16 in
    /// from the menu's edge). They were laid out inside the rows' 4 and
    /// sat 4 points right of them.
    #[test]
    fn what_plugins_append_to_the_menu_lines_up_with_its_rows() {
        let text = |id, words: &str| VNode {
            id,
            tag: "#text".into(),
            text: Some(words.into()),
            ..VNode::default()
        };
        let divider = VNode {
            id: 1,
            tag: "div".into(),
            style: Style {
                height: Some("1px".into()),
                margin: Some("4px 8px".into()),
                background_color: Some("rgb(68, 68, 68)".into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        let button = VNode {
            id: 2,
            tag: "button".into(),
            style: Style {
                display: Some("flex".into()),
                padding: Some("8px 16px".into()),
                width: Some("100%".into()),
                ..Style::default()
            },
            children: vec![text(3, "Hide This Element")],
            ..VNode::default()
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: crate::luna::dom_anchors::keys::CONTEXT_MENU.into(),
                position: Position::Append,
                nodes: vec![divider, button],
            }],
            ..DomOverlay::default()
        }));
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut frame_rect = Rect::NOTHING;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let shown = widgets::menu_frame(&palette).show(ui, |ui| {
                    ui.set_width(widgets::MENU_MIN_CONTENT);
                    menu_item(ui, &palette, None, "Play next");
                    crate::ui::plugin_dom::menu_end(ui);
                });
                frame_rect = shown.response.rect;
                crate::ui::plugin_dom::end_frame(ui.ctx());
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        crate::ui::plugin_dom::test_overlay(None);
        let left_of = |words: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == words => {
                        Some(t.pos.x + t.galley.rect.left())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{words} is not drawn"))
        };
        let (row, plugin) = (left_of("Play next"), left_of("Hide This Element"));
        assert!(
            (row - plugin).abs() < 0.5,
            "the row's label at {row}, the plugin's at {plugin}"
        );
        assert!((row - frame_rect.left() - 16.0).abs() < 0.5, "16 in");
        let line = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgb(68, 68, 68) => {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("the divider");
        assert!(
            (line.left() - frame_rect.left() - 8.0).abs() < 0.5,
            "the divider 8 in from the menu's edge: {line:?} in {frame_rect:?}"
        );
    }

    /// The colour of the words a menu row draws for "Play next" under `o`,
    /// a plain row or (`submenu`) one opening a submenu.
    fn menu_words_color_of(o: Option<DomOverlay>, submenu: bool) -> egui::Color32 {
        crate::ui::plugin_dom::test_overlay(o);
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            widgets::menu_frame(&palette).show(ui, |ui| {
                ui.set_width(widgets::MENU_MIN_CONTENT);
                if submenu {
                    widgets::menu_submenu(ui, &palette, None, "Play next", |_| {});
                } else {
                    menu_item(ui, &palette, None, "Play next");
                }
            });
        });
        out.textures_delta.clear();
        crate::ui::plugin_dom::test_overlay(None);
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Play next" => {
                    Some(t.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .expect("the row's words")
    }

    fn menu_words_color(o: Option<DomOverlay>) -> egui::Color32 {
        menu_words_color_of(o, false)
    }

    /// A row that opens a submenu ("Add to playlist", "Share") takes the
    /// theme's contrast token too, as TIDAL's do under Mocha Blue; it kept
    /// the body's colour.
    #[test]
    fn submenu_rows_take_the_themes_contrast_token() {
        let vars = [("--wave-color-solid-contrast-fill", "#3c8cf0")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let themed = menu_words_color_of(
            Some(DomOverlay {
                version: 1,
                vars,
                ..DomOverlay::default()
            }),
            true,
        );
        assert_eq!(themed, egui::Color32::from_rgb(0x3c, 0x8c, 0xf0));
        assert_eq!(menu_words_color_of(None, true), Palette::dark().text);
    }

    /// A theme that sets TIDAL's `--wave-color-solid-contrast-fill` apart
    /// from its body text (`--wave-color-text-main`) colours TIDAL's menu
    /// words with the contrast token (Catppuccin Mocha Blue's blue words
    /// in its lavender menu). They took the body's colour.
    #[test]
    fn menu_words_take_the_themes_contrast_token() {
        let rgb = egui::Color32::from_rgb;
        let vars = [
            ("--sea", "#3c8cf0"),
            ("--wave-color-solid-contrast-fill", "var(--sea)"),
            ("--wave-color-text-main", "#e6e6fa"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let themed = menu_words_color(Some(DomOverlay {
            version: 1,
            vars,
            ..DomOverlay::default()
        }));
        assert_eq!(themed, rgb(0x3c, 0x8c, 0xf0));
        // Without the token the words keep the palette's colour.
        let plain = menu_words_color(Some(DomOverlay {
            version: 1,
            ..DomOverlay::default()
        }));
        assert_eq!(plain, Palette::dark().text);
        assert_eq!(menu_words_color(None), Palette::dark().text);
    }
}

fn track_target(uri: &str) -> Option<ContextTarget> {
    util::uri_id(uri).map(|id| ContextTarget::Tracks(vec![id.to_string()]))
}

/// The menu of a song in a list. TIDAL's items come in TIDAL's order:
/// Play next, Add to queue, Add to playlist, Remove from playlist (on an own playlist),
/// Add to/Remove from My Collection, Save for Later, Go to track radio, Go
/// to album, Credits, Go to artist, Share. Tidalfast's own follow: Download, then plugins' entries. "Remove from queue" stays at
/// the top of the queue's own rows.
pub fn item_menu(
    ui: &mut Ui,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
) {
    track_menu(ui, app, item, context, index, None, true);
}

pub(crate) fn item_menu_at(
    ui: &mut Ui,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
    playlist_index: Option<u32>,
) {
    track_menu(ui, app, item, context, index, playlist_index, true);
}

/// The menu of the song playing, from the player bar or the now-playing
/// view. TIDAL's has no Play next.
pub fn playing_menu(ui: &mut Ui, app: &mut App, item: &PlayableItem, context: Option<&RowContext>) {
    track_menu(ui, app, item, context, None, None, false);
}

fn video_from_track(app: &App, track: &Track) -> Video {
    let id = util::uri_id(&track.uri)
        .map(str::to_string)
        .or_else(|| track.id.clone())
        .unwrap_or_default();
    if let Some(video) = app.library.videos.items.iter().find(|video| video.id == id) {
        return video.clone();
    }
    let images = track
        .album
        .as_ref()
        .map(|album| album.images.clone())
        .filter(|images| !images.is_empty())
        .or_else(|| {
            app.cached_item(&track.uri)
                .and_then(|cached| cached.album.as_ref())
                .map(|album| album.images.clone())
        })
        .unwrap_or_default();
    let artist = join_names(track.artists.iter().map(|artist| artist.name.as_str()));
    Video {
        id,
        name: track.name.clone(),
        artist,
        artists: track.artists.clone(),
        duration: track.duration_ms / 1000,
        explicit: track.explicit,
        images,
        ..Default::default()
    }
}

fn track_menu(
    ui: &mut Ui,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
    playlist_index: Option<u32>,
    play_next: bool,
) {
    menu_scroll(ui, MENU_WIDTH, |ui| {
        track_menu_inner(ui, app, item, context, index, playlist_index, play_next);
    });
}

fn track_menu_inner(
    ui: &mut Ui,
    app: &mut App,
    item: &PlayableItem,
    context: Option<&RowContext>,
    index: Option<usize>,
    playlist_index: Option<u32>,
    play_next: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    super::plugin_dom::menu_subject("track");
    super::plugin_dom::menu_start(ui);
    let uri = item.uri().to_string();
    let is_video = crate::tidal_engine::video::is_video_uri(&uri);
    let PlayableItem::Track(track) = item;
    let subtitle = join_names(track.artists.iter().map(|artist| artist.name.as_str()));
    head(
        ui,
        app,
        item.image(app.art_px(38.0)),
        item.name(),
        &subtitle,
        if is_video {
            Icon::ListVideo
        } else {
            Icon::Music
        },
        false,
    );
    // A song the explicit or AI setting refuses cannot be queued.
    let queueable = app.content_filter().allows(track);
    if play_next && queueable && menu_item(ui, &palette, None, &gettext(locale, "Play next")) {
        app.actions.push(Action::InsertInQueue {
            items: vec![item.clone()],
            position: 0,
        });
    }
    // TIDAL puts Add to queue right under Play next.
    if play_next && queueable && menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
        app.actions.push(Action::AddToQueue {
            uri: uri.clone(),
            label: item.name().to_string(),
        });
    }
    // Only a song the user queued, and only on this computer's queue: the
    // context's rows play themselves, and no other queue can be rewritten.
    if let (Some(RowContext::Queue), Some(index)) = (context, index)
        && app.can_remove_from_queue(index)
        && menu_item(ui, &palette, None, &gettext(locale, "Remove from queue"))
    {
        app.actions.push(Action::RemoveFromQueue {
            rows: vec![(index, uri.clone())],
        });
    }
    add_to_playlist(ui, app, std::slice::from_ref(item));
    // Removal is URI-based, so it stays available on a sorted or filtered
    // view as well as the playlist's own order.
    let editable = match context {
        Some(RowContext::Context {
            editable_playlist: Some((playlist_id, _)),
            ..
        })
        | Some(RowContext::View {
            editable_playlist: Some((playlist_id, _)),
            ..
        }) => Some(playlist_id),
        _ => None,
    };
    if let Some(playlist_id) = editable
        && menu_item(ui, &palette, None, &gettext(locale, "Remove from playlist"))
    {
        if let Some(actual_index) = playlist_index {
            app.actions.push(Action::RemovePlaylistIndices {
                playlist_id: playlist_id.clone(),
                indices: vec![actual_index],
            });
        } else {
            app.actions.push(Action::RemoveFromPlaylist {
                playlist_id: playlist_id.clone(),
                uris: vec![uri.clone()],
            });
        }
    }
    let video = is_video.then(|| video_from_track(app, track));
    if let Some(video) = video.as_ref() {
        video_collection_toggle(ui, app, video);
    } else {
        collection_toggle(ui, app, &uri);
    }
    save_later_toggle(
        ui,
        app,
        &uri,
        Some(match video {
            Some(video) => crate::save_later::Saved::Video(video),
            None => crate::save_later::Saved::Track(track.as_ref().clone()),
        }),
    );
    if !is_video && menu_item(ui, &palette, None, &gettext(locale, "Go to track radio")) {
        app.actions.push(Action::OpenSongRadio {
            uri: uri.clone(),
            track: Box::new(track.as_ref().clone()),
        });
    }
    // Not on the album's own page.
    let context_uri = match context {
        Some(RowContext::Context { uri, .. }) => Some(uri.as_str()),
        Some(RowContext::View { context_uri, .. }) => Some(context_uri.as_str()),
        _ => None,
    };
    if !is_video
        && let Some(album) = &track.album
        && !album.id.is_empty()
        && context_uri != Some(album.uri.as_str())
        && context_uri != Some(format!("tidal:album:{}", album.id).as_str())
        && menu_item(ui, &palette, None, &gettext(locale, "Go to album"))
    {
        app.actions
            .push(Action::Open(Page::Album(album.id.clone())));
    }
    let is_playing = app.now_playing().is_some_and(|playing| playing.uri == uri);
    let numeric_id = App::tidal_numeric_track_id(track).is_some();
    if (is_playing || (!is_video && numeric_id))
        && menu_item(ui, &palette, None, &gettext(locale, "Credits"))
    {
        if is_playing {
            app.actions
                .push(Action::SetNowPlayingTab(Some(NowPlayingTab::Credits)));
        } else {
            app.actions
                .push(Action::ShowTrackCredits(Box::new(track.as_ref().clone())));
        }
    }
    go_to_artist(ui, app, &track.artists);
    let artist_names = track
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let opts = ShareOpts::for_uri(&uri, false).named(&track.name, &artist_names, track.duration_ms);
    share_submenu(ui, app, &uri, opts);
    // Tidalfast's own items follow TIDAL's, in this order.
    if !is_video {
        track_download(ui, app, &uri);
    }
    plugin_entries(ui, app, track_target(&uri));
}

/// The menu for several picked songs.
///
/// Tracks stay in table order rather than selection order.
pub fn picked_menu(
    ui: &mut Ui,
    app: &mut App,
    songs: &[PlayableItem],
    editable_playlist: Option<&(String, Option<String>)>,
) {
    picked_menu_at(ui, app, songs, editable_playlist, None);
}

pub(crate) fn picked_menu_at(
    ui: &mut Ui,
    app: &mut App,
    songs: &[PlayableItem],
    editable_playlist: Option<&(String, Option<String>)>,
    playlist_indices: Option<&[u32]>,
) {
    menu_scroll(ui, MENU_WIDTH, |ui| {
        picked_menu_at_inner(ui, app, songs, editable_playlist, playlist_indices);
    });
}

fn picked_menu_at_inner(
    ui: &mut Ui,
    app: &mut App,
    songs: &[PlayableItem],
    editable_playlist: Option<&(String, Option<String>)>,
    playlist_indices: Option<&[u32]>,
) {
    let palette = app.palette;
    let locale = app.locale;
    super::plugin_dom::menu_start(ui);
    let count = songs.len();
    let uris: Vec<String> = songs.iter().map(|item| item.uri().to_string()).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(MENU_WIDTH, MENU_ITEM_HEIGHT), Sense::hover());
    let title = ngettext(
        locale,
        // Translators: Keep {count} exactly as written. It becomes the number of selected tracks.
        "{count} track",
        "{count} tracks",
        count as u32,
    )
    .replace("{count}", &count.to_string());
    let words = widgets::menu_text_color(&palette);
    let galley = ui
        .painter()
        .layout_no_wrap(title, theme::semibold(14.0), words);
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        words,
    );
    let queueable: Vec<&PlayableItem> = songs
        .iter()
        .filter(|item| widgets::row_allowed(item, app.content_filter()))
        .collect();
    if !queueable.is_empty() && menu_item(ui, &palette, None, &gettext(locale, "Play next")) {
        app.actions.push(Action::InsertInQueue {
            items: queueable.iter().copied().cloned().collect(),
            position: 0,
        });
    }
    if !queueable.is_empty() && menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
        app.actions.push(Action::QueueMany {
            songs: queueable
                .iter()
                .map(|item| (item.uri().to_string(), item.name().to_string()))
                .collect(),
        });
    }
    add_to_playlist(ui, app, songs);
    // Removal is URI-based, so one entry covers the whole selection on
    // both the unsorted context and a sorted or filtered view. The caller
    // only passes a playlist when every picked row shares it.
    if let Some((playlist_id, _)) = editable_playlist
        && menu_item(ui, &palette, None, &gettext(locale, "Remove from playlist"))
    {
        if let Some(indices) = playlist_indices {
            app.actions.push(Action::RemovePlaylistIndices {
                playlist_id: playlist_id.clone(),
                indices: indices.to_vec(),
            });
        } else {
            app.actions.push(Action::RemoveFromPlaylist {
                playlist_id: playlist_id.clone(),
                uris: uris.clone(),
            });
        }
    }
    // One explicit saved state for the whole selection.
    let all_saved = uris.iter().all(|uri| app.is_saved(uri).unwrap_or(false));
    let text = if all_saved {
        gettext(locale, "Remove from My Collection")
    } else {
        gettext(locale, "Add to My Collection")
    };
    if menu_item(ui, &palette, None, &text) {
        app.actions.push(Action::SetSavedMany {
            uris: uris.clone(),
            saved: !all_saved,
        });
    }
    let downloadable: Vec<String> = uris
        .iter()
        .filter(|uri| !crate::tidal_engine::video::is_video_uri(uri))
        .cloned()
        .collect();
    if !downloadable.is_empty() {
        let all_kept = downloadable
            .iter()
            .all(|uri| app.downloads.is_kept(uri) || app.downloads.pending.contains_key(uri));
        if all_kept {
            if menu_item(ui, &palette, None, &gettext(locale, "Remove download")) {
                app.actions.push(Action::RemoveOffline(downloadable));
            }
        } else if menu_item(ui, &palette, None, &gettext(locale, "Download")) {
            app.actions.push(Action::DownloadOffline {
                uris: downloadable,
                context: None,
            });
        }
    }
    let ids: Vec<String> = uris
        .iter()
        .filter_map(|uri| util::uri_id(uri).map(str::to_string))
        .collect();
    plugin_entries(
        ui,
        app,
        (!ids.is_empty()).then_some(ContextTarget::Tracks(ids)),
    );
}

/// The loaded songs of an album, playlist or mix, once all of them are in.
fn loaded_tracks(app: &App, uri: &str) -> Option<Vec<PlayableItem>> {
    let id = util::uri_id(uri)?;
    match util::uri_kind(uri)? {
        "album" => {
            let page = app.album_pages.get(id)?;
            page.tracks.is_complete().then(|| {
                page.tracks
                    .items
                    .iter()
                    .cloned()
                    .map(PlayableItem::from)
                    .collect()
            })
        }
        "playlist" => {
            let page = app.playlist_pages.get(id)?;
            page.items.is_complete().then(|| {
                page.items
                    .items
                    .iter()
                    .filter_map(|item| item.item.clone())
                    .collect()
            })
        }
        "toptracks" => {
            let page = app.artist_top_pages.get(id)?;
            page.tracks.is_complete().then(|| {
                page.tracks
                    .items
                    .iter()
                    .cloned()
                    .map(PlayableItem::from)
                    .collect()
            })
        }
        "mix" => {
            let page = app.mix_pages.get(id)?;
            page.tracks.is_complete().then(|| {
                page.tracks
                    .items
                    .iter()
                    .cloned()
                    .map(PlayableItem::from)
                    .collect()
            })
        }
        _ => None,
    }
}

/// What the app knows of an album or playlist for the menu's heading.
fn lookup_head(app: &App, uri: &str) -> Option<MenuHead> {
    lookup_head_at(app, uri, app.art_px(38.0))
}

fn lookup_head_at(app: &App, uri: &str, target: u32) -> Option<MenuHead> {
    let id = util::uri_id(uri)?;
    match util::uri_kind(uri)? {
        "album" => app
            .album_pages
            .get(id)
            .and_then(|page| page.album.get())
            .or_else(|| {
                app.library
                    .albums
                    .items
                    .iter()
                    .map(|saved| &saved.album)
                    .find(|album| album.id == id)
            })
            .map(|album| MenuHead::album(album, target)),
        "playlist" => app
            .playlist_pages
            .get(id)
            .and_then(|page| page.playlist.get())
            .or_else(|| {
                app.library
                    .playlists
                    .get()
                    .and_then(|list| list.iter().find(|playlist| playlist.id == id))
            })
            .map(|playlist| MenuHead::playlist(app, playlist, target)),
        "artist" => app
            .artist_pages
            .get(id)
            .and_then(|page| page.artist.get())
            .map(|artist| MenuHead::artist(app, artist, target)),
        "mix" => app
            .mix_pages
            .get(id)
            .and_then(|page| page.mix.get())
            .or_else(|| app.library.mixes.items.iter().find(|mix| mix.id == id))
            .map(|mix| MenuHead::mix(mix, target)),
        _ => None,
    }
}

/// What the Downloaded page shows of an album, playlist, mix or artist
/// kept as a whole.
pub fn collection_head(app: &App, uri: &str, name: &str) -> crate::model::CollectionHead {
    let target = app.art_px(170.0);
    let head = lookup_head_at(app, uri, target);
    let id = util::uri_id(uri).unwrap_or_default();
    let image = head
        .as_ref()
        .and_then(|head| head.image.clone())
        .or_else(|| match util::uri_kind(uri) {
            Some("mix") => app
                .mix_pages
                .get(id)
                .and_then(|page| page.mix.get())
                .or_else(|| app.library.mixes.items.iter().find(|mix| mix.id == id))
                .and_then(|mix| pick_image(&mix.images, target))
                .map(str::to_string),
            Some("artist") => app
                .artist_pages
                .get(id)
                .and_then(|page| page.artist.get())
                .and_then(|artist| pick_image(&artist.images, target))
                .map(str::to_string),
            _ => None,
        });
    crate::model::CollectionHead {
        uri: uri.to_string(),
        name: head
            .as_ref()
            .map_or_else(|| name.to_string(), |head| head.title.clone()),
        subtitle: head.map(|head| head.subtitle).unwrap_or_default(),
        image,
    }
}

/// Download or Remove download for an album, playlist, mix or artist's
/// top tracks, kept as a whole.
fn collection_download(ui: &mut Ui, app: &mut App, uri: &str, name: &str) {
    let palette = app.palette;
    if app.downloads.collection(uri).is_some() {
        if menu_item(ui, &palette, None, &gettext(app.locale, "Remove download")) {
            app.actions.push(Action::RemoveCollection(uri.to_string()));
        }
    } else if menu_item(ui, &palette, None, &gettext(app.locale, "Download")) {
        let head = collection_head(app, uri, name);
        app.actions.push(Action::DownloadCollection(head));
    }
}

/// The menu of an album, playlist, artist or mix.
pub fn context_menu_items(
    ui: &mut Ui,
    app: &mut App,
    uri: &str,
    name: &str,
    owned_playlist: Option<&Playlist>,
) {
    let head = lookup_head(app, uri);
    context_menu_with_head(ui, app, uri, name, owned_playlist, head);
}

/// The menu of an album, single or EP the caller holds: cover, title and
/// artists come from the item itself, so a release no page has loaded
/// still gets its full heading and items.
pub fn album_menu(ui: &mut Ui, app: &mut App, album: &Album) {
    let head = MenuHead::album(album, app.art_px(38.0));
    context_menu_with_head(ui, app, &album.uri, &album.name, None, Some(head));
}

/// The menu of a playlist the caller holds, with the owner's items when
/// the signed-in user owns it.
pub fn playlist_menu(ui: &mut Ui, app: &mut App, playlist: &Playlist) {
    let owned = app.user_id().is_some_and(|id| playlist.owned_by(id));
    let head = MenuHead::playlist(app, playlist, app.art_px(38.0));
    context_menu_with_head(
        ui,
        app,
        &playlist.uri,
        &playlist.name,
        owned.then_some(playlist),
        Some(head),
    );
}

/// The menu of an artist the caller holds: the round picture and "Artist".
pub fn artist_menu(ui: &mut Ui, app: &mut App, artist: &Artist) {
    let head = MenuHead::artist(app, artist, app.art_px(38.0));
    context_menu_with_head(ui, app, &artist.uri, &artist.name, None, Some(head));
}

/// The menu of a mix the caller holds.
pub fn mix_menu(ui: &mut Ui, app: &mut App, mix: &Mix) {
    let head = MenuHead::mix(mix, app.art_px(38.0));
    context_menu_with_head(ui, app, &mix.uri, &mix.name, None, Some(head));
}

/// [`context_menu_items`] with the heading the caller has at hand.
pub fn context_menu_with_head(
    ui: &mut Ui,
    app: &mut App,
    uri: &str,
    name: &str,
    owned_playlist: Option<&Playlist>,
    head_data: Option<MenuHead>,
) {
    menu_scroll(ui, MENU_WIDTH, |ui| {
        context_menu_with_head_inner(ui, app, uri, name, owned_playlist, head_data);
    });
}

fn context_menu_with_head_inner(
    ui: &mut Ui,
    app: &mut App,
    uri: &str,
    name: &str,
    owned_playlist: Option<&Playlist>,
    head_data: Option<MenuHead>,
) {
    let palette = app.palette;
    let locale = app.locale;
    super::plugin_dom::menu_start(ui);
    let head_data = head_data.map(|mut data| {
        if data.artists.is_empty()
            && let Some(known) = lookup_head(app, uri)
        {
            data.artists = known.artists;
        }
        data
    });
    let kind = util::uri_kind(uri).unwrap_or("");
    if let Some(subject) = ["album", "artist", "playlist", "mix", "track"]
        .into_iter()
        .find(|k| *k == kind)
    {
        super::plugin_dom::menu_subject(subject);
    }
    // A card on a shelf was never asked about: read whether it is followed
    // or saved as the menu opens, so Follow and Unfollow tell the truth.
    if matches!(kind, "artist" | "album" | "playlist" | "mix") && app.is_saved(uri).is_none() {
        app.request_contains(vec![uri.to_string()]);
    }
    let fallback = if kind == "album" {
        Icon::Disc
    } else {
        Icon::ListMusic
    };
    let fallback = match kind {
        "artist" => Icon::Mic,
        "mix" => Icon::ListMusic,
        _ => fallback,
    };
    if matches!(kind, "album" | "playlist") || head_data.is_some() {
        let data = head_data.as_ref();
        head(
            ui,
            app,
            data.and_then(|data| data.image.as_deref()),
            data.map_or(name, |data| data.title.as_str()),
            data.map_or("", |data| data.subtitle.as_str()),
            fallback,
            data.is_some_and(|data| data.round),
        );
    }
    let play_now = |ui: &mut Ui, app: &mut App| {
        if menu_item(ui, &palette, None, &gettext(locale, "Play now")) {
            app.actions.push(Action::PlayContext {
                uri: uri.to_string(),
                offset_uri: None,
                offset_index: None,
            });
        }
    };
    let tracks = loaded_tracks(app, uri);
    let play_next = |ui: &mut Ui, app: &mut App| {
        // The songs of a playlist or mix not yet read are fetched when this
        // is chosen (`play_context_next`).
        if matches!(kind, "album" | "playlist" | "mix")
            && menu_item(ui, &palette, None, &gettext(locale, "Play next"))
        {
            app.actions.push(Action::PlayNextContext {
                uri: uri.to_string(),
                label: name.to_string(),
            });
        }
    };
    match kind {
        "album" => {
            // TIDAL's order, then Tidalfast's own items.
            play_now(ui, app);
            play_next(ui, app);
            if menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
                app.actions.push(Action::AddToQueue {
                    uri: uri.to_string(),
                    label: name.to_string(),
                });
            }
            if let Some(tracks) = &tracks {
                add_to_playlist(ui, app, tracks);
            } else if let Some(id) = util::uri_id(uri)
                && !app.album_pages.contains_key(id)
            {
                // Its songs are read while the menu is open.
                app.actions
                    .push(Action::PrefetchPage(Page::Album(id.to_string())));
            }
            collection_toggle(ui, app, uri);
            save_later_toggle(ui, app, uri, None);
            let artists = head_data.map(|data| data.artists).unwrap_or_default();
            go_to_artist(ui, app, &artists);
            let artist_names = artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let opts = ShareOpts::for_uri(uri, false).named(name, &artist_names, 0);
            share_submenu(ui, app, uri, opts);
            collection_download(ui, app, uri, name);
            if let Some(id) = util::uri_id(uri)
                && menu_item(ui, &palette, None, &gettext(locale, "Credits"))
            {
                app.actions.push(Action::ShowAlbumCredits(id.to_string()));
            }
            plugin_entries(
                ui,
                app,
                util::uri_id(uri).map(|id| ContextTarget::Album(id.to_string())),
            );
        }
        "playlist" => {
            play_now(ui, app);
            if menu_item(ui, &palette, None, &gettext(locale, "Shuffle")) {
                app.actions.push(Action::ShufflePlay(uri.to_string()));
            }
            play_next(ui, app);
            if menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
                app.actions.push(Action::AddToQueue {
                    uri: uri.to_string(),
                    label: name.to_string(),
                });
            }
            if let Some(tracks) = &tracks {
                add_to_playlist(ui, app, tracks);
            } else if let Some(id) = util::uri_id(uri)
                && !app.playlist_pages.contains_key(id)
            {
                // Its songs are read while the menu is open.
                app.actions
                    .push(Action::PrefetchPage(Page::Playlist(id.to_string())));
            }
            // TIDAL files a playlist of the library in a folder from here.
            if let Some(id) = util::uri_id(uri)
                && app
                    .library
                    .playlists
                    .get()
                    .is_some_and(|all| all.iter().any(|playlist| playlist.id == id))
            {
                move_to_folder(ui, app, id);
            }
            if let Some(playlist) = owned_playlist {
                // TIDAL: Save for Later comes before the owner's items.
                save_later_toggle(ui, app, uri, None);
                if menu_item(ui, &palette, None, &gettext(locale, "Edit playlist")) {
                    app.actions.push(Action::ShowDialog(Dialog::EditPlaylist {
                        cover: Default::default(),
                        id: playlist.id.clone(),
                        name: playlist.name.clone(),
                        description: playlist
                            .description
                            .clone()
                            .map(|d| util::strip_html(&d))
                            .unwrap_or_default(),
                        public: playlist.public,
                    }));
                }
                if badged_row(
                    ui,
                    &palette,
                    &gettext(locale, "Collaborators"),
                    &gettext(locale, "NEW"),
                ) {
                    app.actions.push(Action::ShowDialog(Dialog::Collaborators {
                        playlist_id: playlist.id.clone(),
                    }));
                }
                if let Some(public) = playlist.public {
                    let text = if public {
                        gettext(locale, "Make private")
                    } else {
                        gettext(locale, "Make public")
                    };
                    if menu_item(ui, &palette, None, &text) {
                        app.actions.push(Action::SetPlaylistPublic {
                            id: playlist.id.clone(),
                            public: !public,
                        });
                    }
                }
                if menu_item(ui, &palette, None, &gettext(locale, "Delete playlist")) {
                    app.actions
                        .push(Action::ShowDialog(Dialog::ConfirmDeletePlaylist {
                            id: playlist.id.clone(),
                            name: playlist.name.clone(),
                            owned: true,
                        }));
                }
            } else {
                let saved = app.is_saved(uri).unwrap_or(false);
                let text = if saved {
                    gettext(locale, "Unfollow")
                } else {
                    gettext(locale, "Follow")
                };
                if menu_item(ui, &palette, None, &text) {
                    app.actions.push(Action::ToggleSaved(uri.to_string()));
                }
            }
            if owned_playlist.is_none() {
                save_later_toggle(ui, app, uri, None);
            }
            let opts = ShareOpts::for_uri(uri, owned_playlist.is_some()).named(name, "", 0);
            share_submenu(ui, app, uri, opts);
            // Tidalfast's own item follows TIDAL's.
            collection_download(ui, app, uri, name);
            plugin_entries(
                ui,
                app,
                util::uri_id(uri).map(|id| ContextTarget::Playlist(id.to_string())),
            );
        }
        "artist" => {
            // TIDAL's order: Bio, Go to artist radio, Block, Credits,
            // Follow, Save for Later, Share.
            let artist_id = util::uri_id(uri);
            if let Some(id) = artist_id
                && menu_item(ui, &palette, None, &gettext(locale, "Bio"))
            {
                app.actions.push(Action::ShowArtistBio(id.to_string()));
            }
            if util::station_uri(uri).is_some()
                && menu_item(ui, &palette, None, &gettext(locale, "Go to artist radio"))
            {
                app.actions.push(Action::Open(Page::Radio(uri.to_string())));
            }
            // Block keeps the artist out of mixes and radios; the label
            // flips as it is clicked.
            if artist_id.is_some() {
                let blocked = app.is_artist_blocked(uri);
                let text = if blocked {
                    gettext(locale, "Unblock")
                } else {
                    gettext(locale, "Block")
                };
                if menu_item(ui, &palette, None, &text) {
                    app.actions.push(Action::SetArtistBlocked {
                        uri: uri.to_string(),
                        blocked: !blocked,
                    });
                }
            }
            // Open the artist's Credits section directly.
            if let Some(id) = artist_id
                && menu_item(ui, &palette, None, &gettext(locale, "Credits"))
            {
                app.actions.push(Action::Open(Page::ArtistSection(
                    id.to_string(),
                    ArtistSection::Credits,
                )));
            }
            let saved = app.is_saved(uri).unwrap_or(false);
            let text = if saved {
                pgettext(locale, "artist", "Unfollow")
            } else {
                pgettext(locale, "artist", "Follow")
            };
            if menu_item(ui, &palette, None, &text) {
                app.actions.push(Action::ToggleSaved(uri.to_string()));
            }
            save_later_toggle(ui, app, uri, None);
            share_submenu(ui, app, uri, ShareOpts::for_uri(uri, false));
            // Tidalfast keeps an artist's top tracks, after TIDAL's items.
            collection_download(ui, app, uri, name);
            plugin_entries(
                ui,
                app,
                util::uri_id(uri).map(|id| ContextTarget::Artist(id.to_string())),
            );
        }
        "mix" => {
            play_now(ui, app);
            play_next(ui, app);
            if menu_item(ui, &palette, None, &gettext(locale, "Add to queue")) {
                app.actions.push(Action::AddToQueue {
                    uri: uri.to_string(),
                    label: name.to_string(),
                });
            }
            if let Some(tracks) = &tracks {
                add_to_playlist(ui, app, tracks);
            } else if let Some(id) = util::uri_id(uri)
                && !app.mix_pages.contains_key(id)
            {
                app.actions
                    .push(Action::PrefetchPage(Page::Mix(id.to_string())));
            }
            collection_toggle(ui, app, uri);
            let opts = ShareOpts::for_uri(uri, false).named(name, "", 0);
            share_submenu(ui, app, uri, opts);
            collection_download(ui, app, uri, name);
            plugin_entries(
                ui,
                app,
                util::uri_id(uri).map(|id| ContextTarget::Mix(id.to_string())),
            );
        }
        _ => {
            play_now(ui, app);
            share_submenu(ui, app, uri, ShareOpts::for_uri(uri, false));
            // A music video's menu is a song's menu to plugins (TIDAL opens
            // it with `contextMenu/OPEN_MEDIA_ITEM`).
            if kind == "video" {
                plugin_entries(ui, app, track_target(uri));
            }
        }
    }
}

#[cfg(test)]
mod share_tests {
    use super::*;

    #[test]
    fn share_menu_options_follow_the_kind_and_ownership() {
        // Tracks, albums and videos: heading, link, embed.
        for uri in ["tidal:track:1", "tidal:album:2", "tidal:video:3"] {
            let opts = ShareOpts::for_uri(uri, false);
            assert!(opts.heading && opts.embed && opts.invite_playlist.is_none());
        }
        // An artist has a heading and no embed.
        let artist = ShareOpts::for_uri("tidal:artist:1", false);
        assert!(artist.heading && !artist.embed);
        // Others' playlists and mixes: no heading, embed.
        for uri in ["tidal:playlist:u", "tidal:mix:m"] {
            let opts = ShareOpts::for_uri(uri, false);
            assert!(!opts.heading && opts.embed && opts.invite_playlist.is_none());
        }
        // An own playlist: invite and link only.
        let own = ShareOpts::for_uri("tidal:playlist:u", true);
        assert_eq!(own.invite_playlist.as_deref(), Some("u"));
        assert!(!own.embed && !own.heading);
        // Ownership means nothing for a mix.
        assert!(
            ShareOpts::for_uri("tidal:mix:m", true)
                .invite_playlist
                .is_none()
        );
    }

    fn test_app(name: &str) -> App {
        let root = crate::paths::unique_test_dir(&format!("menus-{name}"));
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
        app
    }

    fn text_rect(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Option<Rect> {
        fn walk(shape: &egui::Shape, needle: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == needle => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| walk(&c.shape, needle))
    }

    #[test]
    fn picked_menu_adds_queue_many_and_excludes_videos_from_downloads() {
        let mut app = test_app("picked");
        app.settings.allow_explicit = false;
        let clean = PlayableItem::Track(
            Track {
                id: Some("10".into()),
                uri: "tidal:track:10".into(),
                name: "Clean Track".into(),
                ..Default::default()
            }
            .into(),
        );
        let explicit = PlayableItem::Track(
            Track {
                id: Some("11".into()),
                uri: "tidal:track:11".into(),
                name: "Explicit Track".into(),
                explicit: true,
                ..Default::default()
            }
            .into(),
        );
        let video = PlayableItem::Track(
            Track {
                id: Some("99".into()),
                uri: "tidal:video:99".into(),
                name: "Music Video".into(),
                ..Default::default()
            }
            .into(),
        );
        let songs = vec![clean, explicit, video.clone()];
        let ctx = egui::Context::default();
        theme::install(&ctx);

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))),
                ..Default::default()
            },
            |ui| picked_menu(ui, &mut app, &songs, None),
        );
        out.textures_delta.clear();
        let queue_pos = text_rect(&out.shapes, "Add to queue")
            .expect("picked menu must render Add to queue")
            .center();
        let download_pos = text_rect(&out.shapes, "Download")
            .expect("mixed selection must render Download")
            .center();

        // Click "Add to queue" -> QueueMany with only allowed items.
        app.actions.clear();
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))),
                    events: vec![
                        egui::Event::PointerMoved(queue_pos),
                        egui::Event::PointerButton {
                            pos: queue_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| picked_menu(ui, &mut app, &songs, None),
            );
            out.textures_delta.clear();
        }
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::QueueMany { songs }
                    if songs.len() == 2
                        && songs[0].0 == "tidal:track:10"
                        && songs[1].0 == "tidal:video:99"
            )),
            "Add to queue must queue only allowed picked items, got {:?}",
            app.actions
        );

        // Click "Download" -> DownloadOffline excludes video URI.
        app.actions.clear();
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))),
                    events: vec![
                        egui::Event::PointerMoved(download_pos),
                        egui::Event::PointerButton {
                            pos: download_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| picked_menu(ui, &mut app, &songs, None),
            );
            out.textures_delta.clear();
        }
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::DownloadOffline { uris, .. }
                    if uris == &["tidal:track:10", "tidal:track:11"]
            )),
            "Download must exclude video URIs, got {:?}",
            app.actions
        );

        // Video-only selection omits Download altogether.
        let mut only_video_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))),
                ..Default::default()
            },
            |ui| picked_menu(ui, &mut app, std::slice::from_ref(&video), None),
        );
        only_video_out.textures_delta.clear();
        assert!(
            text_rect(&only_video_out.shapes, "Download").is_none(),
            "video-only picked menu must omit Download"
        );
        app.backend.shutdown();
    }

    #[test]
    fn track_menu_video_branch_omits_radio_and_download_and_saves_video() {
        let mut app = test_app("video-track-menu");
        let video_item = PlayableItem::Track(
            Track {
                id: Some("441699021".into()),
                uri: "tidal:video:441699021".into(),
                name: "Around the World".into(),
                artists: vec![ArtistRef {
                    id: Some("1".into()),
                    name: "Daft Punk".into(),
                    ..Default::default()
                }],
                duration_ms: 240_000,
                ..Default::default()
            }
            .into(),
        );
        let row_ctx = RowContext::Context {
            uri: "tidal:playlist:p1".into(),
            editable_playlist: Some(("p1".into(), None)),
        };
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 700.0))),
                ..Default::default()
            },
            |ui| item_menu(ui, &mut app, &video_item, Some(&row_ctx), None),
        );
        out.textures_delta.clear();
        assert!(
            text_rect(&out.shapes, "Remove from playlist").is_some(),
            "playlist video menu must keep Remove from playlist"
        );
        assert!(
            text_rect(&out.shapes, "Go to track radio").is_none(),
            "video menu must omit Go to track radio"
        );
        assert!(
            text_rect(&out.shapes, "Download").is_none(),
            "video menu must omit audio Download"
        );
        assert!(
            app.saved_pending.contains("tidal:video:441699021"),
            "unknown video saved state must trigger request_contains"
        );

        let save_later_pos = text_rect(&out.shapes, "Save for Later")
            .expect("Save for Later entry")
            .center();
        app.actions.clear();
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 700.0))),
                    events: vec![
                        egui::Event::PointerMoved(save_later_pos),
                        egui::Event::PointerButton {
                            pos: save_later_pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| item_menu(ui, &mut app, &video_item, Some(&row_ctx), None),
            );
            out.textures_delta.clear();
        }
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::ToggleSaveLater { uri, entry: Some(saved) }
                    if uri == "tidal:video:441699021"
                        && matches!(saved.as_ref(), crate::save_later::Saved::Video(v) if v.id == "441699021")
            )),
            "Save for Later on video must pass Saved::Video, got {:?}",
            app.actions
        );
        app.backend.shutdown();
    }

    #[test]
    fn add_to_playlist_menu_emits_add_to_luna_context_menu() {
        let mut app = test_app("add-to-luna");
        app.settings.plugins.luna_enabled = true;
        app.plugins.start_luna(app.dirs.config.clone());
        let item = PlayableItem::Track(
            Track {
                id: Some("777".into()),
                uri: "tidal:track:777".into(),
                name: "Track".into(),
                ..Default::default()
            }
            .into(),
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 500.0))),
                ..Default::default()
            },
            |ui| add_to_playlist_menu(ui, &mut app, std::slice::from_ref(&item)),
        );
        out.textures_delta.clear();
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::OpenLunaMenu(ContextTarget::AddTo(id)) if id == "777"
            )),
            "standalone Add to playlist menu must open ContextTarget::AddTo, got {:?}",
            app.actions
        );
        app.plugins.stop_luna();
        app.backend.shutdown();
    }

    /// The same song's menu opened from another place while its first one is
    /// open (its row, then the queue's): plugins are told of it like of any
    /// other. What they had put in the first one went with it, and they were
    /// not asked again.
    #[test]
    fn the_same_songs_menu_in_another_place_is_told_to_plugins() {
        let mut app = test_app("same-song-luna");
        app.settings.plugins.luna_enabled = true;
        app.plugins.start_luna(app.dirs.config.clone());
        let item = PlayableItem::Track(
            Track {
                id: Some("777".into()),
                uri: "tidal:track:777".into(),
                name: "Track".into(),
                ..Default::default()
            }
            .into(),
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut told = Vec::new();
        for x in [30.0, 700.0] {
            let at = pos2(x, 30.0);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
                Vec::new(),
                Vec::new(),
            ] {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        for x in [10.0, 680.0] {
                            let row = ui.allocate_rect(
                                Rect::from_min_size(pos2(x, 10.0), vec2(60.0, 60.0)),
                                egui::Sense::click(),
                            );
                            widgets::show_context_menu(&row, None, app.palette, |ui| {
                                item_menu(ui, &mut app, &item, None, None);
                            });
                        }
                    },
                );
                out.textures_delta.clear();
                for action in app.actions.drain(..) {
                    if let Action::OpenLunaMenu(target) = action {
                        app.luna_menu = Some((target.clone(), 0));
                        told.push(target);
                    }
                }
            }
        }
        let song = ContextTarget::Tracks(vec!["777".into()]);
        assert_eq!(told, [song.clone(), song]);
        app.plugins.stop_luna();
        app.backend.shutdown();
    }

    #[test]
    fn artist_credits_menu_opens_artist_credits_section() {
        let mut app = test_app("artist-credits-menu");
        let artist = Artist {
            id: "42".into(),
            uri: "tidal:artist:42".into(),
            name: "Artist".into(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 600.0));
        let mut credits_pos = None;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| artist_menu(ui, &mut app, &artist),
        );
        out.textures_delta.clear();
        for clipped in &out.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Credits"
            {
                credits_pos = Some(clipped.shape.visual_bounding_rect().center());
            }
        }
        let pos = credits_pos.expect("Credits menu item must render");
        for pressed in [true, false] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ui| artist_menu(ui, &mut app, &artist),
            );
            out.textures_delta.clear();
        }
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::Open(Page::ArtistSection(id, ArtistSection::Credits)) if id == "42"
            )),
            "Artist Credits menu item must open ArtistSection::Credits, got {:?}",
            app.actions
        );
        app.backend.shutdown();
    }
}
