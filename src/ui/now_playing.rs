//! TIDAL's now-playing view: the playing song's cover over a blurred
//! gradient of its colours, with the Similar tracks, Credits and Lyrics
//! tabs at the top right. It covers the window above the player bar, which
//! stays at the bottom and turns transparent over it.

use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, UiBuilder, pos2, vec2};

use crate::api::models::{ArtistRef, PlayableItem, Track};
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Loadable, NowPlayingTab, Page};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets;

/// TIDAL's secondary text on the view (`#afafb6`-ish over the gradient).
pub(super) const GREY: Color32 = Color32::from_rgb(0xb4, 0xb4, 0xb8);
/// Artists the person follows are links in TIDAL's cyan.
const CYAN: Color32 = Color32::from_rgb(0x33, 0xff, 0xee);

/// The palette of what lies on the view's backdrop: TIDAL's dark one, or the
/// page's where a theme or a plugin makes the backdrop light.
pub(super) fn palette(app: &App, ctx: &egui::Context) -> theme::Palette {
    let light = crate::native_theme::active().and_then(|nt| nt.now_playing_ink);
    over(app, ctx, light)
}

/// The palette of the window's title and buttons, which lie on the top of the
/// view's backdrop.
pub(super) fn title_palette(app: &App, ctx: &egui::Context) -> theme::Palette {
    let light = crate::native_theme::active().and_then(|nt| nt.now_playing_top);
    over(app, ctx, light)
}

fn over(
    app: &App,
    ctx: &egui::Context,
    light: Option<crate::native_theme::RegionInk>,
) -> theme::Palette {
    let page = crate::native_theme::page_palette().unwrap_or(app.palette);
    // A music video plays on black.
    if super::now_playing_video::playing(app) {
        theme::Palette::dark()
    } else if let Some(ink) = light {
        ink.palette(&page)
    } else if !page.dark && super::plugin_dom::now_playing_is_light_themed(ctx) {
        page
    } else {
        theme::Palette::dark()
    }
}

/// The colours of the view's words on the backdrop it has.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub palette: theme::Palette,
    /// Titles and the open tab.
    pub text: Color32,
    /// What is of a lower rank.
    pub grey: Color32,
    /// Artists the person follows.
    follow: Color32,
}

impl Ink {
    fn on(palette: theme::Palette) -> Self {
        let tidal = palette.dark;
        Self {
            palette,
            text: if tidal { Color32::WHITE } else { palette.text },
            grey: if tidal { GREY } else { palette.secondary },
            follow: if tidal { CYAN } else { palette.accent },
        }
    }

    /// The text's colour at `alpha`, to wash what the pointer is over.
    fn wash(&self, alpha: u8) -> Color32 {
        if self.palette.dark {
            Color32::from_white_alpha(alpha)
        } else {
            Color32::from_black_alpha(alpha)
        }
    }
}

fn ink_id() -> egui::Id {
    egui::Id::new("now-playing-ink")
}

/// The view's [`Ink`], as it was last drawn.
pub(super) fn ink(ctx: &egui::Context) -> Ink {
    ctx.data(|d| d.get_temp(ink_id()))
        .unwrap_or_else(|| Ink::on(theme::Palette::dark()))
}

/// Whether the view covers the window this frame.
pub fn open(app: &App) -> bool {
    app.now_playing_view || app.lyrics_fullscreen.is_some()
}

/// How far the view has slid up over the page, 0 (away) to 1 (covering
/// it). TIDAL slides it up from the bottom and back down:
/// `transform .4s var(--player-panel-ease)`.
pub fn slide(ctx: &egui::Context, open: bool) -> f32 {
    crate::motion::progress(
        ctx,
        egui::Id::new("now-playing-slide"),
        open,
        crate::motion::tidal::NOW_PLAYING,
    )
}

/// The blurred cover across the whole window, the player bar's strip
/// included. Painted before any panel so the bar can sit over it.
pub fn backdrop(app: &mut App, ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    backdrop_in(app, ui, rect, rect);
}

/// The backdrop over `rect`, shown only inside `clip`: the cover's
/// colour or its turning blur, as Settings → Player background asks.
pub fn backdrop_in(app: &mut App, ui: &mut egui::Ui, rect: Rect, clip: Rect) {
    // A music video plays full-bleed on black, as in TIDAL.
    if super::now_playing_video::playing(app) {
        ui.painter()
            .with_clip_rect(clip)
            .rect_filled(rect, 0.0, Color32::BLACK);
        return;
    }
    backdrop_layers(ui, rect, clip, |ui| {
        if let Some(nt) = crate::native_theme::active()
            && nt.override_now_playing_bg
        {
            let bg = nt.now_playing_bg.as_ref().unwrap_or(&nt.background);
            let opaque =
                nt.now_playing_bg.is_none() || crate::native_theme::paint::background_is_opaque(bg);
            if !opaque {
                super::player_background::paint(app, ui, rect, clip);
            }
            let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            layer.set_clip_rect(clip);
            let fallback = if opaque {
                nt.palette.window
            } else {
                Color32::TRANSPARENT
            };
            crate::native_theme::paint::paint_background(
                &layer,
                rect,
                bg,
                fallback,
                Some(app.backend.art()),
            );
        } else {
            super::player_background::paint(app, ui, rect, clip);
        }
    });
}

/// The view's backdrop over `rect` within `clip`: TIDAL's blurred cover
/// (`cover`), or what a theme leaves when it hides that.
///
/// TIDAL's backdrop layers (the black, the cover, the gradient) are boxes
/// inside `#nowPlaying`, so they lie over whatever a theme paints on the
/// view itself: an opaque `#nowPlaying { background }` (Tidal Amoled's
/// black, a pale gradient with dots) shows only where the theme hides the
/// cover too.
pub(crate) fn backdrop_layers(
    ui: &mut egui::Ui,
    rect: Rect,
    clip: Rect,
    cover: impl FnOnce(&mut egui::Ui),
) {
    // A Luna plugin hid TIDAL's backdrop (radiant-lyrics): the view's own
    // fill if it set one, else what lies behind the view shows, its layers
    // behind the page included.
    // TIDAL's own layers for it are the blurred cover
    // (`.now-playing-background-image`) and, as radiant-lyrics hides it, the
    // view's background box; a theme hides either with a class selector
    // (`.now-playing-background-image`; the cotton candy family's rule for
    // the exact attribute misses TIDAL's layer, which has more classes).
    if super::plugin_dom::on()
        && [
            crate::luna::dom_anchors::keys::NP_BACKGROUND,
            crate::luna::dom_anchors::keys::NP_BG_IMAGE,
        ]
        .into_iter()
        .any(super::plugin_dom::hidden)
    {
        // The section the view is in: the docked one, or the one in
        // `_fullscreen_` while fullscreen.
        let host = crate::luna::dom_anchors::now_playing_host(
            super::plugin_dom::window_fullscreen(ui.ctx()),
        );
        let corners = super::plugin_dom::corners(host).unwrap_or(CornerRadius::ZERO);
        let backdrop = super::plugin_dom::backdrop_fill(host);
        if let Some((filter, own)) = &backdrop {
            let painter = ui.painter().with_clip_rect(clip);
            super::backdrop::paint(&painter, rect, corners, filter);
            if let Some(fill) = own.filter(|c| c.a() > 0) {
                painter.rect_filled(rect, corners, fill);
            }
        } else {
            let fill = super::plugin_dom::fill(host)
                .or((!super::plugin_slots::has_backdrop()).then_some(Color32::BLACK));
            if let Some(fill) = fill {
                ui.painter()
                    .with_clip_rect(clip)
                    .rect_filled(rect, corners, fill);
            }
        }
        // The view's own gradients over it (StarryNight's sky, black at the
        // top to its blue at the foot, where the fill alone is the black).
        let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        layer.set_clip_rect(clip);
        if backdrop.is_some() {
            super::plugin_dom::paint_layers_over_backdrop(&layer, host, rect, Some(corners));
        } else {
            super::plugin_dom::paint_host_layers(&layer, host, rect);
        }
        paint_host_shadows(&layer.painter().with_clip_rect(clip), host, rect, corners);
        beside_backdrop(ui, rect, clip, crate::luna::dom::Position::Before);
        beside_backdrop(ui, rect, clip, crate::luna::dom::Position::After);
        return;
    }
    // The theme's own layers on `#nowPlaying` and its background box lie under
    // the cover, which is opaque: claim them so the underlay pass does not
    // repaint them on top of the blurred cover (TidalCustomTheme's pink
    // `[class^="_nowPlayingContainer_"]` and `#nowPlaying > div[class^="_background"]`).
    let host = super::plugin_dom::on().then(|| {
        let host = crate::luna::dom_anchors::now_playing_host(
            super::plugin_dom::window_fullscreen(ui.ctx()),
        );
        super::plugin_dom::claim_fill_of(host);
        super::plugin_dom::claim_layers_of(host);
        super::plugin_dom::claim_fill_of(crate::luna::dom_anchors::keys::NP_BACKGROUND);
        super::plugin_dom::claim_layers_of(crate::luna::dom_anchors::keys::NP_BACKGROUND);
        beside_backdrop(ui, rect, clip, crate::luna::dom::Position::Before);
        host
    });
    cover(ui);
    if let Some(host) = host {
        let corners = super::plugin_dom::corners(host).unwrap_or(CornerRadius::ZERO);
        let painter = ui.painter().with_clip_rect(clip);
        if let Some((gpu_filter, cpu_filter)) = super::plugin_dom::now_playing_backdrop_filter() {
            if super::backdrop::available() {
                super::backdrop::paint(&painter, rect, corners, &gpu_filter);
            } else {
                let [r, g, b] = cpu_filter.apply_color([96, 96, 96]);
                let avg = (f32::from(r) + f32::from(g) + f32::from(b)) / 3.0;
                if avg > 108.0 {
                    let alpha = ((avg - 96.0) / 159.0 * 170.0).clamp(0.0, 200.0) as u8;
                    painter.rect_filled(
                        rect,
                        corners,
                        Color32::from_rgba_unmultiplied(r, g, b, alpha),
                    );
                }
            }
        }
        if let Some((filter, _)) = super::plugin_dom::backdrop_fill(host) {
            super::backdrop::paint(&painter, rect, corners, &filter);
        }
        {
            let mut over = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            over.set_clip_rect(clip);
            super::plugin_dom::paint_translucent_and_pseudo_layers(
                &over,
                crate::luna::dom_anchors::keys::NP_BACKGROUND,
                rect,
                corners,
            );
            super::plugin_dom::paint_translucent_and_pseudo_layers(&over, host, rect, corners);
        }
        paint_host_shadows(&painter, host, rect, corners);
        beside_backdrop(ui, rect, clip, crate::luna::dom::Position::After);
    }
}

/// Paints `#nowPlaying`'s theme `box-shadow` layers (such as Sugarcoat's
/// full-window inset vignette) on top of the backdrop and beneath content.
fn paint_host_shadows(painter: &egui::Painter, host: &str, rect: Rect, corners: CornerRadius) {
    let Some(look) = super::plugin_dom::anchor_look(host) else {
        return;
    };
    if look.box_shadows.is_empty() && look.glow.is_none() {
        return;
    }
    super::plugin_dom::claim_border_of(host);
    let opacity = painter.opacity();
    let mut painted_inset = false;
    for layer in look.box_shadows.iter().rev() {
        if layer.inset {
            painted_inset = true;
            super::plugin_dom::paint_inset_shadow_layer(painter, rect, corners, layer, opacity);
        } else {
            super::plugin_dom::paint_outer_shadow_layer(painter, rect, corners, layer, opacity);
        }
    }
    if !painted_inset && let Some((color, blur, spread)) = look.glow {
        super::plugin_dom::paint_inset_glow_at(
            painter, rect, corners, color, blur, spread, opacity,
        );
    }
}

/// Positioned boxes a plugin puts beside TIDAL's backdrop box, in the
/// view's box (their containing block): before it under the cover, after
/// it over the cover and under the view's content (radiant-lyrics' WebGL
/// backdrop after the box it hides).
fn beside_backdrop(
    ui: &mut egui::Ui,
    rect: Rect,
    clip: Rect,
    position: crate::luna::dom::Position,
) {
    let key = crate::luna::dom_anchors::keys::NP_BACKGROUND;
    if !super::plugin_slots::any_at(key, position) {
        return;
    }
    let mut layer = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    layer.set_clip_rect(clip);
    super::plugin_slots::positioned_over(&mut layer, key, position, rect);
}

/// Where the view's parts go in a window of `area` (the view's rect with
/// the player bar's strip below it) when its top `chrome` belongs to the
/// title bar.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    cover: Rect,
    /// The tab's column; `None` without a tab.
    content: Option<Rect>,
}

/// TIDAL at 2000x1107 (a 28-point title bar): alone, the cover is 720,
/// centred; with a tab it is 682 at x 243 and the tab's column runs from
/// x 1016 to 1756, both centred on the height below the title bar. With a
/// tab the cover is half the view's width less 320 (572 at x 259 beside
/// TIDAL desktop's open play queue in a 2137 window, the view 1787 wide,
/// the tab's words from x 926); a view too narrow for a cover worth showing
/// (TIDAL's 1000 window with the queue open) shows the tab alone, 58 in.
/// Alone in a narrow view the cover leaves 105 either side (TIDAL: 440 in
/// the 650 left beside the open queue of a 1000 window).
fn place(area: Rect, chrome: f32, content_bottom: f32, tab: bool) -> Placement {
    let top = area.top() + chrome;
    let height = (area.bottom() - top).max(0.0);
    let centre_y = top + height / 2.0;
    let width = area.width();
    if !tab {
        let side = (height * 0.667).min(width - 210.0).max(0.0);
        return Placement {
            cover: Rect::from_center_size(pos2(area.center().x, centre_y), vec2(side, side)),
            content: None,
        };
    }
    let margin = width * 0.1215;
    let side = (width * 0.5 - 320.0).min(height * 0.632).max(0.0);
    // Through TIDAL's two measured windows (2000 and 1787 wide).
    let gap = 128.0 - width * 0.0188;
    let (cover, content_left) = if side < NO_COVER_BELOW {
        (
            Rect::from_center_size(pos2(area.left(), centre_y), egui::Vec2::ZERO),
            area.left() + 58.0,
        )
    } else {
        let content_left = area.left() + width * 0.4225 + 171.0;
        (
            Rect::from_center_size(
                pos2(content_left - gap - side / 2.0, centre_y),
                vec2(side, side),
            ),
            content_left,
        )
    };
    let content_right = (area.right() - margin).min(content_left + 900.0);
    Placement {
        cover,
        content: Some(Rect::from_min_max(
            pos2(content_left, top + HEADER_HEIGHT + 44.0),
            pos2(content_right.max(content_left), content_bottom),
        )),
    }
}

/// Beside a tab, a cover smaller than this is left out.
const NO_COVER_BELOW: f32 = 160.0;

/// The pills' row: 15 under the title bar, 30 high.
pub(super) const HEADER_HEIGHT: f32 = 15.0 + 30.0;

/// The height the title bar's window controls take over the view.
pub(super) fn chrome_height(ctx: &egui::Context) -> f32 {
    if super::titlebar::visible(ctx) {
        // The title bar panel already sits above the view.
        0.0
    } else if super::windows_chrome_visible_here(ctx) {
        super::WINDOWS_WINDOW_CONTROLS_HEIGHT
    } else {
        theme::titlebar_inset(ctx)
    }
}

/// The tabs this song offers: Lyrics only when it has words (or while
/// they are fetched or failed, so the tab can say so).
fn tabs(app: &App) -> Vec<(NowPlayingTab, std::borrow::Cow<'static, str>)> {
    let mut tabs = vec![
        (
            NowPlayingTab::SimilarTracks,
            gettext(app.locale, "Similar tracks"),
        ),
        (NowPlayingTab::Credits, gettext(app.locale, "Credits")),
    ];
    let words = match app.shown_lyrics() {
        Loadable::Loaded(Some(lyrics)) => !lyrics.instrumental,
        Loadable::Loaded(None) => false,
        Loadable::Failed(_) | Loadable::Loading | Loadable::NotLoaded => true,
    };
    // Full-screen lyrics keep their tab to say why there are no words.
    if words || requested_tab(app) == Some(NowPlayingTab::Lyrics) && app.lyrics_fullscreen.is_some()
    {
        tabs.push((NowPlayingTab::Lyrics, gettext(app.locale, "Lyrics")));
    }
    tabs
}

/// The tab asked for: full-screen lyrics opened from the lyrics panel
/// (not from this view) always show the words.
fn requested_tab(app: &App) -> Option<NowPlayingTab> {
    if app.lyrics_fullscreen.is_some() && !app.now_playing_view {
        Some(app.now_playing_tab.unwrap_or(NowPlayingTab::Lyrics))
    } else {
        app.now_playing_tab
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    // The panel clips to its own rect, which would drop the caller's clip:
    // the view sliding in or out is shown only above the player bar, and
    // its cover was drawn over the bar.
    let outer = ui.clip_rect();
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(outer));
            let ink = Ink::on(palette(app, ui.ctx()));
            ui.data_mut(|d| d.insert_temp(ink_id(), ink));
            theme::apply_local(ui, &ink.palette);
            if super::now_playing_video::playing(app) {
                if super::plugin_dom::on()
                    && let Some(now) = app.now_playing()
                {
                    let rect = ui.max_rect();
                    let chrome = chrome_height(ui.ctx());
                    let header_rect = Rect::from_min_max(
                        pos2(rect.left(), rect.top() + chrome),
                        pos2(rect.right(), rect.top() + chrome + 64.0),
                    );
                    let footer =
                        Rect::from_min_max(pos2(rect.left(), rect.bottom() - 72.0), rect.max);
                    let right = if app.show_queue_panel {
                        super::queue::floating_rect(ui.ctx(), ui.ctx().content_rect()).left()
                    } else {
                        rect.right()
                    };
                    let area = Rect::from_min_max(rect.min, pos2(right, rect.bottom()));
                    let video_tab = app.now_playing_tab.filter(|t| {
                        matches!(t, NowPlayingTab::SimilarTracks | NowPlayingTab::Credits)
                    });
                    let layout = super::now_playing_video::place(
                        area,
                        rect.top() + chrome,
                        video_tab.is_some(),
                    );
                    let row = Rect::from_min_max(
                        pos2(rect.left() + 24.0, rect.top() + chrome + 15.0),
                        pos2(rect.right() - 22.0, rect.top() + chrome + 15.0 + 30.0),
                    );
                    let cy = row.center().y;
                    let close_rect =
                        Rect::from_center_size(pos2(row.right() - 14.0, cy), vec2(28.0, 28.0));
                    let expand_rect = Rect::from_center_size(
                        pos2(close_rect.left() - 12.0 - 13.0, cy),
                        vec2(26.0, 26.0),
                    );
                    let pip_left = expand_rect.left() - 12.0 - 27.0;
                    let mut pill_right = pip_left - 18.0;
                    let mut tabs = Vec::new();
                    for (shown, label) in [
                        (NowPlayingTab::Credits, gettext(app.locale, "Credits")),
                        (
                            NowPlayingTab::SimilarTracks,
                            gettext(app.locale, "Similar videos"),
                        ),
                    ] {
                        let w = ui
                            .painter()
                            .layout_no_wrap(
                                label.to_string(),
                                theme::semibold(14.0),
                                Color32::PLACEHOLDER,
                            )
                            .size()
                            .x
                            + 22.0;
                        let r = Rect::from_min_max(
                            pos2(pill_right - w, cy - 15.0),
                            pos2(pill_right, cy + 15.0),
                        );
                        tabs.insert(
                            0,
                            crate::luna::dom_anchors::NowPlayingTab {
                                name: tab_name(shown),
                                label: label.into_owned(),
                                pressed: video_tab == Some(shown),
                                rect: super::plugin_dom::rect(r),
                            },
                        );
                        pill_right = r.left() - 6.0;
                    }
                    let cover_url = now.art_url.clone().or(now.art_small.clone());
                    super::plugin_dom::note(|f| {
                        f.now_playing = Some(crate::luna::dom_anchors::NowPlaying {
                            rect: super::plugin_dom::rect(rect),
                            header_rect: super::plugin_dom::rect(header_rect),
                            artwork_rect: super::plugin_dom::rect(layout.picture),
                            cover_url,
                            video: true,
                            credits_rect: (video_tab == Some(NowPlayingTab::Credits))
                                .then_some(layout.column)
                                .flatten()
                                .and_then(super::plugin_dom::rect),
                            close_rect: super::plugin_dom::rect(close_rect),
                            expand_rect: super::plugin_dom::rect(expand_rect),
                            footer_rect: super::plugin_dom::rect(footer),
                            tabs,
                            ..Default::default()
                        });
                    });
                }
                super::now_playing_video::show(app, ui);
                return;
            }
            // The words decide whether there is a Lyrics tab; a new song
            // asks for its own (`App::tick`). A failure waits for Try again.
            if matches!(app.lyrics, Loadable::NotLoaded) {
                app.request_lyrics();
            }
            let rect = ui.max_rect();
            let chrome = chrome_height(ui.ctx());
            let available = tabs(app);
            let tab =
                requested_tab(app).filter(|tab| available.iter().any(|(shown, _)| shown == tab));
            // The floating queue takes the right; the cover centres in
            // what is left, as in TIDAL (whose panel's box reaches 8 left
            // of its visible edge).
            let right = if app.show_queue_panel {
                super::queue::floating_rect(ui.ctx(), ui.ctx().content_rect()).left() - 8.0
            } else {
                rect.right()
            };
            let area = Rect::from_min_max(
                rect.min,
                pos2(
                    right,
                    rect.bottom() + super::player_bar::reserved_height(ui.ctx()),
                ),
            );
            let placement = place(area, chrome, rect.bottom(), tab.is_some());
            // Luna's `[data-test=new-now-playing]`; the lyrics tab adds lines.
            if super::plugin_dom::on() {
                let cover_url = app
                    .now_playing()
                    .and_then(|now| now.art_url.clone().or(now.art_small.clone()));
                let footer = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 72.0), rect.max);
                let fullscreen = super::plugin_dom::window_fullscreen(ui.ctx());
                let tilt = super::cover_tilt::current(ui.ctx());
                let video = app.settings.animated_covers
                    && app
                        .now_playing()
                        .is_some_and(|now| crate::video_cover::of_now_playing(app, &now).is_some());
                let header_rect = Rect::from_min_max(
                    pos2(rect.left(), rect.top() + chrome),
                    pos2(rect.right(), rect.top() + chrome + 64.0),
                );
                super::plugin_dom::note(|f| {
                    f.now_playing = Some(crate::luna::dom_anchors::NowPlaying {
                        rect: super::plugin_dom::rect(rect),
                        header_rect: super::plugin_dom::rect(header_rect),
                        artwork_rect: super::plugin_dom::rect(placement.cover),
                        cover_url,
                        tilt,
                        video,
                        footer_rect: super::plugin_dom::rect(footer),
                        ..Default::default()
                    });
                });
                for (key, position, at, align) in [
                    (
                        crate::luna::dom_anchors::keys::NP_FOOTER,
                        crate::luna::dom::Position::Append,
                        footer.left_center() + vec2(24.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                    ),
                    (
                        crate::luna::dom_anchors::keys::NP_FULLSCREEN,
                        crate::luna::dom::Position::Append,
                        rect.center_bottom() - vec2(0.0, 80.0),
                        egui::Align2::CENTER_BOTTOM,
                    ),
                ] {
                    super::plugin_slots::at(ui, key, position, at, align);
                }
                super::plugin_slots::at(
                    ui,
                    crate::luna::dom_anchors::now_playing_host(fullscreen),
                    crate::luna::dom::Position::Prepend,
                    rect.left_top(),
                    egui::Align2::LEFT_TOP,
                );
                super::plugin_slots::at(
                    ui,
                    crate::luna::dom_anchors::now_playing_host(fullscreen),
                    crate::luna::dom::Position::Append,
                    placement.cover.center_bottom() + vec2(0.0, 12.0),
                    egui::Align2::CENTER_TOP,
                );
            }
            header(app, ui, rect, chrome, &available, tab);
            if app.now_playing().is_none() {
                widgets::empty_state(
                    ui,
                    &ink.palette,
                    Icon::Music,
                    &gettext(app.locale, "Nothing playing"),
                    &gettext(app.locale, "Pick a track, album, or playlist"),
                );
                return;
            }
            if placement.cover.width() > 0.0 {
                big_cover(app, ui, placement.cover);
            }
            let Some(column) = placement.content else {
                return;
            };
            // TIDAL's panels fade in from 40 points to the right (`opacity,
            // transform .5s var(--panel-transition-easing) 50ms`).
            let shown = crate::motion::appear(
                ui.ctx(),
                egui::Id::new("now-playing-panel").with(format!("{tab:?}")),
                crate::motion::tidal::PANEL,
            );
            let shift = (1.0 - shown) * crate::motion::tidal::PANEL_SHIFT;
            let mut content = ui.new_child(
                UiBuilder::new()
                    .max_rect(column.translate(vec2(shift, 0.0)))
                    .layout(Layout::top_down(Align::Min)),
            );
            content.set_clip_rect(column.expand2(vec2(24.0, 0.0)).intersect(ui.clip_rect()));
            if shown < 1.0 {
                content.multiply_opacity(shown);
            }
            match tab {
                Some(NowPlayingTab::SimilarTracks) => similar(app, &mut content),
                Some(NowPlayingTab::Credits) => credits(app, &mut content),
                Some(NowPlayingTab::Lyrics) => {
                    super::lyrics::fullscreen_contents(app, &mut content);
                }
                None => {}
            }
        });
}

/// The pills, then full screen and the collapse chevron, at the top right.
fn header(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: Rect,
    chrome: f32,
    tabs: &[(NowPlayingTab, std::borrow::Cow<'static, str>)],
    tab: Option<NowPlayingTab>,
) {
    let row = Rect::from_min_max(
        pos2(rect.left() + 24.0, rect.top() + chrome + 15.0),
        pos2(rect.right() - 22.0, rect.top() + chrome + 15.0 + 30.0),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .max_rect(row)
            .layout(Layout::right_to_left(Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = 6.0;
    let ink = ink(ui.ctx());
    let fullscreen = app.lyrics_fullscreen.is_some();
    // TIDAL 2.46.0's `div._actionButtons_` holds the full screen button and
    // the close chevron: what plugins put after the chevron is drawn to its
    // right (this row is laid out from the right).
    let luna = super::plugin_dom::on();
    if luna {
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_ACTION_BUTTONS,
            crate::luna::dom::Position::Append,
        );
    }
    let close_key = crate::luna::dom_anchors::keys::NP_CLOSE;
    let close_ink = header_icon_ink(close_key, ink.grey);
    let close = theme::icon_button(
        &mut ui,
        Icon::ChevronDown,
        16.0,
        close_ink,
        ink.text,
        &gettext(app.locale, "Close"),
    );
    if close.clicked() {
        app.actions.push(Action::CloseNowPlaying);
    }
    // Luna: `[data-test=new-now-playing-close]`; plugins put their buttons
    // beside it (radiant-lyrics inserts before it, so to its left).
    if super::plugin_dom::on() {
        super::plugin_dom::note(|f| {
            if let Some(np) = f.now_playing.as_mut() {
                np.close_rect = super::plugin_dom::rect(close.rect);
            }
        });
        super::plugin_dom::host_clicks(&ui, crate::luna::dom_anchors::keys::NP_CLOSE, &close);
        // The close button is the header's only child: what plugins insert
        // before it is the header's Prepend, after it its Append.
        for position in [
            crate::luna::dom::Position::Append,
            crate::luna::dom::Position::Prepend,
        ] {
            super::plugin_slots::inline(
                &mut ui,
                crate::luna::dom_anchors::keys::NP_HEADER,
                position,
            );
        }
        // Between the tabs' box and the close button.
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_BUTTONS,
            crate::luna::dom::Position::After,
        );
        // Between the full screen button and the chevron
        // (TidalLyricsTranslate's Translate, after the full screen button).
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_EXPAND,
            crate::luna::dom::Position::After,
        );
    }
    ui.add_space(6.0);
    // TIDAL's `button[data-test=new-now-playing-expand]`; a plugin that
    // hides it (radiant-lyrics) leaves no gap where it was.
    let expand_key = crate::luna::dom_anchors::keys::NP_EXPAND;
    if super::plugin_dom::hidden(expand_key) {
        ui.add_space(6.0);
        // Still described (with no size), so the rule that hides it keeps
        // matching it: else it would come back the next frame.
        let at = ui.cursor().right_center();
        super::plugin_dom::note(|f| {
            if let Some(np) = f.now_playing.as_mut() {
                np.expand_rect =
                    super::plugin_dom::rect(Rect::from_center_size(at, vec2(0.0, 0.0)));
            }
        });
    } else {
        let (icon, label) = if fullscreen {
            (Icon::Shrink, gettext(app.locale, "Leave full screen (Esc)"))
        } else {
            (Icon::Expand, gettext(app.locale, "Full screen"))
        };
        let expand_ink = header_icon_ink(expand_key, ink.grey);
        let expand = theme::icon_button(&mut ui, icon, 14.0, expand_ink, ink.text, &label);
        if expand.clicked() {
            app.actions.push(Action::SetLyricsFullscreen(!fullscreen));
        }
        if super::plugin_dom::on() {
            super::plugin_dom::note(|f| {
                if let Some(np) = f.now_playing.as_mut() {
                    np.expand_rect = super::plugin_dom::rect(expand.rect);
                }
            });
        }
        ui.add_space(12.0);
    }
    // Before the full screen button, at the start of the action buttons.
    if luna {
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_ACTION_BUTTONS,
            crate::luna::dom::Position::Prepend,
        );
    }
    // Luna: TIDAL's `button[data-test=toggle-lyrics]` and its siblings; what
    // plugins put after a tab is drawn to its right (LangRomanizer's
    // Romanize Lyrics after Lyrics), and `.click()` on one opens it.
    if luna {
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_CONTENT_BUTTONS,
            crate::luna::dom::Position::Append,
        );
    }
    for (shown, label) in tabs.iter().rev() {
        let selected = tab == Some(*shown);
        let key = luna.then(|| crate::luna::dom_anchors::keys::now_playing_tab(tab_name(*shown)));
        // A plugin that took TIDAL's `_toggleButtonActive_` from the open
        // tab (TidalEQ's tabs, showing their panel in Credits' place) shows
        // it as TIDAL's stylesheet then does: not open.
        let looks_open = selected
            && !key
                .as_deref()
                .is_some_and(|key| super::plugin_dom::class_removed(key, "_toggleButtonActive_"));
        if let Some(key) = &key {
            super::plugin_slots::inline(&mut ui, key, crate::luna::dom::Position::After);
        }
        // A plugin's `padding-right` and `min-width` on the tab widen the
        // pill, and what it positioned inside the button is drawn in it
        // (radiant-lyrics' sparkle, `position: absolute; right: 0` in the
        // 38-point padding it gives Lyrics).
        let (pad, min) = key
            .as_deref()
            .map_or((None, None), super::plugin_dom::padding_right_and_min_width);
        let extra = pad.map_or(0.0, |p| p - 11.0);
        let corners = key.as_deref().and_then(super::plugin_dom::corners);
        // The tab's words are its span's text, which plugins rewrite
        // (uwu-ifier, translators); a tab a plugin hid is left out or keeps
        // its room empty, as in TIDAL.
        let words = match &key {
            Some(key) => super::plugin_dom::text(&format!("{key}:span"), label.as_ref()),
            None => std::borrow::Cow::Borrowed(label.as_ref()),
        };
        let response = match &key {
            Some(key) => super::plugin_dom::anchored(&mut ui, key, |ui| {
                pill_holding(ui, Some(key), &words, looks_open, extra, min, corners)
            }),
            None => Some(pill_holding(
                &mut ui, None, &words, looks_open, extra, min, corners,
            )),
        };
        if let (Some(key), Some(response)) = (&key, &response) {
            // On the open tab's pill what the plugin drew in it is read
            // against its white (radiant-lyrics' dark sparkle).
            super::plugin_slots::positioned_over_on(
                &mut ui,
                key,
                crate::luna::dom::Position::Append,
                response.rect,
                looks_open.then_some(ink.text),
            );
        }
        let by_plugin = key.as_deref().is_some_and(super::plugin_dom::take_click);
        if response.as_ref().is_some_and(egui::Response::clicked) || by_plugin {
            app.actions
                .push(Action::SetNowPlayingTab((!selected).then_some(*shown)));
        }
        if let Some(key) = &key {
            if let Some(response) = &response {
                super::plugin_dom::host_clicks(&ui, key, response);
            }
            let entry = crate::luna::dom_anchors::NowPlayingTab {
                name: tab_name(*shown),
                label: label.to_string(),
                pressed: selected,
                rect: response
                    .as_ref()
                    .and_then(|r| super::plugin_dom::rect(r.rect)),
            };
            super::plugin_dom::note(|f| {
                if let Some(np) = f.now_playing.as_mut() {
                    // Drawn right to left: each goes in front.
                    np.tabs.insert(0, entry);
                }
            });
            super::plugin_slots::inline(&mut ui, key, crate::luna::dom::Position::Before);
        }
    }
    if luna {
        super::plugin_slots::inline(
            &mut ui,
            crate::luna::dom_anchors::keys::NP_CONTENT_BUTTONS,
            crate::luna::dom::Position::Prepend,
        );
    }
}

/// Text/icon colour for a now-playing header icon button (`key` or
/// `key:icon`), `grey` without a plugin's own.
pub(super) fn header_icon_ink(key: &str, grey: Color32) -> Color32 {
    if !super::plugin_dom::on() {
        return grey;
    }
    let from_btn = super::plugin_dom::anchor_look(key)
        .as_ref()
        .map(|l| super::plugin_dom::look_text(key, Some(l), grey))
        .unwrap_or(grey);
    let icon_key = format!("{key}:icon");
    super::plugin_dom::anchor_look(&icon_key)
        .as_ref()
        .map(|l| super::plugin_dom::look_text(&icon_key, Some(l), from_btn))
        .unwrap_or(from_btn)
}

/// The name in a tab's `data-test=toggle-<name>`.
fn tab_name(tab: NowPlayingTab) -> &'static str {
    match tab {
        NowPlayingTab::SimilarTracks => "similar-tracks",
        NowPlayingTab::Credits => "credits",
        NowPlayingTab::Lyrics => "lyrics",
    }
}

/// TIDAL's tab pill: 30 high, 14/20 w600; the open one white with black
/// words, the others grey words on nothing.
pub(super) fn pill_tab(
    ui: &mut egui::Ui,
    tab: NowPlayingTab,
    label: &str,
    selected: bool,
) -> egui::Response {
    let key = if super::plugin_dom::on() {
        Some(crate::luna::dom_anchors::keys::now_playing_tab(tab_name(
            tab,
        )))
    } else {
        None
    };
    pill_holding(ui, key.as_deref(), label, selected, 0.0, None, None)
}

/// [`pill`] with `extra` points of padding after its words, at least `min`
/// wide and with `corners` instead of its round ends, as a plugin's style on
/// the tab asks (radiant-lyrics' room for its sparkle in Lyrics, and the
/// wider, square-bottomed tab its options menu hangs from). TIDAL's tab
/// centres its words in what its padding leaves, so in a pill wider than
/// they need they stand in the middle of that.
fn pill_holding(
    ui: &mut egui::Ui,
    key: Option<&str>,
    label: &str,
    selected: bool,
    extra: f32,
    min: Option<f32>,
    corners: Option<CornerRadius>,
) -> egui::Response {
    let ink = ink(ui.ctx());
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        theme::semibold(14.0),
        Color32::PLACEHOLDER,
    );
    let natural = galley.size().x + 22.0 + extra.max(0.0);
    let size = vec2(natural.max(min.unwrap_or(0.0)), 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    // TIDAL's tab pills fade their fill and words (`.2s`).
    let chosen = crate::motion::progress(
        ui.ctx(),
        response.id.with("selected"),
        selected,
        crate::motion::tidal::TAB,
    );
    let hover = crate::motion::progress(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::TAB,
    );
    let fill = match key {
        Some(key) if super::plugin_dom::on() => {
            let look = super::plugin_dom::anchor_look(key);
            let clears = look
                .as_ref()
                .is_some_and(|l| l.fill.is_some_and(|c| c.a() == 0))
                || super::plugin_dom::clears_fill(key);
            if clears {
                Color32::TRANSPARENT
            } else if let Some(c) = look.as_ref().and_then(|l| l.fill).filter(|c| c.a() > 0) {
                c
            } else if chosen > 0.0 {
                super::plugin_dom::surface(key, ink.text.gamma_multiply(chosen))
            } else {
                super::plugin_dom::surface(key, Color32::TRANSPARENT)
            }
        }
        _ if chosen > 0.0 => ink.text.gamma_multiply(chosen),
        _ => Color32::TRANSPARENT,
    };
    if fill.a() > 0 {
        if let Some(key) = key {
            super::plugin_dom::claim_fill_of(key);
        }
        ui.painter()
            .rect_filled(rect, corners.unwrap_or(CornerRadius::same(15)), fill);
    }
    let default_text = crate::motion::blend(
        crate::motion::blend(ink.grey, ink.text, hover),
        if ink.palette.dark {
            Color32::from_rgb(0x10, 0x10, 0x10)
        } else {
            ink.palette.window
        },
        chosen,
    );
    let text = if let Some(key) = key
        && super::plugin_dom::on()
    {
        let span_key = format!("{key}:span");
        let span_look = super::plugin_dom::anchor_look(&span_key);
        let btn_look = super::plugin_dom::anchor_look(key);
        let from_btn = super::plugin_dom::look_text(key, btn_look.as_deref(), default_text);
        super::plugin_dom::look_text(&span_key, span_look.as_deref(), from_btn)
    } else {
        default_text
    };
    let content = (rect.left() + 11.0)..(rect.right() - 11.0 - extra.max(0.0));
    let left = (content.start + content.end - galley.size().x) / 2.0;
    ui.painter().galley(
        pos2(
            left.max(content.start),
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text,
    );
    theme::focus_ring(ui, &response);
    response
}

/// The cover, square and unrounded, with a soft shadow, tilting under the
/// pointer.
fn big_cover(app: &App, ui: &mut egui::Ui, cover: Rect) {
    let Some(now) = app.now_playing() else {
        return;
    };
    // A plugin hid the artwork or its picture: nothing is painted there.
    {
        use crate::luna::dom_anchors::keys::{NP_ARTWORK, NP_ARTWORK_IMG, NP_ARTWORK_TILT};
        if super::plugin_dom::hidden(NP_ARTWORK)
            || super::plugin_dom::hidden(NP_ARTWORK_TILT)
            || super::plugin_dom::hidden(NP_ARTWORK_IMG)
        {
            return;
        }
    }
    // Everything painted for the cover from here on (the still cover or an
    // animated one's frame) leans under the pointer.
    let _tilt = super::cover_tilt::begin(ui, cover);
    // Drawn inside the tilt so it leans with the cover. TIDAL: `box-shadow: 0 16px 32px rgba(0,0,0,.3)`.
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 16],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(77),
        }
        .as_shape(cover, 0.0),
    );
    // A picture a plugin put in the artwork's `img` is the one shown.
    let plugin_cover =
        super::plugin_dom::picture(|| crate::luna::dom_anchors::keys::NP_ARTWORK_IMG)
            .filter(|src| Some(src.as_str()) != now.art_url.as_deref())
            .filter(|src| Some(src.as_str()) != now.art_small.as_deref());
    let placeholder = ink(ui.ctx()).palette;
    widgets::playing_cover(
        ui,
        &placeholder,
        app.backend.art(),
        "now-playing-view",
        plugin_cover
            .as_deref()
            .or(now.art_url.as_deref())
            .or(now.art_small.as_deref()),
        cover,
        0.0,
        super::plugin_dom::playing_cover_style(1).as_ref(),
    );
    // TIDAL's animated cover over the still one; held while paused.
    if app.settings.animated_covers
        && let Some(video) = crate::video_cover::of_now_playing(app, &now)
    {
        crate::video_cover::paint(
            ui,
            app.backend.art(),
            &video,
            cover,
            egui::CornerRadius::ZERO,
            now.playing,
        );
    }
    // What plugins put in the tilting box (after the picture, or at its
    // end) leans with it.
    if super::plugin_dom::on() {
        use crate::luna::dom::Position;
        use crate::luna::dom_anchors::keys::{NP_ARTWORK_IMG, NP_ARTWORK_TILT};
        super::plugin_slots::positioned_here(ui, NP_ARTWORK_IMG, Position::After);
        super::plugin_slots::positioned_here(ui, NP_ARTWORK_TILT, Position::Append);
    }
}

/// Credits: each role in white above its names in grey, TIDAL artists as
/// cyan links; then Released and Label. The block sits in the middle of
/// the column.
fn credits(app: &mut App, ui: &mut egui::Ui) {
    let ink = ink(ui.ctx());
    if app.network_reachable {
        app.request_credits();
    }
    let credits = match std::mem::replace(&mut app.credits, Loadable::NotLoaded) {
        Loadable::Loaded(credits) => credits,
        other => {
            app.credits = other;
            match &app.credits {
                Loadable::Failed(error) => {
                    if !app.network_reachable {
                        widgets::empty_state(
                            ui,
                            &ink.palette,
                            Icon::WifiOff,
                            &gettext(app.locale, "You're offline"),
                            &gettext(
                                app.locale,
                                "Tidalfast will reconnect automatically when your connection returns.",
                            ),
                        );
                        return;
                    }
                    let message = widgets::sanitize_error_message(error, app.locale).into_owned();
                    theme::text(ui, message, theme::regular(14.0), ink.grey);
                    ui.add_space(8.0);
                    if theme::pill_button(
                        ui,
                        &ink.palette,
                        &gettext(app.locale, "Try again"),
                        false,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::RetryCredits);
                    }
                }
                Loadable::Loading | Loadable::NotLoaded => {
                    if !app.network_reachable {
                        widgets::empty_state(
                            ui,
                            &ink.palette,
                            Icon::WifiOff,
                            &gettext(app.locale, "You're offline"),
                            &gettext(
                                app.locale,
                                "Tidalfast will reconnect automatically when your connection returns.",
                            ),
                        );
                        return;
                    }
                    skeleton::lines(ui, &ink.palette, 10, 32.0, 14.0, true);
                }
                Loadable::Loaded(_) => unreachable!(),
            }
            return;
        }
    };
    show_loaded_credits(app, ui, &credits);
    app.credits = Loadable::Loaded(credits);
}

fn show_loaded_credits(app: &mut App, ui: &mut egui::Ui, credits: &crate::model::TrackCredits) {
    let grey = ink(ui.ctx()).grey;
    let empty = credits.roles.is_empty() && credits.released.is_none() && credits.label.is_none();
    // Luna: TIDAL's credits box is in the page; a plugin that hides it
    // (TidalEQ's tabs) shows what it put after it in its place. Keep the
    // anchor and plugin slots active even when a track has no credits.
    if super::plugin_dom::on() {
        use crate::luna::dom::Position;
        use crate::luna::dom_anchors::keys::{NP_CREDITS, NP_PANEL_CONTENT};
        let column = ui.max_rect();
        super::plugin_dom::note(|f| {
            if let Some(np) = f.now_playing.as_mut() {
                np.credits_rect = super::plugin_dom::rect(column);
            }
        });
        if !super::plugin_dom::hidden(NP_CREDITS) {
            if empty {
                theme::text(
                    ui,
                    gettext(app.locale, "No credits for this track."),
                    theme::regular(14.0),
                    grey,
                );
            } else {
                credits_list(app, ui, credits);
            }
        }
        // After the box, which is the panel's last child: an append to it.
        super::plugin_slots::column(ui, NP_CREDITS, Position::After);
        super::plugin_slots::column(ui, NP_PANEL_CONTENT, Position::Append);
    } else if empty {
        theme::text(
            ui,
            gettext(app.locale, "No credits for this track."),
            theme::regular(14.0),
            grey,
        );
    } else {
        credits_list(app, ui, credits);
    }
}

/// The credits' roles and full wrapped clickable contributor lists.
fn credits_list(app: &mut App, ui: &mut egui::Ui, credits: &crate::model::TrackCredits) {
    let Ink { text, grey, .. } = ink(ui.ctx());
    let prev_scroll_style = super::apply_scrollbar_theme(ui);
    egui::ScrollArea::vertical()
        .id_salt("now-playing-credits")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(prev) = &prev_scroll_style {
                *ui.style_mut() = (**prev).clone();
            }
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().interact_size.y = 18.0;
            for credit in &credits.roles {
                theme::text(ui, &credit.role, theme::bold(14.0), text);
                ui.add_space(3.0);
                wrapped_names(app, ui, &credit.contributors, theme::medium(14.0));
                ui.add_space(25.0);
            }
            if let Some(year) = &credits.released {
                theme::text(ui, gettext(app.locale, "Released"), theme::bold(14.0), text);
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    theme::text(ui, year, theme::medium(14.0), grey);
                });
                ui.add_space(25.0);
            }
            if let Some(label) = &credits.label {
                theme::text(ui, gettext(app.locale, "Label"), theme::bold(14.0), text);
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    theme::text(ui, label, theme::medium(14.0), grey);
                });
                ui.add_space(25.0);
            }
        });
    if let Some(prev) = prev_scroll_style {
        *ui.style_mut() = (*prev).clone();
    }
}

/// Full wrapped contributor names separated by commas, without single-line
/// truncation. Followed TIDAL artists render in cyan; others in grey.
pub(super) fn wrapped_names(
    app: &mut App,
    ui: &mut egui::Ui,
    people: &[ArtistRef],
    font: egui::FontId,
) {
    let Ink { grey, follow, .. } = ink(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for (index, person) in people.iter().enumerate() {
            if index > 0 {
                theme::text(ui, ", ", font.clone(), grey);
            }
            match &person.id {
                Some(id) => {
                    let followed = app.is_saved(&format!("tidal:artist:{id}")).unwrap_or(false);
                    let color = if followed { follow } else { grey };
                    if theme::link(ui, &person.name, font.clone(), color).clicked() {
                        app.actions.push(Action::Open(Page::Artist(id.clone())));
                    }
                }
                None => {
                    theme::text(ui, &person.name, font.clone(), grey);
                }
            }
        }
        ui.spacing_mut().item_spacing = prev_spacing;
    });
}

/// Names separated by commas; TIDAL artists are links, cyan for the ones
/// the person follows (TIDAL's way), grey for the others. When they do not
/// all fit, the whole names that do are kept and one ", …" ends the line
/// (a name cut half way, or one "…" per name left over, would run on past
/// the line's end).
pub(super) fn names(app: &mut App, ui: &mut egui::Ui, people: &[ArtistRef], font: egui::FontId) {
    let Ink { grey, follow, .. } = ink(ui.ctx());
    let _ = names_in(app, ui, people, font, (grey, follow));
}

/// The play queue's artist names in `palette` (the queue's own): the
/// view's grey for every name, a followed artist's too, and the playing
/// song's (TIDAL 2.46.0's queue draws them all in its 55 % white, Eminem
/// followed or not, captured with no theme). Under a theme that paints a
/// light window the names take its words' grey (Tidal Light's 70 % black),
/// as TIDAL's restyled words do, where the pale grey would not read on it.
/// Under a dark window a theme's own rule for TIDAL's artist line colours
/// them (Blur's near white), else they keep the grey.
pub(crate) fn queue_name_colors(palette: &theme::Palette) -> (Color32, Color32) {
    let plain = if !palette.dark {
        palette.secondary
    } else {
        super::plugin_dom::queue_artist_rule().unwrap_or(GREY)
    };
    (plain, plain)
}

/// [`names`] in `colors`: the plain names' and the followed artists'.
pub(super) fn names_in(
    app: &mut App,
    ui: &mut egui::Ui,
    people: &[ArtistRef],
    font: egui::FontId,
    colors: (Color32, Color32),
) -> Vec<egui::Rect> {
    let (plain, follow) = colors;
    // Each name's box, in order (the ones that fit).
    let mut drawn = Vec::new();
    // egui keeps laid-out text in its cache, so measuring each frame is a
    // lookup, not a new layout.
    let width = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_string(), font.clone(), GREY)
            .size()
            .x
    };
    let available = ui.available_width();
    let comma = width(", ");
    let mut total = 0.0;
    let mut kept = people.len();
    let ellipsis = width(", \u{2026}");
    for (index, person) in people.iter().enumerate() {
        total += width(&person.name) + if index > 0 { comma } else { 0.0 };
        if total + ellipsis > available && kept == people.len() {
            kept = index;
        }
    }
    let clipped = total > available;
    // The first name alone too long: it is drawn and ends in its own "…".
    let shown = if clipped { kept.max(1) } else { people.len() };
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    for (index, person) in people[..shown].iter().enumerate() {
        if index > 0 {
            theme::text(ui, ", ", font.clone(), plain);
        }
        match &person.id {
            Some(id) => {
                let followed = app.is_saved(&format!("tidal:artist:{id}")).unwrap_or(false);
                let color = if followed { follow } else { plain };
                let link = theme::link(ui, &person.name, font.clone(), color);
                if link.clicked() {
                    app.actions.push(Action::Open(Page::Artist(id.clone())));
                }
                drawn.push(link.rect);
            }
            None => {
                drawn.push(theme::text(ui, &person.name, font.clone(), plain).rect);
            }
        }
    }
    if clipped && kept > 0 {
        theme::text(ui, ", \u{2026}", font, plain);
    }
    ui.spacing_mut().item_spacing.x = spacing;
    drawn
}

/// Similar tracks: "Mixes & Radio" (the artist's and the song's radio),
/// then the song's radio as "Suggested tracks".
fn similar(app: &mut App, ui: &mut egui::Ui) {
    let Some(now) = app.now_playing() else {
        return;
    };
    let seed = now.uri.clone();
    let is_track = crate::util::uri_kind(&seed) == Some("track");
    if is_track && app.network_reachable && !app.radio_pages.contains_key(&seed) {
        app.ensure_loaded(Page::Radio(seed.clone()));
    }
    let songs = app
        .radio_pages
        .get(&seed)
        .map(|page| page.songs.clone())
        .unwrap_or(Loadable::NotLoaded);
    let art = now.art_small.clone().or_else(|| now.art_url.clone());
    let first_artist = now.artists.first().and_then(|artist| {
        artist
            .id
            .as_ref()
            .map(|id| (artist.name.clone(), id.clone()))
    });
    let ink = ink(ui.ctx());
    let prev_scroll_style = super::apply_scrollbar_theme(ui);
    egui::ScrollArea::vertical()
        .id_salt(("now-playing-similar", &seed))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(prev) = &prev_scroll_style {
                *ui.style_mut() = (**prev).clone();
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            if first_artist.is_some() || is_track {
                theme::text(
                    ui,
                    gettext(app.locale, "Mixes & Radio"),
                    theme::bold(18.0),
                    ink.text,
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 15.0;
                    if let Some((artist_name, id)) = &first_artist {
                        radio_card(
                            app,
                            ui,
                            RadioCard {
                                kind: gettext(app.locale, "Artist Radio").into_owned(),
                                caption: gettext(app.locale, "Artist radio").into_owned(),
                                name: artist_name.clone(),
                                art: art.as_deref(),
                                seed: format!("tidal:artist:{id}"),
                            },
                        );
                    }
                    if is_track {
                        radio_card(
                            app,
                            ui,
                            RadioCard {
                                kind: gettext(app.locale, "Track Radio").into_owned(),
                                caption: gettext(app.locale, "Track radio").into_owned(),
                                name: now.title.clone(),
                                art: art.as_deref(),
                                seed: seed.clone(),
                            },
                        );
                    }
                });
                ui.add_space(40.0);
            }
            theme::text(
                ui,
                gettext(app.locale, "Suggested tracks"),
                theme::bold(16.0),
                ink.text,
            );
            ui.add_space(12.0);
            if !is_track {
                theme::text(
                    ui,
                    gettext(app.locale, "Similar tracks are not available for music videos."),
                    theme::regular(14.0),
                    ink.grey,
                );
                ui.add_space(24.0);
                return;
            }
            match songs {
                Loadable::Loaded(songs) => {
                    let uris: Vec<String> = songs.iter().map(|song| song.uri.clone()).collect();
                    for (index, song) in songs.iter().enumerate() {
                        suggested_row(app, ui, song, index, &uris);
                    }
                }
                Loadable::Failed(error) => {
                    if !app.network_reachable {
                        widgets::empty_state(
                            ui,
                            &ink.palette,
                            Icon::WifiOff,
                            &gettext(app.locale, "You're offline"),
                            &gettext(
                                app.locale,
                                "Tidalfast will reconnect automatically when your connection returns.",
                            ),
                        );
                    } else {
                        let error = error.clone();
                        widgets::error_row(ui, app, &error, Some(Page::Radio(seed.clone())));
                    }
                }
                Loadable::Loading | Loadable::NotLoaded => {
                    if !app.network_reachable {
                        widgets::empty_state(
                            ui,
                            &ink.palette,
                            Icon::WifiOff,
                            &gettext(app.locale, "You're offline"),
                            &gettext(
                                app.locale,
                                "Tidalfast will reconnect automatically when your connection returns.",
                            ),
                        );
                    } else {
                        skeleton::list_rows(ui, &ink.palette, 6, 60.0, 52.0, false);
                    }
                }
            }
            ui.add_space(24.0);
        });
    if let Some(prev) = prev_scroll_style {
        *ui.style_mut() = (*prev).clone();
    }
}

struct RadioCard<'a> {
    /// "Artist Radio", over the art.
    kind: String,
    /// "Artist radio", under the name.
    caption: String,
    name: String,
    art: Option<&'a str>,
    seed: String,
}

/// A 134-point radio card: the art with its kind and name over a dark
/// foot, then the name and the kind under it.
fn radio_card(app: &mut App, ui: &mut egui::Ui, card: RadioCard<'_>) {
    let side = 134.0;
    let (rect, response) = ui.allocate_exact_size(vec2(side, side + 50.0), Sense::click());
    let image = Rect::from_min_size(rect.min, vec2(side, side));
    let ink = ink(ui.ctx());
    widgets::paint_cover(
        ui,
        &ink.palette,
        card.art,
        image,
        2.0,
        Icon::Radio,
        Some(app.backend.art()),
    );
    let foot = Rect::from_min_max(pos2(image.left(), image.bottom() - 52.0), image.max);
    widgets::paint_vertical_gradient(
        ui,
        foot,
        Color32::from_black_alpha(0),
        Color32::from_black_alpha(200),
    );
    let painter = ui.painter().with_clip_rect(image);
    painter.text(
        pos2(image.left() + 10.0, image.bottom() - 30.0),
        egui::Align2::LEFT_BOTTOM,
        &card.kind,
        theme::semibold(11.0),
        Color32::from_white_alpha(210),
    );
    let name = widgets::ellipsized(
        ui,
        &card.name,
        theme::bold(13.0),
        Color32::WHITE,
        side - 20.0,
        1,
    );
    painter.galley(
        pos2(image.left() + 10.0, image.bottom() - 28.0),
        name,
        Color32::WHITE,
    );
    let title = widgets::ellipsized(ui, &card.name, theme::semibold(14.0), ink.text, side, 1);
    ui.painter()
        .galley(pos2(rect.left(), image.bottom() + 10.0), title, ink.text);
    ui.painter().text(
        pos2(rect.left(), image.bottom() + 31.0),
        egui::Align2::LEFT_TOP,
        &card.caption,
        theme::medium(14.0),
        ink.grey,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("{} {}", card.kind, card.name),
        )
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        app.actions.push(Action::Open(Page::Radio(card.seed)));
    }
}

/// One suggested song: 52-point cover, title with the explicit badge,
/// artists; add to queue and "…" at the right. 60 apart.
fn suggested_row(app: &mut App, ui: &mut egui::Ui, song: &Track, index: usize, uris: &[String]) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 60.0), Sense::click_and_drag());
    let now = app.now_playing();
    let is_active = now.as_ref().is_some_and(|n| n.uri == song.uri);
    let is_playing = is_active && now.as_ref().is_some_and(|n| n.playing);
    let item = PlayableItem::Track(song.clone().into());
    widgets::track_drag_source(ui, &response, &item, song.image(80));
    let ink = ink(ui.ctx());
    if response.hovered() {
        ui.painter().rect_filled(
            rect.expand2(vec2(6.0, 0.0)),
            CornerRadius::same(4),
            ink.wash(14),
        );
    } else if is_active {
        ui.painter().rect_filled(
            rect.expand2(vec2(6.0, 0.0)),
            CornerRadius::same(4),
            ink.wash(8),
        );
    }
    let cover = Rect::from_min_size(pos2(rect.left(), rect.top() + 4.0), vec2(52.0, 52.0));
    widgets::paint_cover(
        ui,
        &ink.palette,
        song.image(80),
        cover,
        2.0,
        Icon::Music,
        Some(app.backend.art()),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(cover, CornerRadius::same(2), Color32::from_black_alpha(140));
        let glyph = if is_playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        glyph
            .image(Color32::WHITE, 16.0)
            .paint_at(ui, Rect::from_center_size(cover.center(), vec2(16.0, 16.0)));
    }
    let buttons = 80.0;
    let text = Rect::from_min_max(
        pos2(cover.right() + 11.0, rect.top()),
        pos2(rect.right() - buttons, rect.bottom()),
    );
    // TIDAL: the title's middle 17 under the cover's top, the artists' 20
    // below it.
    let line = |top: f32| {
        Rect::from_min_max(
            pos2(text.left(), rect.top() + top),
            pos2(text.right(), rect.top() + top + 20.0),
        )
    };
    let mut title_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(line(11.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    title_ui.spacing_mut().item_spacing.x = 8.0;
    let title_color = if is_active {
        ink.palette.playing(super::player_bar::playing_quality(app))
    } else {
        ink.text
    };
    let galley = widgets::ellipsized(
        &title_ui,
        &song.name,
        theme::semibold(14.0),
        title_color,
        (text.width() - 30.0).max(20.0),
        1,
    );
    title_ui.add(egui::Label::new(galley).selectable(false));
    if song.explicit {
        widgets::explicit_badge(&mut title_ui, &ink.palette);
    }
    let mut artists_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(line(31.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    names(app, &mut artists_ui, &song.artists, theme::medium(14.0));
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(rect.right() - buttons, rect.top()),
                rect.max,
            ))
            .layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = 8.0;
    let more = theme::icon_button(
        &mut right,
        Icon::Ellipsis,
        16.0,
        ink.grey,
        ink.text,
        &gettext(app.locale, "More"),
    );
    widgets::show_menu_popup(&more, None, app.palette, |ui| {
        widgets::item_menu(ui, app, &item, None, None);
    });
    if theme::icon_button(
        &mut right,
        Icon::ListPlus,
        16.0,
        ink.grey,
        ink.text,
        &gettext(app.locale, "Add to queue"),
    )
    .clicked()
    {
        app.actions.push(Action::AddToQueue {
            uri: song.uri.clone(),
            label: song.name.clone(),
        });
    }
    widgets::show_context_menu(
        &response,
        Some(ui.make_persistent_id(("now-playing-suggested-menu", index))),
        app.palette,
        |ui| widgets::item_menu(ui, app, &item, None, None),
    );
    if response.double_clicked() || (response.clicked() && ui.rect_contains_pointer(cover)) {
        if is_active {
            app.actions.push(Action::TogglePlay);
        } else {
            app.actions.push(Action::PlayUris {
                uris: uris.to_vec(),
                index: index as u32,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{credits, place, similar};
    use crate::app::App;
    use crate::theme;
    use egui::{Rect, pos2, vec2};

    #[test]
    fn the_cover_matches_tidal_alone_and_beside_a_tab() {
        // TIDAL's window: 2000x1107 with a 28-point title bar and an
        // 88-point player bar under the view.
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(2000.0, 1107.0));
        let alone = place(area, 28.0, 1019.0, false);
        assert!((alone.cover.width() - 720.0).abs() < 2.0);
        assert!((alone.cover.center().x - 1000.0).abs() < 1.0);
        assert!((alone.cover.center().y - 567.5).abs() < 1.0);
        let beside = place(area, 28.0, 1019.0, true);
        assert!((beside.cover.width() - 682.0).abs() < 3.0);
        assert!((beside.cover.left() - 243.0).abs() < 3.0);
        let content = beside.content.unwrap();
        assert!((content.left() - 1016.0).abs() < 1.0);
        assert!((content.right() - 1757.0).abs() < 2.0);
        // TIDAL desktop, 2137x1183 with its play queue open: the view is
        // 1787 wide under a 30-point title bar, the cover 572 at x 259.
        let narrowed = Rect::from_min_max(pos2(0.0, 0.0), pos2(1787.0, 1183.0));
        let beside = place(narrowed, 30.0, 1095.0, true);
        assert!((beside.cover.width() - 572.0).abs() < 3.0);
        assert!((beside.cover.left() - 259.0).abs() < 7.0);
        let content = beside.content.unwrap();
        assert!((content.left() - 926.0).abs() < 2.0);
        let alone = place(narrowed, 30.0, 1095.0, false);
        assert!((alone.cover.width() - 768.0).abs() < 3.0);
        assert!((alone.cover.left() - 510.0).abs() < 3.0);
        // A 1000 window with the queue open: the tab alone, 58 in.
        let narrow = Rect::from_min_max(pos2(0.0, 0.0), pos2(650.0, 1183.0));
        let beside = place(narrow, 30.0, 1095.0, true);
        assert_eq!(beside.cover.width(), 0.0);
        assert_eq!(beside.content.unwrap().left(), 58.0);
    }

    /// Alone in the 650 a 1000 window leaves beside the open queue, TIDAL's
    /// cover is 440, 105 from either side (Tidalfast drew 554, 48 in).
    #[test]
    fn a_narrow_views_cover_leaves_tidals_margins() {
        let narrow = Rect::from_min_max(pos2(0.0, 0.0), pos2(650.0, 1183.0));
        let alone = place(narrow, 30.0, 1095.0, false);
        assert_eq!(alone.cover.width(), 440.0);
        assert_eq!(alone.cover.left(), 105.0);
    }

    fn test_app() -> (crate::app::App, std::path::PathBuf) {
        let root = crate::paths::unique_test_dir("now-playing-credits-test");
        let mut app = crate::app::App::new(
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
        app.credits = crate::model::Loadable::Loaded(crate::model::TrackCredits::default());
        (app, root)
    }

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_texts(s, out)),
            _ => {}
        }
    }

    fn run_empty_credits_with_overlay(
        overlay: crate::luna::dom::DomOverlay,
    ) -> (Vec<String>, Option<[f32; 4]>) {
        let (mut app, root) = test_app();
        crate::ui::plugin_dom::test_overlay(Some(overlay));
        let _ = crate::ui::plugin_dom::test_frame_reset(None);
        crate::ui::plugin_dom::note(|f| {
            f.now_playing = Some(crate::luna::dom_anchors::NowPlaying::default());
        });
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    pos2(0.0, 0.0),
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::credits(&mut app, ui);
            },
        );
        out.textures_delta.clear();
        let frame = crate::ui::plugin_dom::test_frame_reset(None);
        crate::ui::plugin_dom::test_overlay(None);
        let _ = std::fs::remove_dir_all(&root);
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        let credits_rect = frame.now_playing.and_then(|np| np.credits_rect);
        (texts, credits_rect)
    }

    #[test]
    fn empty_credits_panel_registers_anchor_and_renders_plugin_slots() {
        use crate::luna::dom::{DomOverlay, HostOverride, Injected, Position, Style, VNode};
        use crate::luna::dom_anchors::keys;

        let text_node = |id: u64, label: &str| VNode {
            id,
            tag: "div".into(),
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some(label.into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };

        // 1. NP_CREDITS visible: empty-state text, both plugin slots, and credits_rect are present.
        let visible_overlay = DomOverlay {
            version: 1,
            injected: vec![
                Injected {
                    anchor: keys::NP_CREDITS.into(),
                    position: Position::After,
                    nodes: vec![text_node(1, "AFTER-CREDITS-SLOT")],
                },
                Injected {
                    anchor: keys::NP_PANEL_CONTENT.into(),
                    position: Position::Append,
                    nodes: vec![text_node(2, "APPEND-PANEL-SLOT")],
                },
            ],
            ..DomOverlay::default()
        };
        let (texts, credits_rect) = run_empty_credits_with_overlay(visible_overlay);
        assert!(
            credits_rect.is_some(),
            "NP_CREDITS rect must be recorded when credits are empty"
        );
        assert!(
            texts.iter().any(|t| t == "No credits for this track."),
            "empty credits message must still render: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "AFTER-CREDITS-SLOT"),
            "NP_CREDITS After slot must render: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "APPEND-PANEL-SLOT"),
            "NP_PANEL_CONTENT Append slot must render: {texts:?}"
        );

        // 2. NP_CREDITS hidden via display: none: empty-state text is hidden, slots still run.
        let mut hidden_overlay = DomOverlay {
            version: 2,
            injected: vec![
                Injected {
                    anchor: keys::NP_CREDITS.into(),
                    position: Position::After,
                    nodes: vec![text_node(3, "AFTER-CREDITS-SLOT")],
                },
                Injected {
                    anchor: keys::NP_PANEL_CONTENT.into(),
                    position: Position::Append,
                    nodes: vec![text_node(4, "APPEND-PANEL-SLOT")],
                },
            ],
            ..DomOverlay::default()
        };
        hidden_overlay.hosts.insert(
            keys::NP_CREDITS.into(),
            HostOverride {
                style: Style {
                    display: Some("none".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        let (texts, credits_rect) = run_empty_credits_with_overlay(hidden_overlay);
        assert!(
            credits_rect.is_some(),
            "NP_CREDITS rect must still be recorded when hidden"
        );
        assert!(
            !texts.iter().any(|t| t == "No credits for this track."),
            "hidden NP_CREDITS must suppress empty credits message: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "AFTER-CREDITS-SLOT"),
            "NP_CREDITS After slot must render even when NP_CREDITS is hidden: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "APPEND-PANEL-SLOT"),
            "NP_PANEL_CONTENT Append slot must render even when NP_CREDITS is hidden: {texts:?}"
        );
    }

    #[test]
    fn now_playing_credits_and_similar_handle_offline_and_music_videos() {
        let root = crate::paths::unique_test_dir("np-offline-video");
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
        app.settings.offline_mode = true;
        app.network_reachable = false;
        app.local.track = Some(crate::tidal_engine::LocalTrack {
            uri: "tidal:track:7".into(),
            title: "Offline Track".into(),
            artists: Vec::new(),
            album: String::new(),
            album_artist: None,
            art_url: None,
            art_small_url: None,
            duration_ms: 180_000,
            album_uri: None,
            isrc: None,
            track_number: None,
            disc_number: None,
        });
        app.local.playback = crate::tidal_engine::Playback::Playing;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 600.0));

        // 1. Offline Credits & Similar show "You're offline" instead of pulsing skeletons.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| credits(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(
            out.shapes.iter().any(|c| matches!(
                &c.shape,
                egui::Shape::Text(t) if t.galley.text() == "You're offline"
            )),
            "expected offline state in Credits"
        );

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| similar(&mut app, ui),
        );
        out.textures_delta.clear();
        assert!(
            out.shapes.iter().any(|c| matches!(
                &c.shape,
                egui::Shape::Text(t) if t.galley.text() == "You're offline"
            )),
            "expected offline state in Similar tracks"
        );

        // 2. Playing a music video shows clean unavailable note and omits Track Radio card.
        app.network_reachable = true;
        app.local.track = Some(crate::tidal_engine::LocalTrack {
            uri: "tidal:video:441699021".into(),
            title: "Video Clip".into(),
            artists: Vec::new(),
            album: String::new(),
            album_artist: None,
            art_url: None,
            art_small_url: None,
            duration_ms: 210_000,
            album_uri: None,
            isrc: None,
            track_number: None,
            disc_number: None,
        });
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| similar(&mut app, ui),
        );
        out.textures_delta.clear();
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t == "Similar tracks are not available for music videos."),
            "expected video unavailable note, got {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == "Track Radio"),
            "music video must not render a Track Radio card, got {texts:?}"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn credits_wrap_all_contributors_without_truncating() {
        let (mut app, root) = test_app();
        let people: Vec<crate::api::models::ArtistRef> = (1..=8)
            .map(|i| crate::api::models::ArtistRef {
                id: Some(format!("art-{i}")),
                name: format!("Contributor Name {i}"),
                ..Default::default()
            })
            .collect();
        app.credits = crate::model::Loadable::Loaded(crate::model::TrackCredits {
            roles: vec![crate::model::Credit {
                role: "Producer".into(),
                contributors: people.clone(),
            }],
            released: None,
            label: None,
        });
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(260.0, 500.0))),
                ..Default::default()
            },
            |ui| credits(&mut app, ui),
        );
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        for person in &people {
            assert!(
                texts.iter().any(|t| t == &person.name),
                "every wrapped contributor must render without ellipsis truncation: missing {:?} in {:?}",
                person.name,
                texts
            );
        }
        assert!(
            !texts.iter().any(|t| t.contains('\u{2026}')),
            "credits must not truncate contributor names with ellipsis: {texts:?}"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
