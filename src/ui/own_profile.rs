//! TIDAL 2.49.0 own artist profile (`Page::Artist` when `app.own_artist_id() == Some(id)`):
//! hero header, circular Share / Edit / More action row, underline All | About tabs,
//! Albums / Uploaded tracks / Playlists shelves, and About bio/social links.

use std::sync::Arc;

use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::api::bio;
use crate::api::models::{Album, Artist, Track};
use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::model::{Action, ArtistSection, Dialog, DiscographyFilter, Loadable, Page, RowContext};
use crate::studio::{ProfileTab, StudioAction, social_link_urls};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::artist::{
    ARTIST_CONTROLS_GAP, artist_bio, artist_hero_own, followers_count, heading_view_all,
    note_controls_extent, playlist_card, release_card, track_table,
};
use super::collection::header_pill_width;
use super::menus::{ShareOpts, save_later_toggle, share_items, share_submenu};
use super::{skeleton, widgets};

const ACTION_CIRCLE: f32 = 42.0;

/// What the account's own profile lists on the `All` tab.
pub(crate) struct OwnProfile {
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<crate::api::models::Playlist>,
    pub loading: bool,
}

impl OwnProfile {
    pub(crate) fn of(app: &App, page: &crate::model::ArtistPage) -> Self {
        let list = page.albums.get(DiscographyFilter::Albums.groups());
        let albums: Vec<Album> = list
            .map(|l| {
                l.items
                    .iter()
                    .filter(|a| a.album_type.as_deref() != Some("compilation"))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let tracks = match &page.top_tracks {
            Loadable::Loaded(tracks) => uploaded_tracks(tracks, &albums),
            _ => Vec::new(),
        };
        let profile = app.user_id().and_then(|user| app.profiles.get(user));
        let playlists = profile
            .and_then(Loadable::get)
            .map(|p| p.playlists.clone())
            .unwrap_or_default();
        let loading = list.is_none_or(|l| !l.loaded_once && l.error.is_none())
            || matches!(page.top_tracks, Loadable::Loading | Loadable::NotLoaded)
            || profile.is_some_and(Loadable::is_loading);
        Self {
            albums,
            tracks,
            playlists,
            loading,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.albums.is_empty() && self.tracks.is_empty() && self.playlists.is_empty()
    }
}

pub(crate) fn uploaded_tracks(tracks: &[Track], albums: &[Album]) -> Vec<Track> {
    tracks
        .iter()
        .filter(|t| {
            t.album
                .as_ref()
                .is_some_and(|a| !a.id.is_empty() && albums.iter().any(|s| s.id == a.id))
        })
        .cloned()
        .collect()
}

/// Ensures public playlists and Studio profile details are requested for the
/// signed-in account's own profile.
pub(super) fn ensure_needs(app: &mut App) {
    if let Some(user) = app.user_id().map(str::to_string)
        && !app.profiles.contains_key(&user)
    {
        app.ensure_loaded(Page::Profile(user));
    }
    if app.studio.home.needs_load() && app.network_reachable && app.is_connected() {
        app.ensure_studio();
    }
}

/// "2 fans": the count on TIDAL's own profile.
pub fn fans_label(locale: crate::i18n::Locale, count: u64) -> String {
    ngettext(
        locale,
        // Translators: {count} is how many people follow the user's own
        // artist profile, such as 2.
        "{count} fan",
        "{count} fans",
        u32::try_from(count).unwrap_or(u32::MAX),
    )
    .replace("{count}", &util::format_compact_count(count))
}

/// Renders TIDAL 2.49.0's own profile view inside `Page::Artist`.
pub(super) fn show(
    app: &mut App,
    ui: &mut egui::Ui,
    id: &str,
    artist: &Artist,
    page: &crate::model::ArtistPage,
) {
    let content = OwnProfile::of(app, page);
    let followers =
        followers_count(page, artist).or_else(|| app.studio.home.get().map(|home| home.followers));
    artist_hero_own(app, ui, artist, followers, true);
    super::plugin_dom::note(|f| {
        if let Some(p) = f.page.as_mut() {
            p.profile_poster = p.artist_header.or(p.profile_picture);
            p.profile_sections.clear();
        }
    });
    let used = own_bio(app, ui, id, page);
    own_actions(app, ui, artist, used, &content, page);
    profile_tabs(app, ui);
    ui.add_space(24.0);
    match app.studio.profile_tab {
        ProfileTab::All => all_tab(app, ui, id, &content),
        ProfileTab::About => about_tab(app, ui, page),
    }
}

fn own_bio(app: &mut App, ui: &mut egui::Ui, id: &str, page: &crate::model::ArtistPage) -> f32 {
    if matches!(&page.bio, Loadable::Loaded(Some(_))) {
        return artist_bio(app, ui, id, page);
    }
    let top = ui.cursor().top();
    if let Some(studio_bio) = app
        .studio
        .home
        .get()
        .map(|h| h.bio.trim().to_string())
        .filter(|b| !b.is_empty())
    {
        ui.add_space(4.0);
        let color = app.palette.text.gamma_multiply(0.8);
        let galley = widgets::ellipsized(
            ui,
            &studio_bio,
            theme::semibold(15.0),
            color,
            ui.available_width().min(680.0),
            2,
        );
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter().galley(rect.min, galley, color);
        return ui.cursor().top() - top;
    }
    if !matches!(&page.bio, Loadable::Loaded(None) | Loadable::Failed(_)) {
        return 0.0;
    }
    ui.add_space(4.0);
    if theme::link(
        ui,
        gettext(app.locale, "Add bio").as_ref(),
        theme::semibold(14.0),
        app.palette.text,
    )
    .clicked()
    {
        app.actions.push(Action::OpenEditProfile);
    }
    ui.cursor().top() - top
}

fn own_actions(
    app: &mut App,
    ui: &mut egui::Ui,
    artist: &Artist,
    bio_height: f32,
    content: &OwnProfile,
    page: &crate::model::ArtistPage,
) {
    let (palette, locale) = (app.palette, app.locale);
    let has_bio = matches!(&page.bio, Loadable::Loaded(Some(_)))
        || app
            .studio
            .home
            .get()
            .is_some_and(|h| !h.bio.trim().is_empty());
    ui.add_space((ARTIST_CONTROLS_GAP - bio_height).max(20.0));
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if !content.tracks.is_empty() {
            let play = header_pill_width(
                ui,
                &palette,
                Icon::PlayFilled,
                &gettext(locale, "Play"),
                true,
                132.0,
            );
            let shuffle = header_pill_width(
                ui,
                &palette,
                Icon::Shuffle,
                &gettext(locale, "Shuffle"),
                false,
                132.0,
            );
            own_play(app, artist, content, play.clicked(), shuffle.clicked());
            ui.add_space(4.0);
        }
        let share_btn = circle_action(
            ui,
            &palette,
            Icon::Share,
            gettext(locale, "Share").as_ref(),
            CircleStyle::Primary,
        );
        widgets::show_menu_popup(&share_btn, None, palette, |ui| {
            share_items(
                ui,
                app,
                &artist.uri,
                &ShareOpts::for_uri(&artist.uri, false),
            );
        });
        if circle_action(
            ui,
            &palette,
            Icon::Pencil,
            gettext(locale, "Edit").as_ref(),
            CircleStyle::Secondary,
        )
        .clicked()
        {
            app.actions.push(Action::OpenEditProfile);
        }
        let more_btn = circle_action(
            ui,
            &palette,
            Icon::Ellipsis,
            gettext(locale, "More").as_ref(),
            CircleStyle::Ghost,
        );
        widgets::show_menu_popup(&more_btn, None, palette, |ui| {
            own_more_menu(app, ui, artist, has_bio)
        });
    });
    note_controls_extent(ui, &artist.id, row.response.rect);
    ui.add_space(28.0);
}

#[derive(Clone, Copy)]
enum CircleStyle {
    Primary,
    Secondary,
    Ghost,
}

fn circle_action(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    style: CircleStyle,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(ACTION_CIRCLE), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let (fill, ink) = match style {
            CircleStyle::Primary => (
                if hovered {
                    palette.text.gamma_multiply(0.86)
                } else {
                    palette.text
                },
                palette.on_primary(),
            ),
            CircleStyle::Secondary => (
                match (palette.dark, hovered) {
                    (true, true) => Color32::from_rgb(0x2A, 0x2A, 0x30),
                    (true, false) => Color32::from_rgb(0x1E, 0x1E, 0x22),
                    (false, true) => palette.outline,
                    (false, false) => palette.surface_active,
                },
                palette.text,
            ),
            CircleStyle::Ghost => (
                if !hovered {
                    Color32::TRANSPARENT
                } else if palette.dark {
                    Color32::from_white_alpha(20)
                } else {
                    Color32::from_black_alpha(16)
                },
                palette.text,
            ),
        };
        if fill.a() > 0 {
            ui.painter()
                .circle_filled(rect.center(), ACTION_CIRCLE / 2.0, fill);
        }
        theme::paint_icon(ui, icon, rect, 18.0, ink);
    }
    theme::focus_ring(ui, &response);
    response.on_hover_text(label)
}

fn own_more_menu(app: &mut App, ui: &mut egui::Ui, artist: &Artist, has_bio: bool) {
    let palette = app.palette;
    let locale = app.locale;
    super::menus::fixed_width(ui, super::menus::MENU_WIDTH);
    if widgets::menu_item_enabled(ui, &palette, None, &gettext(locale, "Bio"), has_bio) {
        app.actions.push(Action::ShowDialog(Dialog::ArtistBio {
            id: artist.id.clone(),
        }));
    }
    if widgets::menu_item(ui, &palette, None, &gettext(locale, "Report")) {
        app.actions
            .push(Action::Studio(StudioAction::OpenReportProfile {
                entity_type: "artists".to_string(),
                entity_id: artist.id.clone(),
                entity_name: artist.name.clone(),
            }));
    }
    save_later_toggle(ui, app, &artist.uri, None);
    let opts = ShareOpts::for_uri(&artist.uri, false);
    share_submenu(ui, app, &artist.uri, opts);
    super::menus::plugin_entries(
        ui,
        app,
        Some(crate::luna::ContextTarget::Artist(artist.id.clone())),
    );
}

/// More, Share, and Edit buttons for the pinned scrolled-down bar on the user's own profile.
pub(super) fn own_buttons(
    app: &mut App,
    ui: &mut egui::Ui,
    artist: &Artist,
    share: bool,
    more: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    if more {
        let has_bio = app
            .studio
            .home
            .get()
            .is_some_and(|h| !h.bio.trim().is_empty());
        let more_btn = super::collection::captioned_button(
            ui,
            &palette,
            Icon::Ellipsis,
            &gettext(locale, "More"),
        );
        widgets::show_menu_popup(&more_btn, None, palette, |ui| {
            own_more_menu(app, ui, artist, has_bio);
        });
    }
    if share {
        let share_btn = super::collection::captioned_button(
            ui,
            &palette,
            Icon::Share,
            &gettext(locale, "Share"),
        );
        widgets::show_menu_popup(&share_btn, None, palette, |ui| {
            let opts = ShareOpts::for_uri(&artist.uri, false);
            share_items(ui, app, &artist.uri, &opts);
        });
    }
    if super::collection::captioned_button(ui, &palette, Icon::Pencil, &gettext(locale, "Edit"))
        .clicked()
    {
        app.actions.push(Action::OpenEditProfile);
    }
}

pub(super) fn own_play(
    app: &mut App,
    artist: &Artist,
    content: &OwnProfile,
    play: bool,
    shuffle: bool,
) {
    if !(play || shuffle) || content.tracks.is_empty() {
        return;
    }
    let uris: Arc<[String]> = content.tracks.iter().map(|t| t.uri.clone()).collect();
    let action = if shuffle {
        Action::ShufflePlayView {
            uris,
            context_uri: artist.uri.clone(),
        }
    } else {
        let uri = uris[0].clone();
        Action::PlayFromRow {
            context: RowContext::Uris(uris),
            uri,
            index: 0,
        }
    };
    app.actions.push(action);
}

fn profile_tabs(app: &mut App, ui: &mut egui::Ui) {
    let (palette, active) = (app.palette, app.studio.profile_tab);
    let (bar_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(bar_rect.left(), bar_rect.bottom()),
            pos2(bar_rect.right(), bar_rect.bottom()),
        ],
        Stroke::new(1.0, palette.outline),
    );
    let mut x = bar_rect.left();
    for (tab, tab_slug, label) in [
        (
            ProfileTab::All,
            "all",
            gettext(app.locale, "All").into_owned(),
        ),
        (ProfileTab::About, "about", "About".to_string()),
    ] {
        let selected = tab == active;
        let galley =
            ui.painter()
                .layout_no_wrap(label.clone(), theme::semibold(14.0), palette.text);
        let tab_w = galley.size().x + 4.0;
        let rect = Rect::from_min_size(pos2(x, bar_rect.top()), vec2(tab_w, bar_rect.height()));
        let noted_tab = super::plugin_dom::rect(rect);
        super::plugin_dom::note(|f| {
            if let Some(p) = f.page.as_mut() {
                p.profile_sections
                    .push((tab_slug.to_string(), label.clone(), selected, noted_tab));
            }
        });
        let resp = ui
            .interact(
                rect,
                ui.id().with(("own-profile-tab", tab as u8)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, &label)
        });
        super::plugin_dom::note_focus_widget(
            resp.id,
            &crate::luna::dom_anchors::keys::profile_section_tab(tab_slug),
            false,
        );
        let ink = if selected || resp.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        ui.painter().galley(
            pos2(
                rect.left() + 2.0,
                rect.center().y - galley.size().y / 2.0 - 2.0,
            ),
            galley,
            ink,
        );
        if selected {
            let y = bar_rect.bottom() - 1.0;
            ui.painter().line_segment(
                [pos2(rect.left(), y), pos2(rect.right(), y)],
                Stroke::new(2.0, palette.text),
            );
        }
        if resp.clicked() && !selected {
            app.actions
                .push(Action::Studio(StudioAction::SetProfileTab(tab)));
        }
        x += tab_w + 24.0;
    }
}

fn all_tab(app: &mut App, ui: &mut egui::Ui, id: &str, content: &OwnProfile) {
    let (palette, locale) = (app.palette, app.locale);
    if content.is_empty() {
        if content.loading {
            skeleton::shelf(ui, &palette, None, false);
        } else {
            widgets::empty_state(
                ui,
                &palette,
                Icon::User,
                &gettext(locale, "Your profile is empty"),
                &gettext(
                    locale,
                    "Start creating playlists, adding your social profiles, or uploading a track.",
                ),
            );
        }
        return;
    }
    if !content.albums.is_empty() {
        let view_all = gettext(locale, "View all");
        let opened = widgets::shelf_more(
            ui,
            &palette,
            &format!("own-albums-{id}"),
            &gettext(locale, "Albums"),
            Some(view_all.as_ref()),
            |ui| {
                for album in &content.albums {
                    release_card(app, ui, album);
                }
            },
        );
        if opened {
            app.actions.push(Action::Open(Page::ArtistSection(
                id.to_string(),
                ArtistSection::Albums,
            )));
        }
        ui.add_space(40.0);
    }
    if !content.tracks.is_empty() {
        if heading_view_all(
            app,
            ui,
            &gettext(locale, "Uploaded tracks"),
            "own-tracks-all",
        ) {
            app.actions
                .push(Action::Open(Page::ArtistTopTracks(id.to_string())));
        }
        ui.add_space(16.0);
        track_table(
            app,
            ui,
            &Page::Artist(id.to_string()),
            "own-tracks",
            &content.tracks,
            5,
        );
        ui.add_space(40.0);
    }
    if !content.playlists.is_empty() {
        let title = gettext(locale, "Playlists");
        widgets::shelf(ui, &palette, &format!("own-playlists-{id}"), &title, |ui| {
            for playlist in &content.playlists {
                playlist_card(app, ui, playlist);
            }
        });
        ui.add_space(40.0);
    }
}

fn about_tab(app: &mut App, ui: &mut egui::Ui, page: &crate::model::ArtistPage) {
    let (palette, locale) = (app.palette, app.locale);
    let bio_text = app
        .studio
        .home
        .get()
        .map(|h| h.bio.trim().to_string())
        .filter(|b| !b.is_empty())
        .or_else(|| plain_bio(&page.bio.get()?.as_ref()?.text));
    theme::text(ui, "Bio", theme::bold(18.0), palette.text);
    ui.add_space(8.0);
    if let Some(text) = bio_text {
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .font(theme::regular(14.5))
                    .color(palette.text.gamma_multiply(0.86)),
            )
            .wrap(),
        );
    } else if theme::link(
        ui,
        gettext(locale, "Add bio").as_ref(),
        theme::semibold(14.0),
        palette.text,
    )
    .clicked()
    {
        app.actions.push(Action::OpenEditProfile);
    }
    let entries = app
        .studio
        .home
        .get()
        .map(|h| social_link_urls(&h.external_links))
        .unwrap_or_default();
    if !entries.is_empty() {
        ui.add_space(28.0);
        theme::text(ui, "Links", theme::bold(18.0), palette.text);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for (label, url) in entries {
                if social_link_chip(ui, &palette, label).clicked() {
                    app.actions.push(Action::OpenUrl(url));
                }
            }
        });
    }
    ui.add_space(28.0);
    if theme::pill_button(ui, &palette, &gettext(locale, "My Activity"), false).clicked() {
        app.actions.push(Action::Open(Page::MyActivity));
    }
}

fn plain_bio(raw: &str) -> Option<String> {
    let text = bio::parse(raw)
        .into_iter()
        .map(|p| {
            p.into_iter()
                .map(|piece| match piece {
                    bio::BioPiece::Text(t) | bio::BioPiece::Link { text: t, .. } => t,
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    (!text.trim().is_empty()).then_some(text)
}

fn social_link_chip(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), theme::semibold(13.0), palette.text);
    let size = vec2(galley.size().x + 42.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            palette.surface_active
        } else {
            palette.surface_hover
        };
        ui.painter().rect_filled(rect, CornerRadius::same(17), fill);
        let icon_rect =
            Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(14.0));
        theme::paint_icon(ui, Icon::ExternalLink, icon_rect, 13.0, palette.secondary);
        ui.painter().galley(
            pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0),
            galley,
            palette.text,
        );
    }
    theme::focus_ring(ui, &response);
    response
}
