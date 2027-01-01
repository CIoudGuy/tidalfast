//! TIDAL's pinned bar on an album, playlist, mix or radio page: once the
//! header and its controls have scrolled away, a compact bar stays at the
//! top of the page with the cover, the title, who made it, and the page's
//! actions as icon-over-label buttons. The page scrolls under it.
//!
//! The page draws its header and controls as usual; both leave a note here
//! (what the bar needs, and where the controls sit), and `show`, called
//! after the page is drawn, pins the bar once the controls are above the
//! page's top. Nothing here runs a frame the bar is not shown, and the bar
//! asks for repaints only while it fades.

use std::sync::Arc;

use egui::{Align, Color32, Id, Layout, Rect, Sense, Vec2, pos2, vec2};

use crate::api::models::Playlist;
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Page};
use crate::theme::{self, Icon};

use super::collection::{self, Actions};
use super::widgets;

/// The bar's height: the 64-point cover with 12 above and below.
pub const BAR_HEIGHT: f32 = 88.0;
pub const COVER: f32 = 64.0;
/// The room a title and its byline need beside the cover before the
/// buttons give up their captions.
const MIN_TEXT: f32 = 140.0;
const LABELLED: f32 = 68.0;
const ICON_ONLY: f32 = 44.0;

/// What the page header leaves for the bar.
#[derive(Clone)]
pub struct HeroNote {
    pub title: String,
    pub color: Option<Color32>,
    /// The cover, already loaded for the header.
    pub cover: Option<String>,
    pub round: bool,
    pub liked: bool,
    pub byline: Vec<(String, Option<Page>)>,
    /// The first name's picture: `Some(None)` is the placeholder.
    pub avatar: Option<Option<String>>,
}

/// What the controls row leaves for the bar.
#[derive(Clone)]
pub struct ActionsNote {
    /// Where the Play and Shuffle row ends, on screen this frame.
    pub bottom: f32,
    pub uri: String,
    pub view: Option<Arc<[String]>>,
    pub filtered: bool,
    pub saved: Option<(String, bool)>,
    pub saved_icons: (Icon, Icon),
    pub saved_tooltips: (String, String),
    pub owned_playlist: Option<Playlist>,
    pub reload: Option<(Page, bool)>,
    pub name: String,
    pub save_radio: Option<String>,
    /// The album the Credits button opens, on an album page.
    pub credits: Option<String>,
}

impl ActionsNote {
    pub fn of(actions: &Actions<'_>, uri: &str, filtered: bool, bottom: f32) -> Self {
        Self {
            bottom,
            uri: uri.to_string(),
            view: actions.view.clone(),
            filtered,
            saved: actions.saved.clone(),
            saved_icons: actions.saved_icons,
            saved_tooltips: (
                actions.saved_tooltips.0.to_string(),
                actions.saved_tooltips.1.to_string(),
            ),
            owned_playlist: actions.owned_playlist.clone(),
            reload: actions.reload.clone(),
            name: actions.name.to_string(),
            save_radio: actions.save_radio.clone(),
            credits: collection::credits_album(actions).map(str::to_string),
        }
    }

    fn actions(&self) -> Actions<'_> {
        Actions {
            play_uri: Some(self.uri.clone()),
            view: self.view.clone(),
            saved: self.saved.clone(),
            saved_icons: self.saved_icons,
            saved_tooltips: (
                std::borrow::Cow::Borrowed(self.saved_tooltips.0.as_str()),
                std::borrow::Cow::Borrowed(self.saved_tooltips.1.as_str()),
            ),
            owned_playlist: self.owned_playlist.clone(),
            reload: self.reload.clone(),
            name: &self.name,
            save_radio: self.save_radio.clone(),
        }
    }

    /// How many buttons the bar carries: Play, Shuffle, the keep/Add one,
    /// an album's Credits, an own playlist's Edit and visibility, Share,
    /// More.
    fn buttons(&self) -> usize {
        // TIDAL's Tracks page: Play and Shuffle alone.
        if self.pills_only() {
            return 2;
        }
        let mut count = 3;
        count += usize::from(self.saved.is_some());
        count += usize::from(self.save_radio.is_some());
        count += usize::from(self.credits.is_some());
        if let Some(playlist) = &self.owned_playlist {
            count += 1 + usize::from(playlist.public.is_some());
        }
        count + usize::from(self.has_share())
    }

    fn has_share(&self) -> bool {
        self.save_radio.is_none() && !self.pills_only()
    }

    fn pills_only(&self) -> bool {
        collection::pills_only_uri(&self.uri)
    }
}

fn hero_id() -> Id {
    Id::new("collection-sticky-hero")
}

fn actions_id() -> Id {
    Id::new("collection-sticky-actions")
}

/// Forgets the notes of the last frame; called before a page is drawn.
pub fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        data.remove::<HeroNote>(hero_id());
        data.remove::<ActionsNote>(actions_id());
    });
}

/// The header's last note, for tests.
#[cfg(test)]
pub fn last_hero(ctx: &egui::Context) -> Option<HeroNote> {
    ctx.data(|data| data.get_temp::<HeroNote>(hero_id()))
}

pub fn note_hero(ui: &egui::Ui, note: HeroNote) {
    ui.data_mut(|data| data.insert_temp(hero_id(), note));
}

pub fn note_actions(ui: &egui::Ui, note: ActionsNote) {
    ui.data_mut(|data| data.insert_temp(actions_id(), note));
}

/// How the bar shares its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub button_width: f32,
    pub labels: bool,
    pub share: bool,
    /// The title and byline beside the cover.
    pub text: bool,
}

/// The narrowest an icon-only button gets (the 20-point icon with 8 either
/// side) when the title needs the room.
const SNUG: f32 = 36.0;
/// Between the title's room and the first button.
const GAP: f32 = 8.0;

/// Fits `buttons` buttons (Share among them when `has_share`) and the
/// cover into `avail`, giving up the least first: the captions, then Share
/// (it is in the More menu), then the title. `title_width` is the width
/// the whole title would take: icon-only buttons close up to `SNUG` points
/// (and Share goes) before the title is cut short while there is room
/// for all of it.
pub fn fit(avail: f32, buttons: usize, has_share: bool, title_width: f32) -> Fit {
    let count = |w: f32, n: usize| n as f32 * w;
    let candidates = [
        (LABELLED, true, true, true),
        (ICON_ONLY, false, true, true),
        (ICON_ONLY, false, false, true),
        (ICON_ONLY, false, false, false),
    ];
    // What is left for the title beside the cover.
    let room = |width: f32, share: bool, text: bool| {
        let n = buttons - usize::from(has_share && !share);
        if text {
            avail - count(width, n) - COVER - 16.0 - GAP
        } else {
            f32::MAX
        }
    };
    let pick = |(width, labels, share, text): (f32, bool, bool, bool)| Fit {
        button_width: width,
        labels,
        share,
        text,
    };
    for candidate in candidates {
        let (width, labels, share, text) = candidate;
        let n = buttons - usize::from(has_share && !share);
        let left = if text {
            COVER + 16.0 + MIN_TEXT
        } else {
            COVER + 16.0
        };
        if count(width, n) + left > avail {
            continue;
        }
        // The title is cut though icon-only buttons could close up: keep
        // Share while they do, and let it go only when that gives the
        // title all its room.
        let wanted = title_width.max(MIN_TEXT);
        if title_width > 0.0 && text && !labels && room(width, share, true) < wanted {
            let tighter = [(SNUG, false, share, true), (SNUG, false, false, true)];
            let better = tighter
                .into_iter()
                .find(|&(w, _, s, t)| room(w, s, t) >= wanted);
            // Even closed up the title is cut: the buttons still take no
            // more than they must, so it gets every point that is free.
            return pick(better.unwrap_or((SNUG, false, share, true)));
        }
        return pick(candidate);
    }
    let n = (buttons - usize::from(has_share)).max(1);
    Fit {
        button_width: ((avail - COVER - 16.0) / n as f32).clamp(28.0, ICON_ONLY),
        labels: false,
        share: false,
        text: false,
    }
}

/// Whether the bar is pinned: the controls row has left the page's top.
pub fn pinned(controls_bottom: f32, page_top: f32) -> bool {
    controls_bottom < page_top
}

/// Pins the bar at the top of `area` (the scrolled viewport) once the
/// page's controls are above it.
pub fn show(app: &mut App, ui: &mut egui::Ui, area: Rect) {
    let ctx = ui.ctx().clone();
    let hero = ui.data(|data| data.get_temp::<HeroNote>(hero_id()));
    let actions = ui.data(|data| data.get_temp::<ActionsNote>(actions_id()));
    let shown = match (&hero, &actions) {
        (Some(_), Some(actions)) => pinned(actions.bottom, area.top()),
        _ => false,
    };
    let fade = crate::motion::progress(
        &ctx,
        Id::new("collection-sticky-fade"),
        shown,
        crate::motion::tidal::HEADER,
    );
    let (Some(hero), Some(actions)) = (hero, actions) else {
        return;
    };
    if fade <= 0.0 {
        return;
    }
    let page = app.palette;
    let palette = bar_palette(&page);
    let locale = app.locale;
    let bar = Rect::from_min_size(area.min, vec2(area.width(), BAR_HEIGHT));
    // The bar takes the pointer from the rows scrolling under it.
    let blocker = ui.interact(
        bar,
        Id::new("collection-sticky-bar"),
        Sense::click_and_drag(),
    );
    super::cursor::keep_arrow(&ctx, blocker.id);
    let mut layer = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar)
            .layout(Layout::left_to_right(Align::Center)),
    );
    layer.set_clip_rect(bar.intersect(ui.clip_rect()));
    layer.multiply_opacity(fade);
    let ui = &mut layer;
    if palette != page {
        theme::apply_colors(ui, &palette);
    }
    // TIDAL's header backdrop: the page's colour, and in the dark theme
    // the blurred cover over it, as at the top of the page. A plugin may
    // take the cover off its `::before` and tint it instead
    // (NoPlaylistBackgroundImage).
    let key = crate::luna::dom_anchors::keys::PAGE_SMALL_HEADER;
    super::plugin_dom::page_small_header(bar);
    if let Some(nt) = crate::native_theme::active() {
        paint_native_bar(ui, bar, &nt, &palette);
    } else {
        let fill = super::plugin_dom::surface(key, palette.window);
        super::plugin_dom::claim_fill_of(key);
        ui.painter().rect_filled(bar, 0.0, fill);
        if palette.dark
            && !super::plugin_dom::before_image_removed(key)
            && let Some(url) = &hero.cover
        {
            let art = app.backend.art().clone();
            if let Some(texture) = app.softened_covers.wash(&ctx, &art, url) {
                let page = Rect::from_min_size(area.min, vec2(area.width(), 450.0));
                widgets::paint_cover_wash(ui, &texture, page, 0.4);
            }
        }
        super::plugin_dom::paint_host_layers(ui, key, bar);
        widgets::paint_vertical_gradient(
            ui,
            Rect::from_min_size(bar.left_bottom(), vec2(bar.width(), 10.0)),
            Color32::from_black_alpha(if palette.dark { 90 } else { 28 }),
            Color32::TRANSPARENT,
        );
    }
    let inner = bar.shrink2(vec2(widgets::PAGE_PADDING, 0.0));
    // The whole title, as wide as it would run: the bar closes its buttons
    // up before it cuts a title that would otherwise fit.
    let title_width = ui
        .painter()
        .layout_no_wrap(hero.title.clone(), theme::bold(20.0), Color32::WHITE)
        .size()
        .x;
    let fit = fit(
        inner.width(),
        actions.buttons(),
        actions.has_share(),
        title_width.ceil() + 2.0,
    );
    let controls_width = actions.buttons() as f32 * fit.button_width
        - if actions.has_share() && !fit.share {
            fit.button_width
        } else {
            0.0
        };
    let left_rect = Rect::from_min_max(
        inner.min,
        pos2(
            (inner.right() - controls_width - GAP).max(inner.left()),
            inner.bottom(),
        ),
    );
    app.palette = palette;
    paint_identity(app, ui, &hero, left_rect, &fit);
    let right_rect = Rect::from_min_max(
        pos2(
            (inner.right() - controls_width).max(inner.left()),
            inner.top(),
        ),
        inner.max,
    );
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    buttons(app, &mut right, &actions, &fit, locale);
    app.palette = page;
}

/// Where the bar's cover is drawn and where its title starts, from the
/// cover's layout box `cover` and what a theme made of the cover (its
/// style and the room its `margin-right` asks): a `scale` grows it about
/// its centre and a `translate` moves it, neither moving the title, which
/// starts 16 points (TIDAL's gap) and the margin after the box.
pub fn identity_layout(
    cover: Rect,
    themed: Option<&(super::plugin_dom::CoverStyle, f32)>,
) -> (Rect, f32) {
    let Some((style, after)) = themed else {
        return (cover, cover.right() + 16.0);
    };
    let drawn = Rect::from_center_size(cover.center() + style.offset, cover.size() * style.scale);
    (drawn, cover.right() + 16.0 + after)
}

/// The cover, the title and who made it.
fn paint_identity(app: &mut App, ui: &mut egui::Ui, hero: &HeroNote, rect: Rect, fit: &Fit) {
    let palette = app.palette;
    let cover = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - COVER / 2.0),
        Vec2::splat(COVER),
    );
    // A theme's rules on an album's cover (Giorgeous's `scale: 1.3` and
    // `margin-right: 15px`) grow it about its centre and push the title
    // along; its layout box stays where it was.
    let themed = super::plugin_dom::small_header_cover(cover);
    let (drawn, left) = identity_layout(cover, themed.as_ref());
    let style = themed.as_ref().map(|(style, _)| style);
    let radius = if hero.round {
        drawn.width() / 2.0
    } else {
        style.and_then(|s| s.radius).unwrap_or(4.0)
    };
    let opacity = style.map_or(1.0, |s| s.opacity);
    if opacity > 0.0 {
        let mut art_ui = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
        art_ui.set_clip_rect(ui.clip_rect());
        art_ui.multiply_opacity(opacity);
        for shadow in style.map(|s| s.shadows.as_slice()).unwrap_or_default() {
            art_ui
                .painter()
                .add(shadow.as_shape(drawn, egui::CornerRadius::same(radius as u8)));
        }
        if hero.liked {
            super::sidebar::liked_cover(&art_ui, drawn, radius);
        } else {
            let art = app.backend.art().clone();
            widgets::paint_cover_with_thumbnail(
                &art_ui,
                &palette,
                widgets::CoverSources {
                    requested: hero.cover.as_deref(),
                    filter: style.and_then(|s| s.filter.as_ref()),
                    held: style.is_some(),
                    ..Default::default()
                },
                drawn,
                radius,
                if hero.round { Icon::User } else { Icon::Music },
                Some(&art),
            );
        }
    }
    if !fit.text {
        return;
    }
    let width = (rect.right() - left).max(0.0);
    let text = Rect::from_min_max(pos2(left, rect.top()), pos2(left + width, rect.bottom()));
    let mut column = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(Layout::top_down(Align::Min)),
    );
    column.set_clip_rect(text.intersect(ui.clip_rect()));
    column.spacing_mut().item_spacing.y = 2.0;
    // Centred on the cover: the 28-point title line and the 20-point byline.
    let used = 28.0 + if hero.byline.is_empty() { 0.0 } else { 22.0 };
    column.add_space(((rect.height() - used) / 2.0).max(0.0));
    column.add(
        egui::Label::new(
            egui::RichText::new(&hero.title)
                .font(theme::bold(20.0))
                .color(hero.color.unwrap_or(palette.text)),
        )
        .truncate(),
    );
    if hero.byline.is_empty() {
        return;
    }
    column.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(avatar) = &hero.avatar {
            let (avatar_rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            let art = app.backend.art().clone();
            widgets::paint_cover(
                ui,
                &palette,
                avatar.as_deref(),
                avatar_rect,
                10.0,
                Icon::User,
                Some(&art),
            );
        }
        ui.spacing_mut().item_spacing.x = 0.0;
        let link = palette.text.gamma_multiply(0.8);
        for (index, (name, page)) in hero.byline.iter().enumerate() {
            if index > 0 {
                theme::text(ui, ", ", theme::semibold(14.0), link);
            }
            match page {
                Some(page) => {
                    if theme::link(ui, name, theme::semibold(14.0), link).clicked() {
                        app.actions.push(Action::Open(page.clone()));
                    }
                }
                None => {
                    theme::text(ui, name, theme::semibold(14.0), palette.secondary);
                }
            }
        }
    });
}

/// The buttons, from More at the right to Play at the left.
fn buttons(app: &mut App, ui: &mut egui::Ui, note: &ActionsNote, fit: &Fit, locale: Locale) {
    let palette = app.palette;
    let actions = note.actions();
    let uri = note.uri.as_str();
    ui.spacing_mut().item_spacing.x = 0.0;
    collection::set_button_width(ui, fit.button_width, fit.labels);
    if !note.pills_only() {
        let more =
            collection::captioned_button(ui, &palette, Icon::Ellipsis, &gettext(locale, "More"));
        crate::ui::widgets::menu_popup(&more)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| collection::more_menu(ui, app, uri, &actions));
    }
    if fit.share && note.has_share() {
        let share =
            collection::captioned_button(ui, &palette, Icon::Share, &gettext(locale, "Share"));
        crate::ui::widgets::menu_popup(&share)
            .frame(widgets::menu_frame(&palette))
            .show(|ui| collection::share_menu(ui, app, uri, &actions));
    }
    // TIDAL's bar lists Credits between Add and Share.
    if let Some(id) = &note.credits {
        let credits_ready = app.network_reachable
            || app
                .album_pages
                .get(id)
                .is_some_and(|p| p.credits.get().is_some() || p.review.get().is_some());
        if ui
            .add_enabled_ui(credits_ready, |ui| {
                collection::captioned_button(ui, &palette, Icon::Info, &gettext(locale, "Credits"))
            })
            .inner
            .clicked()
        {
            app.actions.push(Action::ShowAlbumCredits(id.clone()));
        }
    }
    if let Some(seed) = &note.save_radio
        && ui
            .add_enabled_ui(app.network_reachable, |ui| {
                collection::captioned_button(
                    ui,
                    &palette,
                    Icon::CirclePlus,
                    &gettext(locale, "Save as playlist"),
                )
            })
            .inner
            .clicked()
    {
        app.actions.push(Action::SaveRadio(seed.clone()));
    }
    if let Some(playlist) = &note.owned_playlist {
        if let Some(public) = playlist.public {
            let (icon, caption) = if public {
                (Icon::LockOpen, gettext(locale, "Public"))
            } else {
                (Icon::Lock, gettext(locale, "Private"))
            };
            if ui
                .add_enabled_ui(app.network_reachable, |ui| {
                    collection::captioned_button(ui, &palette, icon, &caption)
                })
                .inner
                .clicked()
            {
                app.actions.push(Action::SetPlaylistPublic {
                    id: playlist.id.clone(),
                    public: !public,
                });
            }
        }
        if ui
            .add_enabled_ui(app.network_reachable, |ui| {
                collection::captioned_button(ui, &palette, Icon::Pencil, &gettext(locale, "Edit"))
            })
            .inner
            .clicked()
        {
            collection::playlist_dialog(app, playlist);
        }
    }
    if let Some((saved_uri, saved)) = &note.saved {
        let (icon, caption, tooltip) = if *saved {
            (
                note.saved_icons.1,
                gettext(locale, "Added"),
                &note.saved_tooltips.1,
            )
        } else {
            (
                note.saved_icons.0,
                gettext(locale, "Add"),
                &note.saved_tooltips.0,
            )
        };
        if ui
            .add_enabled_ui(app.network_reachable, |ui| {
                collection::captioned_button_tinted(ui, icon, &caption, palette.text)
                    .on_hover_text(tooltip.as_str())
            })
            .inner
            .clicked()
        {
            app.actions.push(Action::ToggleSaved(saved_uri.clone()));
        }
    }
    let can_start = note.view.as_ref().is_none_or(|uris| !uris.is_empty())
        && (app.network_reachable || note.view.is_some());
    if ui
        .add_enabled_ui(can_start, |ui| {
            collection::captioned_button(ui, &palette, Icon::Shuffle, &gettext(locale, "Shuffle"))
        })
        .inner
        .clicked()
        && !app.play_pending(uri)
    {
        collection::press_shuffle(app, uri, &actions, note.filtered);
    }
    let (icon, label, context_here) = collection::play_face(app, uri);
    if ui
        .add_enabled_ui(context_here || can_start, |ui| {
            collection::captioned_button(ui, &palette, icon, &label)
        })
        .inner
        .clicked()
        && !app.play_pending(uri)
    {
        collection::press_play(app, uri, &actions, note.filtered, context_here);
    }
    collection::clear_button_style(ui);
}

/// The colours of what is on a pinned bar: the top bar's where a native theme
/// paints it like that.
pub(super) fn bar_palette(page: &theme::Palette) -> theme::Palette {
    let topbar = crate::native_theme::RegionKind::Topbar;
    let alike = crate::native_theme::active().is_some_and(|nt| {
        let own = nt.region(topbar);
        own.has_glass() || own.has_fill && own.fill.a() >= OPAQUE
    });
    if alike {
        super::on_region::palette(page, topbar)
    } else {
        *page
    }
}

/// The alpha from which a top bar's fill hides the page under a pinned bar.
const OPAQUE: u8 = 245;

/// A pinned bar's backdrop and hairline under a native theme: the top bar's
/// glass, or a fill that covers the page scrolling under it.
pub(super) fn paint_native_bar(
    ui: &egui::Ui,
    bar: Rect,
    nt: &crate::native_theme::ResolvedTheme,
    palette: &theme::Palette,
) {
    let topbar = crate::native_theme::RegionKind::Topbar;
    let hairline = || {
        let own = egui::Stroke::new(1.0, palette.hairline());
        let line_stroke = nt.edge_of(topbar).stroke(own);
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - line_stroke.width * 0.5,
            line_stroke,
        );
    };
    match native_sticky_backdrop(nt) {
        StickyBackdrop::Glass { veil } => {
            crate::native_theme::paint::paint_region_bg(
                ui,
                bar,
                egui::CornerRadius::ZERO,
                topbar,
                nt,
            );
            if let Some(tint) = veil {
                ui.painter().rect_filled(bar, 0.0, tint);
            }
            // The region draws the theme's own border itself.
            if !nt.edge_of(topbar).is_said() {
                hairline();
            }
        }
        StickyBackdrop::Opaque(fill) => {
            ui.painter().rect_filled(bar, 0.0, fill);
            hairline();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StickyBackdrop {
    /// Active theme configures real GPU backdrop blur on `Topbar`; optional
    /// protective tint veil lifts near-transparent blur-only glass.
    Glass { veil: Option<Color32> },
    /// Active theme has no `Topbar` blur (including transparent `opacity: 0`
    /// topbars); paint an opaque fill so scrolled page content cannot bleed.
    Opaque(Color32),
}

fn native_sticky_backdrop(nt: &crate::native_theme::ResolvedTheme) -> StickyBackdrop {
    let reg = nt.region(crate::native_theme::RegionKind::Topbar);
    if reg.has_glass() {
        let veil = (reg.fill.a() < 120).then(|| {
            let [r, g, b, _] = nt.palette.panel.to_srgba_unmultiplied();
            Color32::from_rgba_unmultiplied(r, g, b, 120 - reg.fill.a())
        });
        StickyBackdrop::Glass { veil }
    } else if reg.has_fill && reg.fill.a() >= OPAQUE {
        let [r, g, b, _] = reg.fill.to_srgba_unmultiplied();
        StickyBackdrop::Opaque(Color32::from_rgb(r, g, b))
    } else if nt.has_canvas_bg() {
        StickyBackdrop::Opaque(nt.palette.panel)
    } else {
        StickyBackdrop::Opaque(nt.palette.window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_sticky_backdrop_blocks_transparent_unblurred_topbar() {
        let mut transparent_topbar = crate::native_theme::ThemeVariant {
            palette: crate::native_theme::PaletteSpec {
                window: Some(Color32::BLACK),
                panel: Some(Color32::from_rgb(0x0F, 0x0F, 0x12)),
                ..Default::default()
            },
            background: crate::native_theme::BackgroundSpec::Solid(Color32::BLACK),
            ..Default::default()
        };
        transparent_topbar.regions.topbar = crate::native_theme::RegionGlassSpec {
            fill: None,
            opacity: 0.0,
            blur_px: 0.0,
            saturate: 1.0,
            brightness: 1.0,
        };
        let resolved = crate::native_theme::resolve_variant(
            "test:transparent-topbar".into(),
            &transparent_topbar,
            true,
            1,
        );
        match native_sticky_backdrop(&resolved) {
            StickyBackdrop::Opaque(c) => assert_eq!(c.a(), 255),
            other => {
                panic!("expected opaque fallback for unblurred transparent topbar, got {other:?}")
            }
        }

        let mut glass_topbar = crate::native_theme::ThemeVariant::default();
        glass_topbar.regions.topbar = crate::native_theme::RegionGlassSpec {
            fill: Some(Color32::from_rgb(0x20, 0x15, 0x32)),
            opacity: 0.54,
            blur_px: 14.0,
            saturate: 1.15,
            brightness: 1.0,
        };
        let glass_resolved = crate::native_theme::resolve_variant(
            "test:glass-topbar".into(),
            &glass_topbar,
            true,
            1,
        );
        assert_eq!(
            native_sticky_backdrop(&glass_resolved),
            StickyBackdrop::Glass { veil: None }
        );
    }

    #[test]
    fn the_bar_is_pinned_once_the_controls_leave_the_page_top() {
        // The controls row ended 2 points above the page's top.
        assert!(pinned(98.0, 100.0));
        // Still on screen, even by a point.
        assert!(!pinned(100.0, 100.0));
        assert!(!pinned(340.0, 100.0));
    }

    #[test]
    fn narrow_bars_give_up_captions_then_share_then_the_title() {
        let wide = fit(1200.0, 6, true, 0.0);
        assert!(wide.labels && wide.share && wide.text);
        let narrower = fit(560.0, 6, true, 0.0);
        assert!(!narrower.labels && narrower.share && narrower.text);
        let narrow = fit(440.0, 6, true, 0.0);
        assert!(!narrow.labels && !narrow.share && narrow.text);
        let tiny = fit(340.0, 6, true, 0.0);
        assert!(!tiny.share && !tiny.text);
        // Every candidate fits the width it was chosen for.
        for width in [320.0, 400.0, 520.0, 700.0, 900.0, 1400.0] {
            let fit = fit(width, 6, true, 0.0);
            let n = 6 - usize::from(!fit.share);
            let left = if fit.text { 220.0 } else { 80.0 };
            assert!(
                fit.button_width * n as f32 + left <= width + 0.5 || fit.button_width <= 44.0,
                "{width}: {fit:?}"
            );
        }
    }
}
