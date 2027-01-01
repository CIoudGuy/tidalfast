//! Window layout: panels, overlays, keyboard shortcuts.

use std::sync::Arc;

pub mod activity;
mod activity_local;
pub mod album_credits;
pub mod album_extras;
pub mod artist;
pub mod audio_output;
pub mod backdrop;
pub mod blocked;
pub mod collection;
pub mod compact;
mod cover_tilt;
pub mod css_motion;
pub(crate) mod cursor;
pub(crate) mod dialogs;
pub mod downloads;
pub mod equalizer;
pub mod explore;
pub mod feed;
mod font_stamp;
#[cfg(test)]
mod header_art_tests;
pub mod home;
mod home_feeds;
pub mod insights;
mod keys;
pub mod library;
pub mod login;
mod luna_canvas;
pub(crate) mod luna_settings;
mod luna_video;
mod lyrics;
pub mod lyrics_follow;
#[cfg(test)]
mod menu_box_tests;
pub mod menus;
mod motion_events;
pub(crate) mod now_playing;
mod now_playing_video;
mod on_region;
#[cfg(test)]
mod on_region_tests;
pub mod own_profile;
pub mod page_options;
#[cfg(test)]
mod plugins_over_native_tests;

/// Whether a music video's picture-in-picture window is open (tests).
#[cfg(test)]
pub(crate) fn now_playing_video_pip_open(ctx: &egui::Context) -> bool {
    now_playing_video::pip_open(ctx)
}
pub(crate) mod player_background;
pub mod player_bar;
pub(crate) mod player_utility;
pub mod plugin_dom;
pub mod plugin_slots;
pub mod plugin_windows;
pub mod plugins;
pub mod profile;
pub mod profile_edit;
pub mod purchases;
pub(crate) mod quality_pill;
pub mod queue;
pub mod radio;
pub mod release_notes;
pub mod save_later;
pub mod scroll_anchor;
pub mod search;
pub mod settings;
pub mod shadow_shader;
pub mod sidebar;
pub mod skeleton;
pub mod sticky;
pub mod studio;
mod theme_boxes;
#[cfg(test)]
mod theme_boxes_tests;
#[cfg(test)]
mod theme_edges_tests;
pub mod theme_gradient;
pub mod theme_layout;
pub mod theme_motion;
pub mod theme_preview;
pub mod theme_studio;
#[cfg(test)]
mod tidal_parity_tests;
pub mod titlebar;
pub mod topbar;
mod typing;
mod update;
pub mod upload_record;
pub mod uploads;
pub mod videos;
pub mod widgets;

use egui::{Align2, Color32, Context, CornerRadius, Frame, Id, Margin, Rect, Stroke, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::backend::AuthStatus;
use crate::model::{Loadable, Page, Toast, ToastKind};
use crate::theme::{self, Icon};

/// A part of the pass the benchmark's browse run measures, until the value
/// is dropped (demo builds; nothing otherwise).
macro_rules! part {
    ($name:literal) => {{
        #[cfg(feature = "demo")]
        let part = crate::bench::Part::start($name);
        #[cfg(not(feature = "demo"))]
        let part = NoPart;
        part
    }};
}

/// What [`part!`] gives outside demo builds: nothing to measure.
#[cfg(not(feature = "demo"))]
struct NoPart;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let _part = part!("frame");
    // A test frame starts once every artwork fetch before it has answered.
    #[cfg(test)]
    app.backend.art().wait_idle();
    let ctx = ui.ctx().clone();
    let ctx = &ctx;
    dialogs::note_popup_open_before_ui(ctx);
    let signed_in = app.is_connected() && app.user.is_some();
    keys::handle(app, ctx, signed_in);
    // Native theme full-window canvas paints underneath everything, before any
    // Luna plugin backdrop canvas (e.g. immersive-bloom, audio-visualizer).
    let native = crate::native_theme::active();
    if let Some(nt) = native.as_deref() {
        crate::native_theme::paint::paint_canvas(ui, ui.max_rect(), nt, Some(app.backend.art()));
    }
    // Backgrounds Luna theme plugins set on the page, under everything.
    plugin_dom::paint_page(ui);
    skeleton::hold_still(ctx, !app.network_reachable);
    let connecting = matches!(app.auth, AuthStatus::Connecting | AuthStatus::Starting)
        || (app.is_connected() && app.user.is_none());
    // Over the page's own background, like the title bar it pushes down.
    // Always there, of no height with no line: a panel that came and went
    // would change the ids of what follows, and close the open menu.
    egui::Panel::top("context-menu-line")
        .exact_size(plugin_dom::context_menu_line())
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |_| ());
    let view = signed_in && now_playing::open(app);
    // The view slides up over the page and back down; the page stays drawn
    // under it until it covers the window.
    let slide = if signed_in {
        now_playing::slide(ctx, view)
    } else {
        0.0
    };
    let covered = slide >= 1.0;
    let window = ui.max_rect();
    let offset = ((1.0 - slide) * window.height()).round();
    if covered {
        now_playing::backdrop(app, ui);
    }
    let row = if signed_in { row_shift(ctx) } else { 0.0 };
    // When a theme pulls the content row up under the title bar (e.g.
    // `position: absolute` or negative margin on `_bar_`), keep its room so
    // the page and sidebar paint beneath it, then composite the bar on top.
    let titlebar_over = row < 0.0
        && signed_in
        && !covered
        && titlebar::visible(ctx)
        && !plugin_dom::hidden(crate::luna::dom_anchors::keys::BAR);
    if titlebar_over {
        titlebar::keep_room(ui);
    } else {
        titlebar::show(app, ui);
    }
    if !signed_in {
        login::show(app, ui, connecting);
        update::show(app, ctx);
        toasts(app, ctx, 20.0);
        window_controls(ui, &app.palette, app.locale);
        window_resize(ui);
        return;
    }
    // With TIDAL's title bar only that strip drags the window.
    if titlebar_spans_window(
        cfg!(target_os = "macos"),
        crate::window::custom_titlebar() && !titlebar::visible(ctx),
    ) {
        titlebar_drag(
            ui,
            Rect::from_min_size(
                ui.max_rect().min,
                vec2(
                    ui.max_rect().width(),
                    theme::top_bar_height() + theme::titlebar_inset(ui.ctx()),
                ),
            ),
        );
    }
    if !crate::window::fixed_size() {
        plugin_window_minimum(ctx);
    }
    if !covered && slide > 0.0 {
        // The backdrop's part behind the player bar, which stays on top.
        let bar = Rect::from_min_max(
            pos2(
                window.left(),
                window.bottom() - player_bar::reserved_height(ctx),
            ),
            window.max,
        );
        now_playing::backdrop_in(app, ui, window.translate(vec2(0.0, offset)), bar);
    }
    // A floating bar (radiant-lyrics, a theme) is TIDAL's fixed
    // `#footerPlayer` lifted off the window's edges: the page runs on under
    // it to the window's bottom and shows round it, so the bar is drawn
    // after the page. Its room is kept for the panels beside the page.
    let page_under_bar = !covered
        && (player_bar::page_runs_under(ctx)
            || (slide <= 0.0 && player_bar::glass_filters_page(&app.palette)));
    if page_under_bar {
        player_bar::keep_room(ui);
    } else {
        let _part = part!("player bar");
        player_bar::show(app, ui);
    }
    now_playing_video::picture_in_picture(app, ctx);
    let above_bar = ui.available_rect_before_wrap();
    // A theme that moves TIDAL's content row from under its title bar
    // (the cotton candy family pulls it 30 points up under the bar)
    // moves the sidebar, the header and the page with it; what goes
    // above the room left here is cut off at the window's top while the
    // title bar composites over it, or at the bar's foot otherwise.
    let row_room = Rect::from_min_max(pos2(above_bar.left(), above_bar.top() + row), above_bar.max);
    plugin_dom::note(|f| f.shell.main = plugin_dom::rect(row_room));
    if covered {
        now_playing::show(app, ui);
    } else {
        // How far the page reaches past the bar's top: to the window's
        // bottom when it runs under the bar.
        let under = if page_under_bar {
            (window.bottom() - above_bar.bottom()).max(0.0)
        } else {
            0.0
        };
        let (reach, inset) = if native.is_some() {
            (0.0, 0.0)
        } else {
            plugin_dom::theme_layout(ctx).map_or((0.0, 0.0), |l| (l.main_reach, l.main_inset))
        };
        let clip_top = if titlebar_over {
            window.top()
        } else {
            above_bar.top()
        };
        let mut moved_row = (row != 0.0).then(|| {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row_room)
                    .layout(*ui.layout()),
            );
            child.set_clip_rect(ui.clip_rect().intersect(Rect::from_min_max(
                pos2(ui.clip_rect().left(), clip_top),
                ui.clip_rect().max,
            )));
            child
        });
        {
            let ui = match moved_row.as_mut() {
                Some(child) => child,
                None => &mut *ui,
            };
            let page_left = if reach > 0.0 {
                // `#main`'s left padding: its content starts that far in.
                Some(sidebar_over_page(app, ui, reach) + inset)
            } else {
                let _part = part!("sidebar");
                sidebar::show(app, ui);
                None
            };
            if app.theme_studio.is_open() {
                theme_studio::reserve_right_room(ctx, ui);
            }
            if app.show_lyrics_panel {
                lyrics::side_panel(app, ui);
            }
            match page_left {
                Some(left) => {
                    // The page starts where the sidebar's slot is left over
                    // by the reach the theme gives it, and the sidebar
                    // floats over the rest.
                    let mut room = ui.available_rect_before_wrap();
                    room.min.x = left.clamp(room.min.x, room.max.x);
                    // `#main` clips at its padding box: what lies in its
                    // left padding (the header art box, `left: 0` of
                    // `main`) shows there, left of the content.
                    let pad = inset.min(room.min.x - ui.available_rect_before_wrap().min.x);
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(room));
                    page.set_clip_rect(padded(room, pad).intersect(ui.clip_rect()));
                    central(app, &mut page, under, pad);
                }
                None => {
                    central(app, ui, under, 0.0);
                }
            }
        }
        keep_room_for_panels(app, ctx);
        player_bar::paint_shade(ui, window, slide);
        player_bar::paint_docked_shadow(ui, slide);
        if page_under_bar {
            let _part = part!("player bar");
            player_bar::show_over_page(app, ui, window);
            player_bar::paint_docked_shadow(ui, slide);
        }
        if slide > 0.0 {
            now_playing_sliding(app, ui, window, above_bar, offset);
        }
        if titlebar_over {
            titlebar::show_over_page(app, ui, window);
        }
    }
    // TIDAL's play queue floats over the page and the now-playing view
    // (yields the right edge while Theme Studio is open so they never collide).
    if !app.theme_studio.is_open() {
        queue::floating_panel(app, ui);
    }
    // Positioned elements Luna plugins add to `body`.
    plugin_slots::floating(ui);
    title_bar_shadow(ctx);
    plugins::editor_window(app, ctx);
    dialogs::show(app, ctx);
    theme_studio::draw(ctx, app);
    let record_result = upload_record::draw_record_overlay(ctx, &mut app.studio.record);
    app.handle_record_overlay_result(record_result);
    if app.plugins.pending_program().is_some() {
        dialogs::program_prompt(app, ctx);
    } else if app.plugins.pending_permission().is_some() {
        dialogs::permission_prompt(app, ctx);
    } else {
        dialogs::plugin_message_box(app, ctx);
    }
    update::show(app, ctx);
    widgets::cancel_drag_on_escape(ctx);
    widgets::drag_ghost(ctx, &app.palette, app.locale);
    toasts(app, ctx, player_bar::reserved_height(ctx) + 16.0);
    // Now Playing paints over a dark backdrop even in Light mode (unless a
    // theme explicitly lightens it), so keep window caption buttons high-contrast.
    let controls_palette = {
        use crate::native_theme::RegionKind;
        if view {
            now_playing::title_palette(app, ctx)
        } else if titlebar::visible(ctx) {
            on_region::palette(&app.palette, RegionKind::Titlebar)
        } else if app.theme_studio.is_open() {
            app.palette
        } else if app.show_lyrics_panel {
            on_region::beside_page(&app.palette)
        } else {
            on_region::palette(&app.palette, RegionKind::Topbar)
        }
    };
    window_controls(ui, &controls_palette, app.locale);
    window_resize(ui);
    cursor::apply(ctx);
    keys::note_text_edit_focus(ctx);
}

/// The sidebar of a theme that lays the page under it (`#main` pulled left
/// by `reach` and as wide as the window): drawn on a layer above the page,
/// which keeps the room left of the sidebar's slot after the reach. Returns
/// the page's left edge.
fn sidebar_over_page(app: &mut App, ui: &mut egui::Ui, reach: f32) -> f32 {
    let room = ui.available_rect_before_wrap();
    let clip = room.intersect(ui.clip_rect());
    let mut placed = None;
    // An area of its own, so that it is drawn over what the page puts on
    // layers of its own (a plain layer is drawn under every area).
    egui::Area::new(Id::new("theme-sidebar-over-page"))
        .order(egui::Order::Middle)
        .fixed_pos(room.min)
        .constrain(false)
        // Interactable, or the hit test skips the layer and the sidebar's
        // rows take no click. The area itself senses nothing, and holds
        // only its start (what `over` lays out does not grow it), so it takes
        // nothing from the page.
        .interactable(true)
        .sense(egui::Sense::hover())
        .show(&ui.ctx().clone(), |ui| {
            let mut over = ui.new_child(egui::UiBuilder::new().max_rect(room));
            over.set_clip_rect(clip);
            let now = sidebar::place(app, &mut over);
            // The pointer on it is over the sidebar for `:hover`, not over
            // the page that reaches under it.
            plugin_dom::float_host(crate::luna::dom_anchors::keys::SIDEBAR, now.visible);
            // What the sidebar covers is not the page's to hover or click.
            over.interact(
                now.visible,
                Id::new("theme-sidebar-over-page-block"),
                egui::Sense::hover(),
            );
            placed = Some(now);
        });
    let placed = placed.expect("the area draws its contents");
    room.left() + (placed.slot - reach).max(0.0)
}

/// The now-playing view part of the way up: drawn on its own layer moved
/// `offset` down, and shown only above the player bar.
fn now_playing_sliding(
    app: &mut App,
    ui: &mut egui::Ui,
    window: Rect,
    above_bar: Rect,
    offset: f32,
) {
    let layer = egui::LayerId::new(egui::Order::Middle, Id::new("now-playing-sliding"));
    // Over the page and what floats on it (a theme's sidebar card), but
    // under the play queue, which floats over the view in TIDAL as it does
    // once the view is up: its header and cover slid over the queue.
    ui.ctx().move_to_top(layer);
    ui.ctx().set_sublayer(layer, queue::floating_layer());
    ui.ctx().set_transform_layer(
        layer,
        egui::emath::TSTransform::from_translation(vec2(0.0, offset)),
    );
    // In layer coordinates, what is on screen above the bar and below the
    // panel's top edge: the wash, scrim and cover never reach past it.
    let clip = above_bar.intersect(above_bar.translate(vec2(0.0, -offset)));
    let mut child = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(above_bar));
    child.set_clip_rect(clip);
    let full = Rect::from_min_max(above_bar.min, pos2(window.right(), window.bottom()));
    now_playing::backdrop_in(app, &mut child, full, clip);
    now_playing::show(app, &mut child);
}

/// The main window's narrowest width with these panels open: their least
/// widths and the page's.
fn main_min_width(page: f32, sidebar: bool, beside: f32) -> f32 {
    let sidebar = if sidebar {
        SIDEBAR_MIN_WIDTH
    } else {
        sidebar::RAIL_WIDTH
    };
    (sidebar + beside + page).max(crate::window::MAIN_MIN_SIZE[0])
}

/// The least width of what is docked right of the page.
pub(crate) fn docked_beside_page(app: &App) -> f32 {
    let mut width = 0.0;
    if app.show_lyrics_panel {
        width += theme::SIDE_PANEL_MIN_WIDTH;
    }
    if app.theme_studio.is_open() {
        width += theme_studio::PANEL_WIDTH;
    }
    width
}

/// A plugin's limit on the window's smallest size (SmallWindow's
/// `setMinimumSize`); `None` leaves the window's own.
pub(crate) fn plugin_min_size(ctx: &Context) -> Option<[u32; 2]> {
    ctx.data(|data| data.get_temp::<Option<[u32; 2]>>(Id::new("plugin-min-size")))
        .flatten()
}

/// Set (or lift, with `None`) a plugin's limit on the window's smallest size.
pub(crate) fn set_plugin_min_size(ctx: &Context, limit: Option<[u32; 2]>) {
    ctx.data_mut(|data| data.insert_temp(Id::new("plugin-min-size"), limit));
    ctx.request_repaint();
}

/// The sidebar's narrowest width.
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 210.0;

/// Keep the window's minimum size where a plugin (SmallWindow) put it, in
/// every view; `true` while the plugin's limit replaces the panels' room.
/// Lifting the limit sends the window's own minimum again.
fn plugin_window_minimum(ctx: &Context) -> bool {
    let sent_id = Id::new("plugin-min-sent");
    let Some(limit) = plugin_min_size(ctx) else {
        if ctx.data_mut(|data| data.remove_temp::<egui::Vec2>(sent_id).is_some()) {
            let own = crate::window::MAIN_MIN_SIZE;
            ctx.data_mut(|data| data.insert_temp(Id::new("main-min-width"), own[0]));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(own[0], own[1])));
        }
        return false;
    };
    ctx.data_mut(|data| data.remove_temp::<f32>(Id::new("main-min-width")));
    let limit = vec2(limit[0] as f32, limit[1] as f32);
    if ctx.data(|data| data.get_temp::<egui::Vec2>(sent_id)) != Some(limit) {
        ctx.data_mut(|data| data.insert_temp(sent_id, limit));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(limit));
    }
    true
}

/// Raise the window's minimum width while the Lyrics or Customize are docked
/// beside the page, so even at its narrowest the page keeps the room its top
/// bar needs (#624), and lower it again once they close. Window managers
/// that tile ignore the minimum; the panels still give way there.
fn keep_room_for_panels(app: &App, ctx: &Context) {
    if crate::window::fixed_size() {
        return;
    }
    if plugin_window_minimum(ctx) {
        return;
    }
    let width = main_min_width(
        topbar::least_width(ctx),
        app.settings.sidebar_visible,
        docked_beside_page(app),
    )
    .round();
    let id = Id::new("main-min-width");
    let sent = ctx.data(|data| data.get_temp::<f32>(id));
    // The window starts at MAIN_MIN_SIZE, so there is nothing to send until
    // the panels need more.
    if sent.unwrap_or(crate::window::MAIN_MIN_SIZE[0]) != width {
        ctx.data_mut(|data| data.insert_temp(id, width));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(vec2(
            width,
            crate::window::MAIN_MIN_SIZE[1],
        )));
    }
}

/// How a resizable side panel fits beside the page.
pub(crate) struct PanelFit {
    /// The widths the panel may take this frame.
    pub range: std::ops::RangeInclusive<f32>,
    /// Whether the room the page needs holds the panel under the width the
    /// person chose for it.
    pub yielding: bool,
}

/// Fit a side panel between `range` and the page beside it. The panel gives
/// up width, down to its minimum, so the page keeps `room_for_page`, the
/// least its top bar needs (#624). The width chosen for the panel stays in
/// the settings and comes back once the window widens again.
///
/// `room` is what the panel and everything after it share.
pub(crate) fn yielding_panel(
    ctx: &Context,
    id: &str,
    range: std::ops::RangeInclusive<f32>,
    chosen: f32,
    room: f32,
) -> PanelFit {
    let (min, max) = range.into_inner();
    let max = max.min(room).max(min);
    let width = chosen.clamp(min, max);
    // egui remembers the width the panel last drew at, a clamped one too.
    // Hand it back the chosen width whenever there is room for more.
    let id = Id::new(id);
    if let Some(mut state) = egui::containers::panel::PanelState::load(ctx, id)
        && state.outer_rect.width() + 0.5 < width
    {
        state.outer_rect.set_width(width);
        ctx.data_mut(|data| data.insert_persisted(id, state));
    }
    PanelFit {
        range: min..=max,
        yielding: max < chosen - 0.5,
    }
}

/// Whether a panel's new width is one the person chose: it moved while not
/// held back by the page, or by their own drag.
pub(crate) fn panel_width_chosen(ctx: &Context, id: &str, fit: &PanelFit) -> bool {
    !fit.yielding || ctx.is_being_dragged(Id::new(id).with("__resize"))
}

/// Keeps the most recent loading preview of each metadata type available to
/// the loaded hero as an artwork fallback. The fixed typed slot bounds this to
/// one playlist, album, artist, and show instead of scanning known metadata on
/// every loaded frame.
fn loading_preview<T>(
    ctx: &Context,
    key: &str,
    details: &Loadable<T>,
    known: impl FnOnce() -> Option<T>,
) -> Option<Arc<T>>
where
    T: Send + Sync + 'static,
{
    let memory_id = Id::new("collection-loading-preview");
    let key = Id::new(key);
    if details.get().is_some() {
        ctx.data(|data| data.get_temp::<(Id, Arc<T>)>(memory_id))
            .filter(|(stored_key, _)| *stored_key == key)
            .map(|(_, preview)| preview)
    } else {
        let preview = known().map(Arc::new);
        ctx.data_mut(|data| match &preview {
            Some(preview) => {
                data.insert_temp(memory_id, (key, Arc::clone(preview)));
            }
            None => data.remove::<(Id, Arc<T>)>(memory_id),
        });
        preview
    }
}

/// The cover TIDAL lays behind an album, playlist, mix or radio header.
pub(crate) struct CoverBackdrop {
    /// A small copy of the cover; blurred, stretched across the header.
    url: String,
    /// An album's: TIDAL's desktop app lays the album's cover itself (a
    /// large copy, not blurred) under a 60 % black veil.
    sharp: Option<String>,
}

pub(crate) fn cover_backdrop(app: &mut App) -> Option<CoverBackdrop> {
    // TIDAL draws the art in its dark scheme whatever colours a theme
    // gives the page: TidalCustomTheme's pink page keeps the album's art
    // under its header. A light native theme's page has dark hero words,
    // so gate on `app.palette.dark` when a native theme is active.
    let dark = if crate::native_theme::is_active() {
        app.palette.dark
    } else {
        app.palette.dark || app.scheme_dark()
    };
    if !dark {
        return None;
    }
    let album = matches!(app.page(), Page::Album(_) | Page::AlbumCredits(_));
    let images = match app.page().clone() {
        Page::Playlist(id) => app
            .playlist_pages
            .get(&id)
            .and_then(|page| page.playlist.get())
            .or_else(|| app.known_playlist(&id))
            .map(|playlist| playlist.images.clone()),
        Page::Album(id) | Page::AlbumCredits(id) => app
            .album_pages
            .get(&id)
            .and_then(|page| page.album.get())
            .or_else(|| app.known_album(&id))
            .map(|album| album.images.clone()),
        Page::Mix(id) => app
            .mix_pages
            .get(&id)
            .and_then(|page| page.mix.get())
            .map(|mix| mix.images.clone()),
        Page::Radio(seed) => Some(app.radio_images(&seed)),
        _ => None,
    }?;
    let sharp = album
        .then(|| pick_image(&images, app.art_px(1280.0)))
        .flatten()
        .map(str::to_string);
    pick_image(&images, 80)
        .map(str::to_string)
        .map(|url| CoverBackdrop { url, sharp })
}

/// Holds the open page's header art as its blurred copy (a white pixel),
/// as it is once made, so a test draws the header's wash.
#[cfg(test)]
pub(crate) fn hold_cover_backdrop_for_test(app: &mut App, ctx: &egui::Context) {
    if let Some(backdrop) = cover_backdrop(app) {
        app.softened_covers.hold_wash_for_test(ctx, &backdrop.url);
    }
}

/// How much black lies over the top of an album's backdrop (TIDAL's
/// `linear-gradient(rgba(0,0,0,.6), #000)`), and over a playlist's, mix's
/// or radio's blurred one (`.4`).
const ALBUM_VEIL: f32 = 0.6;
const BLURRED_VEIL: f32 = 0.4;

/// The box of TIDAL's `._dataContainer::before` in `page`: its top 450
/// points, or the height a theme gives the box. Its containing block is
/// `main`, the scroll container, so a percentage is of the page's own box,
/// not of its content: TIDAL 2.46.0 draws Sunken Tidal's, Giorgeous' and
/// Lunallena's `height: 100%` as tall as `main` (captured, 1153 points in a
/// 1183-point window), the cover fading to black at its foot and the rows
/// further down on the page's own black.
pub(crate) fn cover_backdrop_rect(page: Rect) -> Rect {
    let height =
        plugin_dom::before_height(crate::luna::dom_anchors::keys::PAGE_DATA, page.height())
            .unwrap_or(if native_header_art().full_height {
                page.height()
            } else {
                COVER_BACKDROP_HEIGHT
            });
    Rect::from_min_size(page.min, vec2(page.width(), height))
}

/// What the native theme makes of the header art.
fn native_header_art() -> crate::native_theme::HeaderArtSpec {
    crate::native_theme::active().map_or_else(Default::default, |nt| nt.header_art)
}

/// TIDAL's header art box: the page's top 450 points.
const COVER_BACKDROP_HEIGHT: f32 = 450.0;

/// The blur TIDAL 2.46.0 gives a playlist's (and a mix's or radio's)
/// header art box, `._dataContainer_::before { filter: blur(50px) }`: the
/// whole box, so its edges are soft and its black foot runs on into the
/// page. An album's box is not blurred.
const COVER_BACKDROP_BLUR: f32 = 50.0;

/// TIDAL's `._dataContainer::before`: the cover scaled to cover the page's
/// top 450 points, under black fading to solid black at the foot. An
/// album's cover is laid as it is under 60 % black; a playlist's, mix's or
/// radio's is blurred 50 px under 40 %, painted from a pre-blurred small
/// texture. TIDAL's page is as black as that foot; a native theme's may be a
/// colour, a gradient or a picture, so there the cover fades into it.
fn paint_cover_backdrop(
    app: &mut App,
    ui: &mut egui::Ui,
    page: Rect,
    backdrop: &CoverBackdrop,
    left_clip: f32,
) {
    let header = cover_backdrop_rect(page);
    let key = crate::luna::dom_anchors::keys::PAGE_DATA;
    let theme = native_header_art();
    // A playlist's box is blurred as a whole, a theme's own `filter` on it
    // in TIDAL's place: its foot runs on below it, about three blurs.
    let blur =
        plugin_dom::before_blur(key)
            .or(theme.blur_px)
            .unwrap_or(if backdrop.sharp.is_none() {
                COVER_BACKDROP_BLUR
            } else {
                0.0
            });
    let reach = Rect::from_min_max(header.min, pos2(header.max.x, header.max.y + 3.0 * blur));
    let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(header));
    // `main` clips at its padding box, left of the content's own clip.
    let mut clip = ui.clip_rect();
    clip.min.x = clip.min.x.min(left_clip);
    layer.set_clip_rect(if header.height() > COVER_BACKDROP_HEIGHT {
        // A box taller than the page moves up with it: what scrolls into
        // view from below is clipped to the page once the page's scroll is
        // known (`scroll_backdrop`).
        reach.intersect(Rect::from_min_max(
            clip.min,
            pos2(clip.max.x, f32::INFINITY),
        ))
    } else {
        reach.intersect(clip)
    });
    let foot = if crate::native_theme::is_active() {
        Color32::TRANSPARENT
    } else {
        Color32::BLACK
    };
    // Themes restyle that box (`[class^=_dataContainer_]::before`): drop
    // the art, tint it, frost it.
    if !theme.hidden && !plugin_dom::before_image_removed(key) {
        let art = app.backend.art().clone();
        let start = paint_list_end(&layer);
        let own = plugin_dom::before_art(key).or_else(|| {
            (theme.plain || theme.brightness.is_some()).then(|| plugin_dom::BeforeArt {
                cover_alone: theme.plain,
                brightness: theme.brightness.unwrap_or(1.0),
            })
        });
        // A theme's own `blur()` on an album's box (Abyss Neptune's
        // `blur(10px) brightness(0.4)`): the cover blurred by that much at the
        // size the box shows it (`cover`, a square cover as wide as the box's
        // longer side), soft-edged as the playlist's is. Until that copy is
        // made the sharp cover stands in. A playlist's box is the cover
        // blurred by its blur (TIDAL's 50, a theme's own: Abyss Neptune's
        // 10 again) at the size the box shows it too: a box a theme makes
        // wider or taller (Lunallena's 2377 by 1153) shows the cover larger,
        // so less blurred against it. Until that copy is made the
        // pre-blurred wash stands in.
        let playlist = matches!(app.page(), Page::Playlist(_));
        let soft = (blur > 0.5)
            .then(|| {
                let side = header.width().max(header.height()).max(1.0);
                let sigma = blur * crate::images::SOFT_SIDE / side;
                app.softened_covers
                    .blurred_to(ui.ctx(), &art, &backdrop.url, sigma)
            })
            .flatten();
        let sharp = soft.is_none()
            && backdrop
                .sharp
                .as_deref()
                .is_some_and(|url| widgets::paint_backdrop_image(&layer, url, header, Some(&art)));
        let tinted = (sharp || soft.is_some())
            .then(|| {
                if backdrop.sharp.is_some() {
                    plugin_dom::album_art_multiply()
                } else if playlist {
                    plugin_dom::playlist_art_multiply()
                } else {
                    None
                }
            })
            .flatten();
        if let Some(texture) = soft {
            let veil = if backdrop.sharp.is_some() {
                ALBUM_VEIL
            } else {
                BLURRED_VEIL
            };
            let shade = tinted.unwrap_or_else(|| widgets::veil_shade(veil, foot));
            let shade = own.map_or(shade, |own| own.shade(shade));
            // A playlist's box shows the cover's top (no
            // `background-position`), an album's its middle.
            let position = if playlist {
                egui::Vec2::ZERO
            } else {
                widgets::CENTRED
            };
            widgets::paint_cover_wash_blurred(&layer, &texture, header, shade, blur, position);
        } else if let (true, Some(own)) = (sharp, own) {
            // The theme's own picture or brightness on the box.
            let (top, foot) =
                own.shade(tinted.unwrap_or_else(|| widgets::veil_shade(ALBUM_VEIL, foot)));
            let end = paint_list_end(&layer);
            widgets::multiply_painted(&layer, start, end, header, top, foot);
        } else if let Some((top, foot)) = tinted {
            let end = paint_list_end(&layer);
            widgets::multiply_painted(&layer, start, end, header, top, foot);
        } else if sharp {
            let (top, foot) = widgets::veil_shade(ALBUM_VEIL, foot);
            let end = paint_list_end(&layer);
            widgets::multiply_painted(&layer, start, end, header, top, foot);
        } else if let Some(texture) = app.softened_covers.wash(ui.ctx(), &art, &backdrop.url) {
            // Until the large copy is in, the blurred one stands in.
            let veil = if backdrop.sharp.is_some() {
                ALBUM_VEIL
            } else {
                BLURRED_VEIL
            };
            // An album's and a playlist's box multiply the cover by the
            // theme's base tokens.
            let tokens = if backdrop.sharp.is_some() {
                plugin_dom::album_art_multiply()
            } else if matches!(app.page(), Page::Playlist(_)) {
                plugin_dom::playlist_art_multiply()
            } else {
                None
            };
            let shade = tokens.unwrap_or_else(|| widgets::veil_shade(veil, foot));
            let shade = own.map_or(shade, |own| own.shade(shade));
            // A playlist's box sets no `background-position` (TIDAL 2.47.0's
            // `._dataContainer_9f47346::before`): the cover's top shows, the
            // sky of a landscape, where an album's shows its middle.
            let position = if matches!(app.page(), Page::Playlist(_)) {
                egui::Vec2::ZERO
            } else {
                widgets::CENTRED
            };
            widgets::paint_cover_wash_blurred(&layer, &texture, header, shade, blur, position);
        }
    }
    plugin_dom::paint_host_layers(&layer, key, header);
}

/// TIDAL's `#main` box across (its left edge and width) for the page laid
/// in `page`, where the theme's rules make its width other than the room
/// Tidalfast gives the page ([`theme_layout::ThemeLayout::main_width`]).
/// `main` starts its left padding before the page's content, and the
/// sidebar's slot is what lies left of `main` and the width it reaches
/// under the sidebar.
fn main_box(app: &App, ctx: &egui::Context, page: Rect) -> Option<(f32, f32)> {
    if crate::native_theme::is_active() {
        return None;
    }
    let layout = plugin_dom::theme_layout(ctx)?;
    let window = ctx.content_rect();
    let left = page.left() - layout.main_inset;
    let sidebar = (left - window.left() + layout.main_reach).max(0.0);
    let width = layout.main_width(sidebar, window.width(), app.show_queue_panel)?;
    Some((left, width))
}

/// `room` reaching `pad` points further left: `#main`'s padding box round
/// its content.
fn padded(mut room: Rect, pad: f32) -> Rect {
    room.min.x -= pad.max(0.0);
    room
}

/// The page, in the room `ui` has left, reaching `under` points further
/// down (under a floating player bar); `pad` points of `#main`'s left
/// padding lie left of that room, inside its clip.
fn central(app: &mut App, ui: &mut egui::Ui, under: f32, pad: f32) -> egui::Id {
    let palette = app.palette;
    app.palette = plugin_dom::over_picture(palette);
    let id = central_page(app, ui, under, pad);
    app.palette = palette;
    id
}

fn central_page(app: &mut App, ui: &mut egui::Ui, under: f32, pad: f32) -> egui::Id {
    if under <= 0.0 {
        return page_panel(app, ui, 0.0);
    }
    let mut room = ui.available_rect_before_wrap();
    room.max.y += under;
    // Down to the window's foot; a page a theme pulls up under the title
    // bar stays cut off at its foot.
    let mut clip = ui.clip_rect().union(room);
    clip.min.y = ui.clip_rect().top();
    let clip = clip.intersect(ui.ctx().content_rect());
    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(room));
    page.set_clip_rect(clip.intersect(padded(room, pad)));
    page_panel(app, &mut page, under)
}

fn show_uploads_with_folders(app: &mut App, ui: &mut egui::Ui, folder_id: Option<&str>) {
    let filter = app.studio.upload_filter;
    let (open_folder, folders, filtered_album_ids) = match folder_id {
        None => {
            let listing = app.studio.root_listing.get();
            let folders = listing.map(|l| l.folders.clone()).unwrap_or_default();
            let filtered = if filter != crate::api::tidal::studio::UploadFilter::All {
                listing.map(|l| l.album_ids.clone())
            } else {
                None
            };
            (None, folders, filtered)
        }
        Some(id) => {
            let listing = app.studio.folder_listings.get(id).and_then(|l| l.get());
            let folders = listing.map(|l| l.folders.clone()).unwrap_or_default();
            let filtered = Some(listing.map(|l| l.album_ids.clone()).unwrap_or_default());
            let open_folder = app.studio.folder_meta(id).cloned();
            (open_folder, folders, filtered)
        }
    };
    let toast = app.studio.folder_toast.clone();
    let mut folder_actions = Vec::new();
    let view = uploads::UploadsFolderView {
        filter,
        open_folder: open_folder.as_ref(),
        folders: &folders,
        filtered_album_ids: filtered_album_ids.as_deref(),
        toast: toast.as_deref(),
    };
    uploads::show_with_folders(app, ui, Some(view), &mut folder_actions);
    app.handle_upload_folder_actions(folder_actions);
}

fn page_panel(app: &mut App, ui: &mut egui::Ui, under: f32) -> egui::Id {
    let palette = app.palette;
    let native = crate::native_theme::active();
    let main_fill = match native.as_deref() {
        Some(nt) => {
            if plugin_dom::clears_fill(crate::luna::dom_anchors::keys::MAIN) {
                Color32::TRANSPARENT
            } else {
                let key = crate::luna::dom_anchors::keys::MAIN;
                let fill = nt.main_surface_fill();
                if fill.a() == 255 || plugin_dom::fill(key).is_some() {
                    plugin_dom::surface(key, fill)
                } else {
                    fill
                }
            }
        }
        None => plugin_dom::surface(crate::luna::dom_anchors::keys::MAIN, palette.window),
    };
    // Where `#main`'s padding box starts: the content's own panel clips at
    // its content box.
    let main_left = ui.clip_rect().left();
    egui::CentralPanel::default()
        .frame(Frame::new().fill(main_fill))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            plugin_dom::page_rect(rect);
            plugin_dom::paint_host_layers(ui, crate::luna::dom_anchors::keys::MAIN, rect);
            // The page's backdrop (tint, cover, portrait) belongs to the page:
            // painted here at the top, then moved up with the page once the
            // scroll area knows how far it is scrolled this frame.
            let backdrop_start = paint_list_end(ui);
            // TIDAL lays the backdrop under its main column only: beside an
            // open play queue it stops at the panel (the portraits centre on
            // the column, and the top bar over the panel stays black).
            let reserve = queue::reserve_for(app, ui.ctx(), rect);
            let backdrop_rect =
                Rect::from_min_max(rect.min, pos2(rect.right() - reserve, rect.bottom()));
            // TIDAL's `main` (its black page) stops at the open queue's
            // column too: round the panel the document's own fill shows,
            // which a theme's base colour token sets (Catppuccin's navy),
            // and not a theme's fill for `main` (Sunken Tidal's grey).
            if native.is_none()
                && reserve > 0.0
                && let Some(body) = plugin_dom::queue_column_fill(plugin_dom::surface(
                    crate::luna::dom_anchors::keys::MAIN,
                    palette.window,
                ))
            {
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(backdrop_rect.right(), rect.top()), rect.max),
                    0.0,
                    body,
                );
            }
            if let Some(backdrop) = cover_backdrop(app) {
                // The header art box is `main`'s width, which a theme's
                // queue wrapper margins or `min-width` can take past the
                // window (Lunallena's 2377 of 2137): the cover is scaled
                // and centred on that box.
                let mut art_rect = backdrop_rect;
                if let Some((left, width)) = main_box(app, ui.ctx(), rect) {
                    art_rect.min.x = left;
                    art_rect.max.x = left + width;
                }
                // Down, the box is `main`'s: below its top margin, as
                // high as the theme makes `main` (Lunallena macOS's 100
                // down and the window's height, its foot below the
                // window's). Otherwise `main` is as high as the content
                // row, down to the window's foot under a docked player
                // bar (TIDAL's `_hasDockedPlayer`: Sunken Tidal's
                // `height: 100%` box is 1153 high in a 1183 window).
                let row = (ui.ctx().content_rect().bottom() - rect.top()).max(rect.height());
                let (top, height) = if native.is_some() {
                    (0.0, None)
                } else {
                    plugin_dom::theme_layout(ui.ctx())
                        .map_or((0.0, None), |l| (l.main_top, l.main_height(row)))
                };
                art_rect.min.y += top;
                art_rect.max.y = art_rect.min.y + height.unwrap_or(row - top);
                paint_cover_backdrop(app, ui, art_rect, &backdrop, main_left);
            }
            if let Page::Artist(id) = app.page().clone() {
                artist::backdrop(app, ui, backdrop_rect, &id);
            }
            let backdrop_end = paint_list_end(ui);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            // egui fades a scrolled page's edge into the panel's plain
            // colour, which shows as a pale band over a cover's tint; the
            // page casts a shadow under the header instead.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            downloads::offline_banner(app, ui);
            let header_tab = topbar::show(app, ui);
            sticky::clear(ui.ctx());
            let page = app.page().clone();
            // The open play queue takes its width from the page, as in
            // TIDAL: the page and its pinned bar lie beside the panel (the
            // top bar above keeps its full width).
            let mut body = ui.available_rect_before_wrap();
            // A theme that takes back `#main`'s room for the header lays the
            // page under it (the header is drawn over the page then). With a
            // frosted NativeTheme topbar, content also scrolls underneath so
            // GPU backdrop blur filters live scrolled page content.
            let native_topbar_glass =
                plugin_dom::native_shell(crate::native_theme::RegionKind::Topbar)
                    .is_some_and(|nt| nt.region.has_glass());
            let under_header = if native_topbar_glass {
                (body.top() - rect.top()).max(0.0)
            } else if native.is_some() {
                0.0
            } else {
                let flow = plugin_dom::theme_layout(ui.ctx()).map(|l| l.flow);
                flow.map_or(0.0, |f| f.page_under_header(body.top() - rect.top()))
            };
            body.min.y -= under_header;
            let reserve = queue::reserve_for(app, ui.ctx(), body);
            // Its id is anchored independently of ancestor wrappers (`central`,
            // `moved_row`, `page_left`, queue panel), so the page keeps its
            // scroll position when switching between docked and floating/glass
            // themes or toggling side panels.
            let mut host = ui.new_child(
                egui::UiBuilder::new()
                    .id(egui::Id::new("tidalfast-page-body"))
                    .max_rect(Rect::from_min_max(
                        body.min,
                        pos2(body.right() - reserve, body.bottom()),
                    ))
                    .layout(*ui.layout()),
            );
            host.set_clip_rect(host.max_rect().intersect(ui.clip_rect()));
            let mut area = egui::ScrollArea::vertical()
                .id_salt(("page", page.encode()))
                .auto_shrink([false, false]);
            if let Some(offset) = app.demo_scroll {
                area = area.vertical_scroll_offset(offset);
            }
            // A Luna plugin scrolled `main` (scroll-to-playing).
            if let Some(top) = plugin_dom::take_scroll_top(crate::luna::dom_anchors::keys::MAIN) {
                area = area.vertical_scroll_offset(top);
            }
            let prev_scroll_style = apply_scrollbar_theme(&mut host);
            let scroll =
                crate::autoscroll::show(&mut host, area, egui::Vec2b::new(false, true), |ui| {
                    if let Some(prev) = &prev_scroll_style {
                        *ui.style_mut() = (**prev).clone();
                    }
                    // `#main`'s and `.mainContent`'s top margins and
                    // paddings a theme sets move the page's content (the
                    // cotton candy family's 18 down, Sugarcoat's 56). One
                    // that pulls it up under the header moved the body up
                    // (`page_under_header`); its first 4 points are here.
                    // Record `scroll_anchor::content_start` after the frosted
                    // header spacer (and compensate `finish`'s top by the same
                    // `under_header`) so toggling frosted topbar never shifts
                    // anchored scroll offsets.
                    if native_topbar_glass && under_header > 0.0 {
                        ui.add_space(under_header);
                    }
                    scroll_anchor::content_start(ui);
                    // A plugin's own page (AltPlay's library) goes first in
                    // `main`, across its width; while it hides the page it
                    // stands in for, it is the page.
                    if plugin_slots::inline(
                        ui,
                        crate::luna::dom_anchors::keys::MAIN,
                        crate::luna::dom::Position::Prepend,
                    ) && plugin_dom::hidden(crate::luna::dom_anchors::keys::PAGE)
                    {
                        return;
                    }
                    if !native_topbar_glass && native.is_none() {
                        let shift = plugin_dom::theme_layout(ui.ctx()).map_or(0.0, |l| l.flow.page);
                        if shift != 0.0 {
                            ui.add_space(shift.max(-4.0));
                        }
                    }
                    Frame::new()
                        .inner_margin(Margin {
                            left: widgets::PAGE_PADDING as i8,
                            right: widgets::PAGE_PADDING as i8,
                            top: 4,
                            bottom: 48,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            // Offline mode: a page whose data was never read says
                            // so instead of waiting for it.
                            if app.offline_blank(&page) {
                                widgets::page_column(ui, |ui| downloads::offline_blank(app, ui));
                                return;
                            }
                            // Opening a page has no transition: cached content
                            // shows at once (only a skeleton's reveal fades).
                            let _part = part!("page");
                            match page {
                                Page::Home => home::show(app, ui),
                                Page::Feed => {
                                    widgets::page_column(ui, |ui| feed::show(app, ui));
                                }
                                Page::TopSongs => collection::top_songs(app, ui),
                                Page::Search => search::show(app, ui),
                                Page::LikedSongs => {
                                    widgets::page_column(ui, |ui| collection::liked(app, ui));
                                }
                                Page::Profile(id) => {
                                    widgets::page_column(ui, |ui| profile::show(app, ui, &id));
                                }
                                Page::Shelf(path) => {
                                    if let Some(folder_id) = library::folder_page_id(&path) {
                                        let folder_id = folder_id.to_string();
                                        widgets::page_column(ui, |ui| {
                                            library::show_folder(app, ui, &folder_id);
                                        });
                                    } else {
                                        widgets::page_column(ui, |ui| {
                                            explore::show(app, ui, &path);
                                        });
                                    }
                                }
                                Page::Downloaded => {
                                    widgets::page_column(ui, |ui| collection::downloaded(app, ui));
                                }
                                Page::Videos => {
                                    widgets::page_column(ui, |ui| videos::show(app, ui));
                                }
                                Page::Purchases => {
                                    widgets::page_column(ui, |ui| purchases::show(app, ui));
                                }
                                Page::Uploads => {
                                    widgets::page_column(ui, |ui| {
                                        show_uploads_with_folders(app, ui, None);
                                    });
                                }
                                Page::Studio => {
                                    widgets::page_column(ui, |ui| studio::show(app, ui));
                                }
                                Page::Insights => {
                                    widgets::page_column(ui, |ui| insights::show(app, ui));
                                }
                                Page::UploadFolder(id) => {
                                    widgets::page_column(ui, |ui| {
                                        show_uploads_with_folders(app, ui, Some(&id));
                                    });
                                }
                                Page::SaveForLater => {
                                    widgets::page_column(ui, |ui| save_later::show(app, ui));
                                }
                                Page::Albums | Page::Artists | Page::Playlists | Page::Mixes => {
                                    widgets::page_column(ui, |ui| library::show(app, ui, page));
                                }
                                Page::Playlist(id) => {
                                    widgets::page_column(ui, |ui| {
                                        collection::playlist(app, ui, &id);
                                    });
                                }
                                Page::Album(id) => {
                                    widgets::page_column(ui, |ui| collection::album(app, ui, &id));
                                }
                                Page::AlbumCredits(id) => {
                                    widgets::page_column(ui, |ui| {
                                        album_credits::page(app, ui, &id);
                                    });
                                }
                                Page::Artist(id) => {
                                    widgets::feed_column(ui, |ui| artist::show(app, ui, &id));
                                }
                                Page::Mix(id) => {
                                    widgets::page_column(ui, |ui| radio::mix(app, ui, &id));
                                }
                                Page::ArtistSection(id, section) => {
                                    widgets::page_column(ui, |ui| {
                                        artist::section(app, ui, &id, section)
                                    });
                                }
                                Page::ArtistTopTracks(id) => {
                                    widgets::page_column(ui, |ui| artist::top_tracks(app, ui, &id));
                                }
                                Page::Radio(seed) => {
                                    widgets::page_column(ui, |ui| radio::radio(app, ui, &seed));
                                }
                                Page::Queue => queue::page(app, ui),
                                Page::Settings => settings::show(app, ui),
                                Page::Plugins => plugins::show(app, ui),
                                Page::MyActivity => {
                                    widgets::page_column(ui, |ui| activity::overview(app, ui));
                                }
                                Page::TopArtists => {
                                    widgets::page_column(ui, |ui| activity::top_artists(app, ui));
                                }
                                // The plugin's own elements, drawn first in `main`
                                // above, are the page.
                                Page::PluginPage(_) => {}
                            }
                        });
                    // Under a floating bar the page's end scrolls up above it.
                    if under > 0.0 {
                        ui.add_space(under);
                    }
                });
            // A page that moved what is above the view asks for the view to
            // follow (see `scroll_anchor`).
            let anchor_top = scroll.inner_rect.top()
                + if native_topbar_glass {
                    under_header
                } else {
                    0.0
                };
            scroll_anchor::finish(
                ui.ctx(),
                scroll.id,
                scroll.state.offset.y,
                scroll.content_size.y - scroll.inner_rect.height(),
                anchor_top,
            );
            plugin_dom::main_scroll(
                ui,
                scroll.state.offset.y,
                scroll.content_size.y,
                scroll.inner_rect,
            );
            scroll_backdrop(
                ui,
                backdrop_start,
                backdrop_end,
                scroll.state.offset.y,
                Rect::from_min_max(pos2(rect.left().min(main_left), rect.top()), rect.max),
            );
            if header_tab.is_none() && !native_topbar_glass {
                header_shadow(ui, scroll.inner_rect, scroll.state.offset.y, palette.dark);
            }
            let sticky_area = Rect::from_min_max(
                pos2(
                    scroll.inner_rect.left(),
                    scroll.inner_rect.top() + under_header,
                ),
                scroll.inner_rect.max,
            );
            sticky::show(app, ui, sticky_area);
            if let Page::Artist(id) = app.page().clone() {
                artist::sticky_header(app, ui, sticky_area, &id, scroll.state.offset.y);
            }
            if let Some(tab) = header_tab {
                // Placed from the page area's top, above the room it keeps.
                let page = egui::Rect::from_min_max(
                    egui::pos2(scroll.inner_rect.left(), rect.top()),
                    scroll.inner_rect.max,
                );
                topbar::show_tab(app, ui, tab, page);
            }
            scroll.id
        })
        .inner
}

/// Where the next shape painted into `ui`'s layer will go.
fn paint_list_end(ui: &egui::Ui) -> egui::layers::ShapeIdx {
    let layer = ui.layer_id();
    ui.ctx()
        .graphics_mut(|graphics| graphics.entry(layer).next_idx())
}

/// Moves the shapes from `start` to `end` up by the page's scroll offset,
/// clipped to the page, so the backdrop scrolls with the page instead of
/// staying put behind it.
fn scroll_backdrop(
    ui: &egui::Ui,
    start: egui::layers::ShapeIdx,
    end: egui::layers::ShapeIdx,
    offset: f32,
    page: Rect,
) {
    if end.0 <= start.0 {
        return;
    }
    let layer = ui.layer_id();
    let shift = egui::emath::TSTransform::from_translation(vec2(0.0, -offset));
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        for index in start.0..end.0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                clipped.clip_rect = shift.mul_rect(clipped.clip_rect).intersect(page);
                if offset != 0.0 {
                    clipped.shape.transform(shift);
                }
            });
        }
    });
}

/// The shadow the header casts on a page scrolled under it. TIDAL fades
/// its header veil in once the page leaves the top (`opacity .2s`). Dark in
/// both themes, lighter over a light page.
fn header_shadow(ui: &egui::Ui, page: Rect, scrolled: f32, dark: bool) {
    let depth = crate::motion::progress(
        ui.ctx(),
        Id::new("header-shadow"),
        scrolled > 0.5,
        crate::motion::tidal::HEADER,
    );
    if depth <= 0.0 {
        return;
    }
    let strength = if dark { 110.0 } else { 36.0 };
    let rect = Rect::from_min_size(page.min, vec2(page.width(), 14.0));
    widgets::paint_vertical_gradient(
        ui,
        rect,
        egui::Color32::from_black_alpha((strength * depth) as u8),
        egui::Color32::TRANSPARENT,
    );
}

/// Makes `rect` drag the borderless window. Register it before child widgets so
/// they keep their clicks.
pub fn titlebar_drag(ui: &mut egui::Ui, rect: egui::Rect) {
    let fullscreen = ui
        .ctx()
        .input(|input| input.viewport().fullscreen.unwrap_or(false));
    if fullscreen || !(cfg!(target_os = "macos") || crate::window::custom_titlebar()) {
        return;
    }
    let response = ui.interact(
        rect,
        ui.id().with("titlebar-drag"),
        egui::Sense::click_and_drag(),
    );
    cursor::keep_arrow(ui.ctx(), response.id);
    if crate::window::custom_titlebar() && response.double_clicked() {
        let maximized = ui
            .ctx()
            .input(|input| input.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else if (crate::window::custom_titlebar() && response.drag_started())
        || (cfg!(target_os = "macos")
            && response.is_pointer_button_down_on()
            && ui.input(|input| input.pointer.primary_pressed())
            && crate::window::macos_titlebar_should_drag())
    {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Without a native title bar, the top of every panel drags the window, not
/// only the page's top bar.
const fn titlebar_spans_window(on_macos: bool, custom_titlebar: bool) -> bool {
    on_macos || custom_titlebar
}

const WINDOW_RESIZE_BORDER: f32 = 5.0;
#[cfg(target_os = "linux")]
const LINUX_CONTROLS_MARGIN: f32 = 14.0;
const WINDOW_RESIZE_CORNER: f32 = 10.0;
#[cfg(target_os = "linux")]
const WINDOWS_WINDOW_CONTROLS_WIDTH: f32 = 3.0 * 36.0 + WINDOW_RESIZE_BORDER;
/// Windows' caption buttons in the title bar: 46 wide each.
#[cfg(not(target_os = "linux"))]
const WINDOWS_WINDOW_CONTROLS_WIDTH: f32 = 3.0 * CAPTION_BUTTON_WIDTH;
#[cfg(not(target_os = "linux"))]
const CAPTION_BUTTON_WIDTH: f32 = 46.0;
/// The caption row: the custom Windows header's height, or Linux's buttons
/// with their margin.
#[cfg(not(target_os = "linux"))]
const WINDOWS_WINDOW_CONTROLS_HEIGHT: f32 = titlebar::HEIGHT;
#[cfg(target_os = "linux")]
const WINDOWS_WINDOW_CONTROLS_HEIGHT: f32 = 36.0 + WINDOW_RESIZE_BORDER;
// The 760-point minimum with the default 250-point sidebar leaves 510 points.
const WINDOWS_MIN_INLINE_TOPBAR_WIDTH: f32 = 510.0 + WINDOWS_WINDOW_CONTROLS_WIDTH;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WindowControlsReservation {
    pub topbar_width: f32,
    pub topbar_top: f32,
    pub queue_top: f32,
    pub lyrics_top: f32,
}

const fn windows_chrome_visible(on_windows: bool, fullscreen: bool) -> bool {
    on_windows && !fullscreen
}

/// A theme's shadow on TIDAL's title bar, over the window under it
/// ([`plugin_dom::paint_title_bar_shadow`]): from Tidalfast's own title bar
/// where it shows, else from TIDAL's 30-point bar just above the window,
/// whose place the system's title bar takes ([`row_shift`]). Not in full
/// screen, nor on macOS, where TIDAL draws no such bar.
fn title_bar_shadow(ctx: &egui::Context) {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    if cfg!(target_os = "macos") || fullscreen || crate::native_theme::is_active() {
        return;
    }
    let window = ctx.content_rect();
    let bar = if titlebar::visible(ctx) {
        Rect::from_min_size(window.min, vec2(window.width(), titlebar::HEIGHT))
    } else {
        Rect::from_min_max(
            pos2(window.left(), window.top() - theme_layout::TITLE_BAR),
            pos2(window.right(), window.top()),
        )
    };
    plugin_dom::paint_title_bar_shadow(ctx, window, bar);
}

/// How far a theme moves TIDAL's content row from its title bar's foot
/// ([`theme_layout::Flow::row`]), in points down. Tidalfast's window shows
/// TIDAL's Windows app from under its title bar (the system's title bar,
/// or Tidalfast's own, takes that bar's place), so the row moves as it does
/// there. In full screen there is no title bar to lie under, and TIDAL on
/// macOS draws none (its traffic lights sit in the header).
pub(crate) fn row_shift(ctx: &egui::Context) -> f32 {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    if cfg!(target_os = "macos") || fullscreen || crate::native_theme::is_active() {
        return 0.0;
    }
    plugin_dom::theme_layout(ctx).map_or(0.0, |l| l.flow.row)
}

fn windows_chrome_visible_here(ctx: &egui::Context) -> bool {
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    windows_chrome_visible(crate::window::custom_titlebar(), fullscreen)
}

const fn controls_reservation(
    on_windows: bool,
    fullscreen: bool,
    queue: bool,
    lyrics: bool,
    topbar_width: f32,
    controls_width: f32,
) -> WindowControlsReservation {
    let mut space = WindowControlsReservation {
        topbar_width: 0.0,
        topbar_top: 0.0,
        queue_top: 0.0,
        lyrics_top: 0.0,
    };
    if windows_chrome_visible(on_windows, fullscreen) && controls_width > 0.0 {
        if queue {
            space.queue_top = WINDOWS_WINDOW_CONTROLS_HEIGHT;
        } else if lyrics {
            space.lyrics_top = WINDOWS_WINDOW_CONTROLS_HEIGHT;
        } else if topbar_width
            < WINDOWS_MIN_INLINE_TOPBAR_WIDTH - WINDOWS_WINDOW_CONTROLS_WIDTH + controls_width
        {
            space.topbar_top = WINDOWS_WINDOW_CONTROLS_HEIGHT;
        } else {
            space.topbar_width = controls_width;
        }
    }
    space
}

/// Left-hand Linux controls sit above the sidebar's navigation rows.
pub(super) fn linux_left_controls_inset(ctx: &egui::Context) -> f32 {
    #[cfg(target_os = "linux")]
    if windows_chrome_visible_here(ctx) && !crate::window::linux_window_controls().left.is_empty() {
        return WINDOWS_WINDOW_CONTROLS_HEIGHT;
    }
    let _ = ctx;
    0.0
}

pub(super) fn window_controls_reservation(
    ctx: &egui::Context,
    queue: bool,
    lyrics: bool,
    topbar_width: f32,
) -> WindowControlsReservation {
    if titlebar::visible(ctx) {
        // The controls live in the title bar above everything.
        return controls_reservation(false, false, queue, lyrics, topbar_width, 0.0);
    }
    let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
    let custom = crate::window::custom_titlebar();
    #[cfg(target_os = "linux")]
    let width = if custom {
        let right = &crate::window::linux_window_controls().right;
        right.len() as f32 * 36.0
            + if right.is_empty() {
                0.0
            } else {
                LINUX_CONTROLS_MARGIN
            }
    } else {
        0.0
    };
    #[cfg(not(target_os = "linux"))]
    let width = WINDOWS_WINDOW_CONTROLS_WIDTH;
    controls_reservation(custom, fullscreen, queue, lyrics, topbar_width, width)
}

/// Where a panel at the window's right edge starts: under the title bar, or
/// under the window's own buttons where they lie over the page.
pub(super) fn right_dock_top(ctx: &egui::Context) -> f32 {
    titlebar::height(ctx) + window_controls_reservation(ctx, true, false, 0.0).queue_top
}

/// Draws caption controls over the outermost header on both Windows and Linux.
pub fn window_controls(ui: &mut egui::Ui, palette: &theme::Palette, locale: crate::i18n::Locale) {
    use crate::i18n::gettext;
    use crate::window::WindowButton;
    if !windows_chrome_visible_here(ui.ctx()) {
        return;
    }
    let maximized = ui
        .ctx()
        .input(|input| input.viewport().maximized.unwrap_or(false));
    #[cfg(target_os = "linux")]
    let groups = {
        let controls = crate::window::linux_window_controls();
        [
            (false, controls.left.as_slice()),
            (true, controls.right.as_slice()),
        ]
    };
    #[cfg(not(target_os = "linux"))]
    let groups = [(
        true,
        [
            crate::window::WindowButton::Minimize,
            crate::window::WindowButton::Maximize,
            crate::window::WindowButton::Close,
        ]
        .as_slice(),
    )];
    // Windows centres its 36-point buttons in the custom header's height.
    let (margin, top, spacing) = if cfg!(target_os = "linux") {
        (14.0, 14.0, 8.0)
    } else {
        (0.0, 0.0, 0.0)
    };
    for (right, buttons) in groups {
        if buttons.is_empty() {
            continue;
        }
        egui::Area::new(egui::Id::new(if right {
            "windows-window-controls"
        } else {
            "window-controls-left"
        }))
        .anchor(
            if right {
                Align2::RIGHT_TOP
            } else {
                Align2::LEFT_TOP
            },
            vec2(if right { -margin } else { margin }, top),
        )
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            // The app's ordinary buttons have wide text padding. Caption icons
            // need equal padding so a 28-point button stays circular.
            #[cfg(target_os = "linux")]
            {
                ui.spacing_mut().button_padding = vec2(6.0, 6.0);
            }
            ui.horizontal(|ui| {
                for &button in buttons {
                    let (icon, tooltip, command, _linux_icon) = match button {
                        WindowButton::Minimize => (
                            Icon::Minus,
                            gettext(locale, "Minimize"),
                            egui::ViewportCommand::Minimized(true),
                            (0, "bytes://linux-window-minimize.svg"),
                        ),
                        WindowButton::Maximize => (
                            if maximized { Icon::Copy } else { Icon::Square },
                            if maximized {
                                gettext(locale, "Restore")
                            } else {
                                gettext(locale, "Maximize")
                            },
                            egui::ViewportCommand::Maximized(!maximized),
                            if maximized {
                                (3, "bytes://linux-window-restore.svg")
                            } else {
                                (1, "bytes://linux-window-maximize.svg")
                            },
                        ),
                        WindowButton::Close => (
                            Icon::X,
                            gettext(locale, "Close"),
                            egui::ViewportCommand::Close,
                            (2, "bytes://linux-window-close.svg"),
                        ),
                    };
                    let slot = match command {
                        egui::ViewportCommand::Minimized(_) => 0,
                        egui::ViewportCommand::Maximized(_) => 1,
                        _ => 2,
                    };
                    let btn_key = crate::luna::dom_anchors::keys::BAR_BUTTONS[slot].0;
                    let btn_look = plugin_dom::anchor_look(btn_key);
                    let default_ink = if cfg!(target_os = "linux") {
                        palette.text
                    } else {
                        palette.secondary
                    };
                    let icon_ink = plugin_dom::look_text(btn_key, btn_look.as_deref(), default_ink);
                    #[cfg(target_os = "linux")]
                    let response = {
                        let image = if let Some(bytes) = crate::window::LINUX_ICONS
                            .get()
                            .and_then(|icons| icons[_linux_icon.0].as_deref())
                        {
                            egui::Image::from_bytes(_linux_icon.1, bytes)
                                .fit_to_exact_size(vec2(16.0, 16.0))
                                .tint(icon_ink)
                        } else {
                            icon.image(icon_ink, 16.0)
                        }
                        .alt_text(tooltip.as_ref());
                        let button = egui::Button::image(image).frame_when_inactive(false);
                        ui.add_sized(
                            egui::Vec2::splat(28.0),
                            button
                                .frame_when_inactive(true)
                                .fill(palette.surface_hover)
                                .corner_radius(egui::CornerRadius::same(14)),
                        )
                    };
                    #[cfg(not(target_os = "linux"))]
                    let response = {
                        let close = matches!(button, WindowButton::Close);
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(CAPTION_BUTTON_WIDTH, titlebar::HEIGHT),
                            egui::Sense::click(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                ui.is_enabled(),
                                tooltip.as_ref(),
                            )
                        });
                        if ui.is_rect_visible(rect) {
                            let (hover_fill, pressed_fill) = caption_fills(palette, close);
                            let bg = if response.is_pointer_button_down_on() {
                                Some(pressed_fill)
                            } else if response.hovered() {
                                Some(hover_fill)
                            } else {
                                None
                            };
                            if let Some(bg) = bg {
                                ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, bg);
                            }
                            let glyph_ink = caption_glyph_ink(icon_ink, close, bg.is_some());
                            let glyph_rect = egui::Rect::from_center_size(
                                rect.center(),
                                egui::Vec2::splat(12.0),
                            );
                            icon.image(glyph_ink, 12.0).paint_at(ui, glyph_rect);
                        }
                        theme::focus_ring(ui, &response);
                        response
                    };
                    // TIDAL's window button, the glyph its `svg`.
                    let glyph = egui::Rect::from_center_size(
                        response.rect.center(),
                        egui::Vec2::splat(if cfg!(target_os = "linux") {
                            16.0
                        } else {
                            12.0
                        }),
                    );
                    plugin_dom::part_layer(ui, crate::luna::dom_anchors::keys::BAR_CONTROLS);
                    plugin_dom::note(|f| {
                        f.shell.bar_buttons[slot] = plugin_dom::rect(response.rect)
                            .zip(plugin_dom::rect(glyph))
                            .map(|(b, i)| [b, i]);
                    });
                    let response = response.on_hover_text(tooltip.as_ref());
                    if response.clicked() {
                        ui.ctx().send_viewport_cmd(command);
                    }
                }
            });
        });
    }
}

/// Windows' caption feedback: a subtle wash over Minimize and Maximize while
/// hovered (light wash on dark surfaces, dark wash on light surfaces), crimson
/// under Close, and a white glyph on hovered/pressed Close.
#[cfg(not(target_os = "linux"))]
fn caption_fills(palette: &theme::Palette, close: bool) -> (egui::Color32, egui::Color32) {
    if close {
        (
            egui::Color32::from_rgb(232, 17, 35),
            egui::Color32::from_rgb(174, 13, 26),
        )
    } else if palette.dark {
        (
            egui::Color32::from_white_alpha(55),
            egui::Color32::from_white_alpha(32),
        )
    } else {
        (
            egui::Color32::from_black_alpha(20),
            egui::Color32::from_black_alpha(36),
        )
    }
}

#[cfg(not(target_os = "linux"))]
fn caption_glyph_ink(
    icon_ink: egui::Color32,
    close: bool,
    hovered_or_pressed: bool,
) -> egui::Color32 {
    if close && hovered_or_pressed {
        egui::Color32::WHITE
    } else {
        icon_ink
    }
}

fn window_resize(ui: &mut egui::Ui) {
    let (fullscreen, maximized) = ui.ctx().input(|input| {
        (
            input.viewport().fullscreen.unwrap_or(false),
            input.viewport().maximized.unwrap_or(false),
        )
    });
    if !window_resize_enabled(crate::window::custom_titlebar(), fullscreen, maximized) {
        return;
    }

    let Some(position) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    let Some(direction) = resize_direction(ui.ctx().content_rect(), position) else {
        return;
    };
    ui.ctx().set_cursor_icon(direction.1);
    if ui.input(|input| input.pointer.primary_pressed()) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction.0));
    }
}

const fn window_resize_enabled(on_windows: bool, fullscreen: bool, maximized: bool) -> bool {
    on_windows && !fullscreen && !maximized
}

fn resize_direction(
    window: Rect,
    position: egui::Pos2,
) -> Option<(egui::ResizeDirection, egui::CursorIcon)> {
    if !window.contains(position) {
        return None;
    }
    let [left, right, top, bottom] = [
        position.x - window.left(),
        window.right() - position.x,
        position.y - window.top(),
        window.bottom() - position.y,
    ];
    let mut x = i8::from(right <= WINDOW_RESIZE_BORDER) - i8::from(left <= WINDOW_RESIZE_BORDER);
    let mut y = i8::from(bottom <= WINDOW_RESIZE_BORDER) - i8::from(top <= WINDOW_RESIZE_BORDER);
    if y != 0 {
        x = i8::from(right <= WINDOW_RESIZE_CORNER) - i8::from(left <= WINDOW_RESIZE_CORNER);
    }
    if x != 0 {
        y = i8::from(bottom <= WINDOW_RESIZE_CORNER) - i8::from(top <= WINDOW_RESIZE_CORNER);
    }
    use egui::{CursorIcon as C, ResizeDirection as D};
    match (x, y) {
        (-1, -1) => Some((D::NorthWest, C::ResizeNwSe)),
        (1, -1) => Some((D::NorthEast, C::ResizeNeSw)),
        (-1, 1) => Some((D::SouthWest, C::ResizeNeSw)),
        (1, 1) => Some((D::SouthEast, C::ResizeNwSe)),
        (-1, 0) => Some((D::West, C::ResizeHorizontal)),
        (1, 0) => Some((D::East, C::ResizeHorizontal)),
        (0, -1) => Some((D::North, C::ResizeVertical)),
        (0, 1) => Some((D::South, C::ResizeVertical)),
        _ => None,
    }
}

pub fn blend(base: Color32, tint: Color32, amount: f32) -> Color32 {
    let a = egui::Rgba::from(base);
    let b = egui::Rgba::from(tint);
    let mixed = a * (1.0 - amount) + b * amount;
    let mut color = Color32::from(mixed);
    color[3] = 255;
    color
}

/// How long a toast stays, its fades included. Errors stay longer than
/// confirmations, since they are read, not just glanced at.
pub(crate) fn toast_life(kind: &ToastKind) -> std::time::Duration {
    match kind {
        ToastKind::Info => std::time::Duration::from_millis(5500),
        ToastKind::Error => std::time::Duration::from_millis(8000),
    }
}

/// A toast's opacity at `age` seconds: TIDAL's notifications fade in and
/// out (`fadeIn` / `fadeOut .5s ease`); with less motion it is simply there.
fn toast_opacity(age: f32, life: f32, reduced: bool) -> f32 {
    let fade = crate::motion::tidal::TOAST;
    if reduced {
        return if age < life { 1.0 } else { 0.0 };
    }
    if age < TOAST_IN {
        fade.ease.at(age / TOAST_IN)
    } else if age > life - fade.seconds {
        1.0 - fade.ease.at((age - (life - fade.seconds)) / fade.seconds)
    } else {
        1.0
    }
}

/// When `toast` next changes on screen: every frame while it fades,
/// otherwise when its fade-out starts. Under the pointer its clock is
/// stopped, and the pointer leaving wakes the frame by itself.
pub(crate) fn toast_wake(toast: &Toast, reduced: bool) -> std::time::Duration {
    if toast.hover_since.is_some() {
        return std::time::Duration::from_secs(60);
    }
    let fade = crate::motion::tidal::TOAST.seconds;
    let life = toast_life(&toast.kind).as_secs_f32();
    let age = toast.age().as_secs_f32();
    let next = if reduced {
        life - age
    } else if age < TOAST_IN || age > life - fade {
        0.0
    } else {
        life - fade - age
    };
    std::time::Duration::from_secs_f32(next.max(0.0))
}

/// Gap between stacked toasts.
const TOAST_GAP: f32 = 10.0;
/// How long a toast takes to slide and fade in.
const TOAST_IN: f32 = 0.18;

/// Where each toast goes: `sizes` oldest first, stacked upward from
/// `bottom` (the newest lowest), centred on `center_x`, `gap` apart. Each
/// size is the toast's real, wrapped size, measured this frame.
pub(crate) fn toast_stack(sizes: &[egui::Vec2], center_x: f32, bottom: f32, gap: f32) -> Vec<Rect> {
    let mut rects = vec![Rect::NOTHING; sizes.len()];
    let mut y = bottom;
    for (index, size) in sizes.iter().enumerate().rev() {
        let rect = Rect::from_min_size(egui::pos2(center_x - size.x / 2.0, y - size.y), *size);
        y = rect.top() - gap;
        rects[index] = rect;
    }
    rects
}

/// TIDAL's notifications: dark rounded cards centred above the player bar,
/// newest at the bottom, older ones stacked upward. Every card is measured
/// at its wrapped size before it is placed, so none overlaps another.
fn toasts(app: &mut App, ctx: &egui::Context, bottom_offset: f32) {
    if app.toasts.is_empty() {
        return;
    }
    let native = crate::native_theme::active();
    let own = on_region::popup(&app.palette);
    let eff_fill = crate::native_theme::resolve::composite_over(own.overlay, own.window);
    let mut palette = dialogs::overlay_palette(&own, eff_fill);
    palette.text = crate::native_theme::ensure_contrast(palette.text, eff_fill, 4.5);
    palette.dim = crate::native_theme::ensure_contrast(palette.dim, eff_fill, 3.0);
    palette.accent = crate::native_theme::ensure_contrast(palette.accent, eff_fill, 3.0);
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let reduced = crate::motion::reduced(ctx);
    let measure = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("toast_measure"),
    ));
    const ICON: f32 = 16.0;
    const SPACE: f32 = 8.0;
    const MARGIN_X: f32 = 16.0;
    const MARGIN_Y: f32 = 11.0;
    struct Measured {
        text: std::sync::Arc<egui::Galley>,
        count: Option<std::sync::Arc<egui::Galley>>,
        action: Option<std::sync::Arc<egui::Galley>>,
        size: egui::Vec2,
    }
    let measured: Vec<Measured> = app
        .toasts
        .iter()
        .map(|toast| {
            let text = measure.layout(
                toast.message.clone(),
                theme::medium(13.5),
                palette.text,
                340.0,
            );
            let count = (toast.count > 1).then(|| {
                measure.layout_no_wrap(
                    format!("\u{d7}{}", toast.count),
                    theme::semibold(12.0),
                    palette.dim,
                )
            });
            let action = toast.action.as_ref().map(|(label, _)| {
                measure.layout_no_wrap(label.clone(), theme::semibold(13.5), palette.accent)
            });
            let mut width = ICON + SPACE + text.size().x;
            if let Some(count) = &count {
                width += SPACE + count.size().x;
            }
            if let Some(action) = &action {
                width += SPACE + 4.0 + action.size().x;
            }
            let height = text.size().y.max(ICON);
            Measured {
                text,
                count,
                action,
                size: egui::vec2(width + 2.0 * MARGIN_X, height + 2.0 * MARGIN_Y),
            }
        })
        .collect();
    let screen = ctx.content_rect();
    let sizes: Vec<_> = measured.iter().map(|m| m.size).collect();
    let rects = toast_stack(
        &sizes,
        screen.center().x,
        screen.bottom() - bottom_offset,
        TOAST_GAP,
    );
    let mut chosen = None;
    let mut hovers = Vec::new();
    let last_index = app.toasts.len().saturating_sub(1);
    for (index, (toast, (m, rect))) in app
        .toasts
        .iter()
        .zip(measured.iter().zip(rects.iter()))
        .enumerate()
    {
        if rect.bottom() < screen.top() {
            continue;
        }
        let age = toast.age().as_secs_f32();
        let opacity = toast_opacity(age, toast_life(&toast.kind).as_secs_f32(), reduced);
        let max_slide = if index == last_index {
            12.0
        } else {
            (TOAST_GAP - 2.0).max(0.0)
        };
        let slide = if reduced || age >= TOAST_IN {
            0.0
        } else {
            (1.0 - crate::motion::tidal::TOAST.ease.at(age / TOAST_IN)) * max_slide
        };
        let at = egui::pos2(
            rect.min.x.clamp(
                screen.left() + 8.0,
                (screen.right() - m.size.x - 8.0).max(screen.left() + 8.0),
            ),
            rect.min.y + slide,
        );
        let actionable = toast.action.is_some();
        egui::Area::new(egui::Id::new(("toast", index)))
            .fixed_pos(at)
            .constrain(false)
            .order(egui::Order::Tooltip)
            .interactable(actionable)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let (rect, _) = ui.allocate_exact_size(m.size, egui::Sense::hover());
                let radius = native.as_deref().map_or(CornerRadius::same(16), |nt| {
                    CornerRadius::same(nt.corners.popup.clamp(0.0, 255.0).round() as u8)
                });
                let own = Stroke::new(1.0, palette.outline);
                let menu = crate::native_theme::RegionKind::Menu;
                let stroke = native
                    .as_deref()
                    .map_or(own, |nt| nt.edge_of(menu).stroke(own));
                let mut painted = false;
                if let Some(nt) = native.as_deref() {
                    let reg = nt.region(crate::native_theme::RegionKind::Menu);
                    if reg.has_fill || reg.has_glass() {
                        if reg.fill.a() == 255 {
                            ui.painter().add(
                                egui::epaint::Shadow {
                                    offset: [0, 4],
                                    blur: 16,
                                    spread: 0,
                                    color: palette.shadow,
                                }
                                .as_shape(rect, radius),
                            );
                        }
                        painted = crate::native_theme::paint::paint_region_bg(
                            ui,
                            rect,
                            radius,
                            crate::native_theme::RegionKind::Menu,
                            nt,
                        );
                        let edged = nt.edge_of(crate::native_theme::RegionKind::Menu).is_said();
                        if painted && !edged {
                            ui.painter().rect_stroke(
                                rect,
                                radius,
                                stroke,
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
                if !painted {
                    ui.painter().add(
                        egui::epaint::Shadow {
                            offset: [0, 4],
                            blur: 16,
                            spread: 0,
                            color: palette.shadow,
                        }
                        .as_shape(rect, radius),
                    );
                    ui.painter()
                        .rect(rect, radius, eff_fill, stroke, egui::StrokeKind::Inside);
                }
                let (icon, color) = match toast.kind {
                    ToastKind::Info => (Icon::CircleCheck, palette.accent),
                    ToastKind::Error => (Icon::CircleAlert, palette.danger),
                };
                let mut x = rect.left() + MARGIN_X;
                let icon_rect = Rect::from_min_size(
                    egui::pos2(x, rect.top() + MARGIN_Y),
                    egui::vec2(ICON, ICON),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(icon_rect), |ui| {
                    theme::icon(ui, icon, ICON, color);
                });
                x += ICON + SPACE;
                ui.painter().galley(
                    egui::pos2(x, rect.top() + MARGIN_Y),
                    m.text.clone(),
                    palette.text,
                );
                x += m.text.size().x;
                if let Some(count) = &m.count {
                    x += SPACE;
                    ui.painter().galley(
                        egui::pos2(x, rect.top() + MARGIN_Y + 1.0),
                        count.clone(),
                        palette.dim,
                    );
                    x += count.size().x;
                }
                if let (Some(galley), Some((_, action))) = (&m.action, &toast.action) {
                    x += SPACE + 4.0;
                    let link =
                        Rect::from_min_size(egui::pos2(x, rect.top() + MARGIN_Y), galley.size());
                    let response = ui.interact(link, ui.id().with("action"), egui::Sense::click());
                    ui.painter()
                        .galley(link.min, galley.clone(), palette.accent);
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        chosen = Some((index, action.clone()));
                    }
                }
                hovers.push((
                    index,
                    opacity > 0.0 && pointer.is_some_and(|at| rect.contains(at)),
                ));
            });
    }
    for (index, over) in hovers {
        if let Some(toast) = app.toasts.get_mut(index) {
            toast.hover(over);
        }
    }
    if let Some((index, action)) = chosen {
        app.toasts.remove(index);
        app.actions.push(action);
    }
}

/// Applies the active Luna theme's resolved [`plugin_dom::ScrollbarTheme`] RGB
/// colours and corner radius to `ui`'s style for a `ScrollArea`, returning the
/// original `Style` so callers restore it inside the scroll area's content
/// closure (keeping descendant widgets completely untouched). Returns `None`
/// while Luna is off or no theme overrides scrollbar visuals.
pub(crate) fn apply_scrollbar_theme(ui: &mut egui::Ui) -> Option<std::sync::Arc<egui::Style>> {
    if let Some(nt) = crate::native_theme::active() {
        let sb = &nt.scrollbar;
        let hidden = sb.width.is_some_and(|w| w <= 0.0);
        if !hidden
            && sb.thumb.is_none()
            && sb.thumb_hover.is_none()
            && sb.track.is_none()
            && sb.width.is_none()
            && sb.radius.is_none()
            && !sb.always_visible
        {
            return None;
        }
        let prev = std::sync::Arc::clone(ui.style());
        let style = ui.style_mut();
        if hidden {
            style.spacing.scroll.bar_width = 0.0;
            style.spacing.scroll.floating_width = 0.0;
            style.spacing.scroll.dormant_handle_opacity = 0.0;
            style.spacing.scroll.active_handle_opacity = 0.0;
            style.spacing.scroll.interact_handle_opacity = 0.0;
            style.spacing.scroll.dormant_background_opacity = 0.0;
            style.spacing.scroll.active_background_opacity = 0.0;
            style.spacing.scroll.interact_background_opacity = 0.0;
            return Some(prev);
        }
        if let Some(w) = sb.width {
            let w = w.clamp(2.0, 14.0);
            style.spacing.scroll.bar_width = w;
            style.spacing.scroll.floating_width = w;
        }
        if sb.always_visible {
            style.spacing.scroll.dormant_handle_opacity = 0.65;
            if sb.track.is_some() {
                style.spacing.scroll.dormant_background_opacity = 0.45;
            }
        }
        if sb.track.is_some() {
            style.spacing.scroll.active_background_opacity = 0.45;
            style.spacing.scroll.interact_background_opacity = 0.60;
        }
        let floating = style.spacing.scroll.floating;
        let color_for = |c: egui::Color32| {
            if floating {
                egui::Color32::from_rgb(c.r(), c.g(), c.b())
            } else {
                c
            }
        };
        if let Some(thumb) = sb.thumb {
            let c = color_for(thumb);
            style.visuals.widgets.inactive.fg_stroke.color = c;
            if sb.thumb_hover.is_none() {
                style.visuals.widgets.hovered.fg_stroke.color = c;
                style.visuals.widgets.active.fg_stroke.color = c;
            }
        }
        if let Some(hover) = sb.thumb_hover {
            let c = color_for(hover);
            style.visuals.widgets.hovered.fg_stroke.color = c;
            style.visuals.widgets.active.fg_stroke.color = c;
        }
        if let Some(track) = sb.track {
            style.visuals.extreme_bg_color = color_for(track);
        }
        if let Some(radius) = sb.radius {
            let cr = CornerRadius::same(radius);
            style.visuals.widgets.inactive.corner_radius = cr;
            style.visuals.widgets.hovered.corner_radius = cr;
            style.visuals.widgets.active.corner_radius = cr;
        }
        return Some(prev);
    }
    let sb = plugin_dom::scrollbar_theme()?;
    if sb.hidden
        || (sb.thumb.is_none()
            && sb.thumb_hover.is_none()
            && sb.track.is_none()
            && sb.corner_radius.is_none())
    {
        return None;
    }
    let prev = std::sync::Arc::clone(ui.style());
    let style = ui.style_mut();
    let floating = style.spacing.scroll.floating;
    let color_for = |c: egui::Color32| {
        if floating {
            egui::Color32::from_rgb(c.r(), c.g(), c.b())
        } else {
            c
        }
    };
    if let Some(thumb) = sb.thumb {
        let c = color_for(thumb);
        style.visuals.widgets.inactive.fg_stroke.color = c;
        if sb.thumb_hover.is_none() {
            style.visuals.widgets.hovered.fg_stroke.color = c;
            style.visuals.widgets.active.fg_stroke.color = c;
        }
    }
    if let Some(hover) = sb.thumb_hover {
        let c = color_for(hover);
        style.visuals.widgets.hovered.fg_stroke.color = c;
        style.visuals.widgets.active.fg_stroke.color = c;
    }
    if let Some(track) = sb.track {
        style.visuals.extreme_bg_color = color_for(track);
    }
    if let Some(radius) = sb.corner_radius {
        style.visuals.widgets.inactive.corner_radius = radius;
        style.visuals.widgets.hovered.corner_radius = radius;
        style.visuals.widgets.active.corner_radius = radius;
    }
    Some(prev)
}

#[cfg(test)]
mod window_chrome_tests {
    use super::*;

    #[test]
    fn stacked_toasts_never_overlap_whatever_their_height() {
        let sizes = [
            egui::vec2(300.0, 60.0),
            egui::vec2(200.0, 38.0),
            egui::vec2(420.0, 97.0),
        ];
        let rects = toast_stack(&sizes, 500.0, 700.0, TOAST_GAP);
        assert_eq!(rects[2].bottom(), 700.0, "the newest sits lowest");
        for pair in rects.windows(2) {
            assert!(pair[0].bottom() + TOAST_GAP <= pair[1].top() + 0.001);
            assert!(!pair[0].intersects(pair[1]));
        }
        for (rect, size) in rects.iter().zip(sizes) {
            assert_eq!(rect.size(), size);
            assert_eq!(rect.center().x, 500.0);
        }
    }

    #[test]
    fn toasts_fade_in_and_out_and_sleep_between() {
        let life = toast_life(&ToastKind::Info).as_secs_f32();
        assert!(toast_life(&ToastKind::Error) > toast_life(&ToastKind::Info));
        assert_eq!(toast_opacity(0.0, life, false), 0.0);
        assert_eq!(toast_opacity(1.5, life, false), 1.0);
        assert!(toast_opacity(life - 0.1, life, false) < 0.2);
        assert_eq!(toast_opacity(0.0, life, true), 1.0);
        let toast = Toast::new("x".into(), ToastKind::Info);
        assert_eq!(toast_wake(&toast, false), std::time::Duration::ZERO);
    }

    #[test]
    fn hovering_a_toast_stops_its_clock() {
        let mut toast = Toast::new("x".into(), ToastKind::Info);
        toast.created = std::time::Instant::now() - std::time::Duration::from_secs(2);
        toast.hover(true);
        let frozen = toast.age();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(toast.age() <= frozen + std::time::Duration::from_millis(2));
        assert!(toast_wake(&toast, false) >= std::time::Duration::from_secs(60));
        toast.hover(false);
        assert!(toast.age() >= std::time::Duration::from_millis(1900));
        assert!(toast.age() < std::time::Duration::from_millis(2500));
    }

    #[test]
    fn chrome_visibility_matches_window_state() {
        assert!(windows_chrome_visible(true, false));
        assert!(!windows_chrome_visible(true, true));
        assert!(!windows_chrome_visible(false, false));
        assert!(window_resize_enabled(true, false, false));
        assert!(!window_resize_enabled(true, false, true));
        assert!(!window_resize_enabled(true, true, false));
        assert!(!window_resize_enabled(false, false, false));
    }

    #[test]
    fn the_side_panels_drag_a_window_without_a_native_title_bar() {
        assert!(titlebar_spans_window(true, false));
        assert!(titlebar_spans_window(false, true));
        assert!(!titlebar_spans_window(false, false));
    }

    #[test]
    fn caption_space_belongs_to_the_outermost_header() {
        let values = |queue, lyrics| {
            let space = controls_reservation(
                true,
                false,
                queue,
                lyrics,
                f32::INFINITY,
                WINDOWS_WINDOW_CONTROLS_WIDTH,
            );
            [
                space.topbar_width,
                space.topbar_top,
                space.queue_top,
                space.lyrics_top,
            ]
        };
        assert_eq!(
            values(false, false),
            [WINDOWS_WINDOW_CONTROLS_WIDTH, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            values(true, false),
            [0.0, 0.0, WINDOWS_WINDOW_CONTROLS_HEIGHT, 0.0]
        );
        assert_eq!(
            values(false, true),
            [0.0, 0.0, 0.0, WINDOWS_WINDOW_CONTROLS_HEIGHT]
        );
        assert_eq!(
            values(true, true),
            [0.0, 0.0, WINDOWS_WINDOW_CONTROLS_HEIGHT, 0.0]
        );
        assert_eq!(
            controls_reservation(
                true,
                true,
                true,
                true,
                f32::INFINITY,
                WINDOWS_WINDOW_CONTROLS_WIDTH
            ),
            WindowControlsReservation {
                topbar_width: 0.0,
                topbar_top: 0.0,
                queue_top: 0.0,
                lyrics_top: 0.0,
            }
        );
    }

    #[test]
    fn minimum_windows_window_stacks_caption_space_above_the_topbar() {
        let available = 760.0 - 250.0;
        let space = controls_reservation(
            true,
            false,
            false,
            false,
            available,
            WINDOWS_WINDOW_CONTROLS_WIDTH,
        );
        assert_eq!(space.topbar_width, 0.0);
        assert_eq!(space.topbar_top, WINDOWS_WINDOW_CONTROLS_HEIGHT);

        let inline = controls_reservation(
            true,
            false,
            false,
            false,
            WINDOWS_MIN_INLINE_TOPBAR_WIDTH,
            WINDOWS_WINDOW_CONTROLS_WIDTH,
        );
        assert_eq!(inline.topbar_width, WINDOWS_WINDOW_CONTROLS_WIDTH);
        assert_eq!(inline.topbar_top, 0.0);
    }

    #[test]
    fn resize_hit_test_covers_edges_and_corners() {
        use egui::ResizeDirection as D;

        let window = Rect::from_min_max(egui::pos2(20.0, 30.0), egui::pos2(120.0, 110.0));
        for (position, expected) in [
            (egui::pos2(21.0, 31.0), Some(D::NorthWest)),
            (egui::pos2(70.0, 31.0), Some(D::North)),
            (egui::pos2(119.0, 31.0), Some(D::NorthEast)),
            (egui::pos2(21.0, 70.0), Some(D::West)),
            (egui::pos2(70.0, 70.0), None),
            (egui::pos2(119.0, 70.0), Some(D::East)),
            (egui::pos2(21.0, 109.0), Some(D::SouthWest)),
            (egui::pos2(70.0, 109.0), Some(D::South)),
            (egui::pos2(119.0, 109.0), Some(D::SouthEast)),
        ] {
            assert_eq!(
                resize_direction(window, position).map(|hit| hit.0),
                expected
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page's backdrop moves up with the page as it scrolls, and never
    /// paints above the page's own top edge (the title bar's place).
    #[test]
    fn the_backdrop_scrolls_with_the_page() {
        let ctx = egui::Context::default();
        let mut moved = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let page = Rect::from_min_size(egui::pos2(0.0, 30.0), vec2(400.0, 300.0));
            let start = paint_list_end(ui);
            ui.painter().rect_filled(
                Rect::from_min_size(page.min, vec2(400.0, 200.0)),
                0.0,
                Color32::RED,
            );
            let end = paint_list_end(ui);
            scroll_backdrop(ui, start, end, 120.0, page);
            let layer = ui.layer_id();
            moved = ui.ctx().graphics(|graphics| {
                graphics.get(layer).and_then(|list| {
                    list.all_entries()
                        .nth(start.0)
                        .map(|clipped| (clipped.shape.visual_bounding_rect(), clipped.clip_rect))
                })
            });
        });
        output.textures_delta.clear();
        let (shape, clip) = moved.unwrap();
        assert_eq!(shape.top(), 30.0 - 120.0);
        assert!(clip.top() >= 30.0, "clipped to the page: {clip:?}");
    }

    /// The header casts a shadow only on a page scrolled under it, and it
    /// is black in both themes, never the page's own colour.
    #[test]
    fn the_header_shadow_appears_once_the_page_scrolls() {
        let ctx = egui::Context::default();
        // Without motion, so each frame shows where the fade ends.
        crate::motion::apply(&ctx, true);
        let page = Rect::from_min_size(egui::pos2(0.0, 80.0), vec2(800.0, 600.0));
        let shadows = |scrolled: f32, dark: bool| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                header_shadow(ui, page, scrolled, dark);
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh.vertices.clone()),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>()
        };
        assert!(
            shadows(0.0, true).is_empty(),
            "nothing at the top of the page"
        );
        for dark in [true, false] {
            let vertices = shadows(40.0, dark);
            let top = vertices
                .iter()
                .find(|vertex| vertex.pos.y == page.top())
                .expect("a shadow along the page's top edge");
            assert!(top.color.a() > 0);
            assert_eq!((top.color.r(), top.color.g(), top.color.b()), (0, 0, 0));
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn windows_caption_fills_and_close_glyph_keep_contrast_in_light_mode() {
        let light = theme::Palette::light();
        let (min_hover, min_pressed) = caption_fills(&light, false);
        assert_eq!((min_hover.r(), min_hover.g(), min_hover.b()), (0, 0, 0));
        assert_eq!(
            (min_pressed.r(), min_pressed.g(), min_pressed.b()),
            (0, 0, 0)
        );
        assert!(min_hover.a() > 0 && min_pressed.a() > min_hover.a());

        let (close_hover, _) = caption_fills(&light, true);
        assert_eq!(close_hover, egui::Color32::from_rgb(232, 17, 35));
        assert_eq!(
            caption_glyph_ink(light.secondary, true, true),
            egui::Color32::WHITE,
            "hovered/pressed Close glyph must be white over crimson"
        );
        assert_eq!(
            caption_glyph_ink(light.secondary, true, false),
            light.secondary
        );
    }

    #[test]
    fn toasts_use_overlay_palette_on_dark_overlay_with_light_palette() {
        let root = crate::paths::unique_test_dir("toast-overlay-contrast");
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
        let mut mixed = theme::Palette::light();
        mixed.themed = true;
        mixed.overlay = theme::Palette::TIDAL_MENU;
        mixed.text = egui::Color32::BLACK;
        app.palette = mixed;
        app.toast("Saved to playlist");

        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    toasts(&mut app, ui.ctx(), 96.0);
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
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
        let toast_ink = find_text_color(&shapes, "Saved to playlist").expect("toast message text");
        assert!(
            plugin_dom::contrast(toast_ink, mixed.overlay) >= 4.5,
            "toast ink {toast_ink:?} must contrast against dark overlay {:?}",
            mixed.overlay
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scroll_offset_survives_docked_to_floating_and_frosted_theme_switch() {
        let root = crate::paths::unique_test_dir("scroll-theme-switch");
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
        app.open(Page::Settings);

        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let screen = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1100.0, 520.0));

        let run_frame = |app: &mut App, under: f32| -> egui::Id {
            let mut scroll_id = egui::Id::NULL;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    scroll_id = central(app, ui, under, 0.0);
                },
            );
            out.textures_delta.clear();
            scroll_id
        };

        // Start on Default (docked bar, under == 0.0) and scroll down.
        crate::native_theme::clear();
        let scroll_id = run_frame(&mut app, 0.0);
        let mut state = egui::scroll_area::State::load(&ctx, scroll_id)
            .expect("page scroll area state exists on docked theme");
        state.offset.y = 260.0;
        state.store(&ctx, scroll_id);
        let scroll_id_before = run_frame(&mut app, 0.0);
        assert_eq!(scroll_id_before, scroll_id);
        let before = egui::scroll_area::State::load(&ctx, scroll_id)
            .expect("scroll state before switch")
            .offset
            .y;
        assert!(
            (before - 260.0).abs() <= 1.0,
            "expected scroll offset ~260 before switch, got {before}"
        );

        // Switch to Starlight (floating player bar + frosted glass topbar, under > 0).
        let starlight =
            crate::native_theme::presets::by_id("builtin:starlight").expect("starlight preset");
        let resolved = crate::native_theme::resolve(starlight, true, 1).expect("resolved");
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        let float_id = run_frame(&mut app, 104.0);
        assert_eq!(
            float_id, scroll_id,
            "page scroll area Id must stay identical across docked -> floating/frosted switch"
        );
        let after_float = egui::scroll_area::State::load(&ctx, float_id)
            .expect("scroll state preserved on floating/frosted theme")
            .offset
            .y;
        assert!(
            (after_float - before).abs() <= 1.0,
            "scroll jumped on docked -> floating/frosted switch: {before} -> {after_float}"
        );

        // Switch back to Default (docked opaque bar, under == 0.0).
        crate::native_theme::clear();
        let docked_id = run_frame(&mut app, 0.0);
        assert_eq!(
            docked_id, scroll_id,
            "page scroll area Id must stay identical across floating/frosted -> docked switch"
        );
        let after_docked = egui::scroll_area::State::load(&ctx, docked_id)
            .expect("scroll state preserved on switch back to docked")
            .offset
            .y;
        assert!(
            (after_docked - before).abs() <= 1.0,
            "scroll jumped on floating/frosted -> docked switch: {before} -> {after_docked}"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cover_backdrop_stays_off_for_light_native_theme_in_dark_scheme() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                crate::native_theme::clear();
            }
        }
        let _guard = ResetGuard;
        let root = crate::paths::unique_test_dir("cover-backdrop-light-native");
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
        app.reveal_theme_changes = false;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        crate::demo::populate(&mut app);
        crate::demo::apply_flags(&mut app, Some("album:alb0"), None);
        // Put the app/OS scheme in Dark so `app.scheme_dark() == true`.
        app.apply(
            crate::model::Action::SetTheme(crate::settings::ThemeChoice::Dark),
            &ctx,
        );
        assert!(app.scheme_dark());

        // Without a native theme, dark scheme keeps cover backdrop even on a light palette.
        crate::native_theme::clear();
        app.palette = theme::Palette::light();
        assert!(cover_backdrop(&mut app).is_some());

        // With a light native theme active under Dark scheme, cover backdrop must be off.
        let light_native = crate::native_theme::resolve_variant(
            "test:light-native".into(),
            &crate::native_theme::ThemeVariant::default(),
            false,
            1,
        );
        assert!(!light_native.palette.dark);
        app.palette = light_native.palette;
        crate::native_theme::set(Some(Arc::new(light_native)));
        assert!(
            cover_backdrop(&mut app).is_none(),
            "light native theme in dark scheme must not paint dark-veiled header art"
        );

        // With a dark native theme active under Light scheme, cover backdrop stays on.
        app.apply(
            crate::model::Action::SetTheme(crate::settings::ThemeChoice::Light),
            &ctx,
        );
        assert!(!app.scheme_dark());
        let dark_native = crate::native_theme::resolve_variant(
            "test:dark-native".into(),
            &crate::native_theme::ThemeVariant::default(),
            true,
            2,
        );
        assert!(dark_native.palette.dark);
        app.palette = dark_native.palette;
        crate::native_theme::set(Some(Arc::new(dark_native)));
        assert!(cover_backdrop(&mut app).is_some());

        crate::native_theme::clear();
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
