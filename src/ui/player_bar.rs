//! The now-playing bar along the bottom of the window.

use egui::{
    Align, Color32, Frame, Layout, Margin, Rect, Sense, Shape, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::{App, NowPlaying};
use crate::i18n::gettext;
use crate::model::{Action, DragTrack, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};
use crate::util;

use crate::luna::dom::Position;
use crate::luna::dom_anchors::{self, PlayerPart, keys};

use super::quality_pill::PillTone;
use super::widgets::{SliderEvent, styled_railed_slider};
use super::{plugin_dom, plugin_slots};

/// The palette the bar draws its words and icons in. Over the now-playing
/// view they sit on the darkened cover, where TIDAL draws them white in
/// both themes (the view itself is drawn in the dark palette), so the Light
/// palette gives way to the dark one as the view slides up and back as it
/// closes. A dark palette, themed or not, already reads there. A native
/// theme's bar may be of another polarity than its page.
pub(super) fn bar_palette(app: &App, ctx: &egui::Context) -> crate::theme::Palette {
    let over_view = super::now_playing::slide(ctx, super::now_playing::open(app));
    let bar = super::on_region::palette(&app.palette, crate::native_theme::RegionKind::PlayerBar);
    if over_view <= 0.0 {
        return bar;
    }
    let view = super::now_playing::palette(app, ctx);
    if bar.dark == view.dark {
        bar
    } else {
        bar.toward(&view, over_view)
    }
}

/// Over the now-playing view: the colour of the bar's faintest words, what
/// they lie on where it is closest to them, and how much of the view is there.
fn on_view(app: &App, ctx: &egui::Context) -> Option<(Color32, Color32, f32)> {
    // A white cover under the view's scrim.
    const COVER: Color32 = Color32::from_gray(70);
    let over = super::now_playing::slide(ctx, super::now_playing::open(app));
    if over <= 0.0 {
        return None;
    }
    let view = super::now_playing::palette(app, ctx);
    let bar = super::on_region::palette(&app.palette, crate::native_theme::RegionKind::PlayerBar);
    let words = if bar.dark == view.dark { bar } else { view };
    let ground = if view.dark { COVER } else { view.window };
    Some((rest_ink(&words), ground, over))
}

/// The box a theme or a plugin has round `key`, one of the bar's ends.
fn end_box(
    app: &App,
    ctx: &egui::Context,
    key: &str,
) -> Option<std::sync::Arc<plugin_dom::AnchorLook>> {
    let card = plugin_dom::part_card(key)?;
    Some(match on_view(app, ctx) {
        Some((ink, ground, over)) => super::theme_boxes::over_view(card, key, (ink, ground), over),
        None => card,
    })
}

/// [`effective_progress_fill`] on what the bar lies on: a native theme's
/// colour, chosen for its own bar, has to show over the now-playing view.
fn played_fill(app: &App, ctx: &egui::Context, palette: &crate::theme::Palette) -> Option<Color32> {
    use crate::native_theme::boxes::LEAST;
    let own = effective_progress_fill(palette)?;
    match on_view(app, ctx).filter(|_| progress_fill().is_none()) {
        Some((_, ground, over)) => {
            let seen = crate::native_theme::ensure_contrast(own, ground, LEAST);
            Some(crate::motion::blend(own, seen, over))
        }
        None => Some(own),
    }
}

/// The bar's icons at rest (shuffle, repeat, the "…", the utility buttons):
/// TIDAL's `--market-core-text-20-color`, `#ffffff8c`, is see-through, so
/// over the bar's glass it reads lighter than the grey a black page gives.
pub(super) fn rest_ink(palette: &crate::theme::Palette) -> Color32 {
    if palette.tidal_dark() {
        Color32::from_white_alpha(0x8c)
    } else {
        palette.secondary
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let native = plugin_dom::native_shell(crate::native_theme::RegionKind::PlayerBar);
    // TIDAL: #282828 at 75 % over the page, a white 8 % line on top. The
    // bar stays plain; the cover's colours show only behind now playing.
    let fill = if palette.tidal_dark() {
        Color32::from_rgb(30, 30, 30)
    } else if palette.dark && palette.themed && native.is_none() {
        // The same glass over the page a theme colours (Tidalify's grey 18
        // shows as grey 34 in TIDAL, Solo v2's near black as 30).
        plugin_dom::tidal_bar_glass(Color32::TRANSPARENT, palette.window)
    } else {
        palette.panel
    };
    // Over the now-playing view the bar is see-through, as TIDAL's is.
    // TIDAL fades the bar's glass with the view's slide (`opacity .4s
    // var(--player-panel-ease)`).
    let over_view = super::now_playing::slide(ui.ctx(), super::now_playing::open(app));
    let fill = crate::motion::blend(fill, Color32::TRANSPARENT, over_view);
    // Luna plugins may restyle `#footerPlayer` (themes, radiant-lyrics).
    let fill = if native.is_some() {
        fill
    } else {
        plugin_dom::surface(keys::FOOTER, fill)
    };
    // TIDAL's own glass over a theme's look for the bar (Tidal Amoled's
    // black bar is TIDAL's dark grey): the theme's colour over the page
    // here, its pictures and the glass laid in the bar below (Sugarcoat's
    // pink glow lies under the glass).
    let glass = native.is_none() && over_view <= 0.0 && plugin_dom::footer_glass();
    let fill = if glass {
        crate::motion::blend(
            palette.window.to_opaque(),
            fill.to_opaque(),
            f32::from(fill.a()) / 255.0,
        )
    } else {
        fill
    };
    // A floating bar (radiant-lyrics, a theme) is TIDAL's fixed
    // `#footerPlayer` lifted off the window's edges: the page runs on under
    // it and shows round it. TIDAL blurs what lies under a glass bar; that
    // blur is not drawn, so a glass bar over the page is the glass laid over
    // the window's colour, which the page's words do not show through.
    let floating = floating(ui.ctx());
    // Where the theme's backdrop filter is drawn (see `ui::backdrop`), the
    // bar is the filtered page under it with the theme's own fill over it,
    // laid in the bar before its contents; else the stand-in above.
    let backdrop = (native.is_none() && over_view <= 0.0)
        .then(|| plugin_dom::backdrop_fill(keys::FOOTER).or_else(plugin_dom::bar_glass_backdrop))
        .flatten()
        .and_then(|(backdrop, own)| {
            let own = plugin_dom::footer_under_glass(own?, &palette);
            (own.a() < 255).then_some((backdrop, own))
        });
    let native_handles_bg = native
        .as_ref()
        .is_some_and(|nt| nt.region.has_glass() || nt.region.has_fill);
    let fill = if (native_handles_bg && over_view < 1.0) || backdrop.is_some() {
        Color32::TRANSPARENT
    } else if native.is_none() && floating.is_some() && over_view < 1.0 {
        plugin_dom::frosted(keys::FOOTER, fill, palette.window)
    } else {
        fill
    };
    // TIDAL's page (`main`) stops at the open play queue's column, where the
    // document's own fill shows, a theme's base colour (Catppuccin's, lighter
    // than its page): the bar's glass lies over that there.
    let page = if palette.tidal_dark() {
        Color32::BLACK
    } else {
        palette.window
    };
    let column = (native.is_none()
        && app.show_queue_panel
        && over_view <= 0.0
        && backdrop.is_none()
        && floating.is_none()
        && !glass
        && palette.dark
        && plugin_dom::surface(keys::FOOTER, Color32::TRANSPARENT) == Color32::TRANSPARENT)
        .then(|| plugin_dom::queue_column_fill(page))
        .flatten()
        .map(|behind| plugin_dom::tidal_bar_glass(Color32::TRANSPARENT, behind));
    let mut frame = Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(18, 0));
    // Inset, lifted, rounded; its shadow is laid under it apart, outside
    // the card only, as a browser draws a `box-shadow` (egui's frame shadow
    // also lies under the inside, which a see-through bar shows).
    if let Some(f) = &floating {
        frame = frame.outer_margin(f.gaps).corner_radius(f.radius);
    }
    let shadow = floating
        .as_ref()
        .map(|_| ui.painter().add(egui::Shape::Noop));
    let placed = egui::Panel::bottom("player-bar")
        .exact_size(reserved_height(ui.ctx()))
        .resizable(false)
        .show_separator_line(false)
        .frame(frame)
        .show(ui, |ui| {
            crate::theme::apply_local(ui, &bar_palette(app, ui.ctx()));
            let rect = ui.max_rect();
            let now = app.now_playing();
            // The whole bar, margins included, behind everything else, and
            // the room for its parts: a theme moves them with the bar.
            let (behind, rect) = floating
                .is_none()
                .then(|| plugin_dom::footer_box(ui.ctx().content_rect().size()))
                .flatten()
                .map_or((rect.expand2(vec2(18.0, 0.0)), rect), |theirs| {
                    theirs.place(rect, 18.0)
                });
            let backdrop_corners = floating.as_ref().map_or_else(
                || {
                    if native.is_some() {
                        egui::CornerRadius::ZERO
                    } else {
                        plugin_dom::corners(keys::FOOTER).unwrap_or(egui::CornerRadius::ZERO)
                    }
                },
                |f| f.radius,
            );
            if let Some(nt) = &native
                && over_view < 1.0
            {
                if over_view <= 0.0 {
                    crate::native_theme::paint::paint_region(
                        ui,
                        behind,
                        backdrop_corners,
                        crate::native_theme::RegionKind::PlayerBar,
                        &nt.region,
                        crate::native_theme::paint::RegionEdge::Bare,
                    );
                } else if native_handles_bg {
                    ui.painter().rect_filled(
                        behind,
                        backdrop_corners,
                        nt.region.fill.gamma_multiply(1.0 - over_view),
                    );
                }
            } else if let Some((backdrop, own)) = &backdrop {
                super::backdrop::paint(ui.painter(), behind, backdrop_corners, backdrop);
                ui.painter().rect_filled(behind, backdrop_corners, *own);
                if floating.is_none() {
                    paint_shade_on_bar(ui, behind, backdrop_corners);
                }
            }
            if let Some(tint) = crate::native_theme::active().and_then(|nt| nt.progress_tint)
                && let Some(now) = &now
            {
                let played = app
                    .seek_preview
                    .unwrap_or_else(|| now.position_ms as f32 / now.duration_ms.max(1) as f32);
                let mut part = behind;
                part.set_width(behind.width() * played.clamp(0.0, 1.0));
                ui.painter().with_clip_rect(part).rect_filled(
                    behind,
                    backdrop_corners,
                    tint.gamma_multiply(1.0 - over_view),
                );
            }
            if let Some(nt) = &native
                && over_view < 1.0
                && matches!(nt.edge, crate::native_theme::paint::RegionEdge::Line(_))
            {
                nt.edge
                    .faded(1.0 - over_view)
                    .paint(ui.painter(), behind, backdrop_corners);
            }
            if floating.is_none() {
                let pass = ui.ctx().cumulative_pass_nr();
                ui.data_mut(|d| d.insert_temp(docked_bar_id(), (pass, behind)));
            }
            if let Some(over_body) = column {
                let left = super::queue::wrapper_left(ui.ctx().content_rect());
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(left.max(behind.left()), behind.top()), behind.max),
                    0.0,
                    over_body,
                );
            }
            // The bar itself, away from its buttons, links and sliders,
            // slides the now-playing view up and closes it again, as TIDAL's
            // does. The controls drawn after it take their own clicks.
            let bar = ui.interact(behind, ui.id().with("player-bar-view"), Sense::click());
            super::cursor::keep_arrow(ui.ctx(), bar.id);
            // `#footerPlayer.click()` from a plugin is a click on the bar
            // (OneClickLyrics opens now playing so).
            if (bar.clicked() || plugin_dom::take_click(keys::FOOTER)) && now.is_some() {
                app.actions.push(Action::ToggleNowPlaying);
            }
            if plugin_dom::on() {
                if backdrop.is_some() || native.as_ref().is_some_and(|nt| nt.filtered) {
                    plugin_dom::paint_layers_over_backdrop(
                        ui,
                        keys::FOOTER,
                        behind,
                        Some(backdrop_corners),
                    );
                } else if glass {
                    plugin_dom::paint_host_layers_under_glass(
                        ui,
                        keys::FOOTER,
                        behind,
                        plugin_dom::bar_glass(&palette),
                    );
                } else if over_view < 1.0 {
                    plugin_dom::paint_host_layers(ui, keys::FOOTER, behind);
                }
                note_player_bar(app, behind, now.as_ref(), over_view > 0.0);
                // Elements plugins append to the bar itself, placed in it
                // (the audiovisualiser's bars fill it, `position: absolute`).
                if over_view < 1.0 {
                    plugin_slots::positioned_in(ui, keys::FOOTER);
                }
                plugin_dom::host_clicks(ui, keys::FOOTER, &bar);
                if let Some(opacity) = plugin_dom::opacity(keys::FOOTER) {
                    ui.multiply_opacity(opacity);
                }
            }
            let themed_top_border = plugin_dom::on() && plugin_dom::has_top_border(keys::FOOTER);
            if let Some(nt) = &native {
                if over_view < 1.0
                    && floating.is_none()
                    && !themed_top_border
                    && nt.edge == crate::native_theme::paint::RegionEdge::Unsaid
                {
                    let color = if palette.tidal_dark() {
                        Color32::from_rgb(20, 20, 20)
                    } else {
                        palette.outline
                    };
                    ui.painter().hline(
                        behind.x_range(),
                        rect.top() + 0.5,
                        egui::Stroke::new(1.0, color.gamma_multiply(1.0 - over_view)),
                    );
                }
            } else if over_view < 1.0 && floating.is_none() && !themed_top_border {
                ui.painter().hline(
                    behind.x_range(),
                    rect.top() + 0.5,
                    egui::Stroke::new(
                        1.0,
                        if palette.tidal_dark() {
                            // TIDAL 2.49.0's `0 -1px 0 0 rgba(255,255,255,0.08)` over #000000.
                            Color32::from_rgb(20, 20, 20)
                        } else {
                            palette.outline
                        }
                        .gamma_multiply(1.0 - over_view),
                    ),
                );
            }
            let width = rect.width();
            // Luna plugins add to both sides (up-next, total-play-time, mode
            // buttons): the sides grow, evenly so the transport stays
            // centred, to what they took last frame, down to a 320-point
            // centre.
            let need_id = egui::Id::new("player-bar-plugin-sides");
            let need: f32 = if plugin_dom::on() {
                ui.data(|d| d.get_temp(need_id)).unwrap_or(0.0)
            } else {
                0.0
            };
            let rules = BarRules::at(ui.ctx().content_rect().width());
            let side = sides(width, need, rules.column_gap);
            let cy = rect.center().y;
            let left = Rect::from_min_max(rect.min, pos2(rect.left() + side, rect.bottom()));
            let center = Rect::from_min_max(
                pos2(rect.left() + side + rules.column_gap, rect.top()),
                pos2(rect.right() - side - rules.column_gap, rect.bottom()),
            );

            // egui's cross-axis centring is unreliable across nested layouts of
            // mixed heights, so each region is placed in an explicit band that
            // is sized to its content and centred on the bar's midline.
            // The sides' content must stay clear of the transport buttons:
            // it may use what the centre has beyond them.
            let slack = slack(center.width()) + rules.column_gap;
            // The track info ends before the seek row's start time: what
            // plugins add at its end (up-next's pill) takes room from the
            // title, as TIDAL's flex row does, and is left out whole when
            // it still does not fit.
            let tail_limit = seek_start(center) - TAIL_GAP;
            // A part of the bar a plugin hid draws nothing and takes no
            // input; the others keep their places, as TIDAL's grid does.
            let left_reach = match plugin_dom::shown(keys::TRACK_INFO) {
                plugin_dom::Shown::Drawn => {
                    now_playing_block(app, ui, left, rules, slack, tail_limit, now.as_ref())
                }
                plugin_dom::Shown::Invisible => {
                    ui.scope(|ui| {
                        ui.set_invisible();
                        now_playing_block(app, ui, left, rules, slack, tail_limit, now.as_ref())
                    })
                    .inner
                }
                plugin_dom::Shown::Gone => left.left(),
            };

            transport(app, ui, now.as_ref(), center, behind, rules);

            let right_band =
                Rect::from_min_size(pos2(rect.right() - side, cy - 20.0), vec2(side, 40.0));
            let mut right_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(right_band)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let right_width = match plugin_dom::shown(keys::UTILITY) {
                plugin_dom::Shown::Gone => 0.0,
                shown => {
                    if shown == plugin_dom::Shown::Invisible {
                        right_ui.set_invisible();
                    }
                    extras(app, &mut right_ui, now.as_ref(), side + slack, rules)
                }
            };
            if plugin_dom::on() {
                // What the sides would take with nothing left out, so that
                // what does not fit never shrinks the room asked for.
                let wanted = (left_reach - rect.left()).max(right_width) + 16.0;
                // Content positions do not depend on the side's width, so
                // this settles after one frame.
                if (wanted - need).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(need_id, wanted));
                    ui.ctx().request_repaint();
                }
            }
            plugin_dom::player_part(PlayerPart::TrackInfo, left);
            plugin_dom::player_part(PlayerPart::Controls, center);
            plugin_dom::player_part(PlayerPart::Utility, right_ui.min_rect());
        });
    if let (Some(slot), Some(f)) = (shadow, &floating) {
        ui.painter().set(
            slot,
            plugin_dom::outer_shadow_shape(placed.response.rect - f.gaps, f.radius, f.shadow),
        );
    }
}

/// The floating bar a theme the user applied asks for.
fn floating(ctx: &egui::Context) -> Option<crate::ui::theme_layout::Floating> {
    if let Some(nt) = crate::native_theme::active() {
        return plugin_dom::native_bar_card(ctx, nt.player_bar_floating());
    }
    plugin_dom::theme_layout(ctx).and_then(|l| l.player_bar)
}

/// Whether the page runs on under the bar to the window's bottom: the bar
/// floats (see [`show`]).
pub fn page_runs_under(ctx: &egui::Context) -> bool {
    floating(ctx).is_some()
}

/// Whether a see-through bar filters what lies under it, by a theme's
/// `backdrop-filter` on the bar or by TIDAL's bar glass with its colour
/// cleared ([`plugin_dom::bar_glass_backdrop`]): TIDAL's page and sidebar run
/// on under its fixed bar, so this bar needs them there (Tidal Light's
/// blurred through its bar, the end of TidalCustomTheme's page gradient
/// through its own).
pub fn glass_filters_page(palette: &crate::theme::Palette) -> bool {
    if let Some(nt) = plugin_dom::native_shell(crate::native_theme::RegionKind::PlayerBar) {
        return nt.region.has_glass();
    }
    plugin_dom::backdrop_fill(keys::FOOTER)
        .or_else(plugin_dom::bar_glass_backdrop)
        .and_then(|(_, own)| own)
        .is_some_and(|own| plugin_dom::footer_under_glass(own, palette).a() < 255)
}

/// Keeps the bar's room at the bottom of `ui` for the panels beside the
/// page, which end above it, while the bar itself is drawn over the page
/// later ([`show_over_page`]).
pub fn keep_room(ui: &mut egui::Ui) {
    egui::Panel::bottom("player-bar-room")
        .exact_size(reserved_height(ui.ctx()))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |_| {});
}

/// The bar over the page that runs on under it, at the bottom of `window`.
pub fn show_over_page(app: &mut App, ui: &mut egui::Ui, window: Rect) {
    let strip = Rect::from_min_max(
        pos2(window.left(), window.bottom() - reserved_height(ui.ctx())),
        window.max,
    );
    if floating(ui.ctx()).is_none() {
        super::sidebar::run_on_under(ui, &app.palette, strip);
    }
    let mut bar = ui.new_child(UiBuilder::new().max_rect(strip));
    show(app, &mut bar);
}

/// TIDAL's shade over what lies above the bar (`._player_8c80ae6::before`:
/// `inset: -80px -12px -12px`, `linear-gradient(rgba(0, 0, 0, 0),
/// rgba(0, 0, 0, .15))`), painted over the page, the sidebar and the
/// docked play queue down to the bar's top in `window`, as it lies over
/// them in TIDAL; the bar's own fill lies over the rest. Faded out with
/// the now-playing view up (`.nowPlayingVisible::before { opacity: 0 }`).
pub fn paint_shade(ui: &egui::Ui, window: Rect, view: f32) {
    if crate::native_theme::is_active() || view >= 1.0 || !plugin_dom::footer_shade() {
        return;
    }
    let top_gap = floating(ui.ctx()).map_or(0.0, |f| f32::from(f.gaps.top));
    let bar_top = window.bottom() - reserved_height(ui.ctx()) + top_gap;
    let from = bar_top - SHADE_ABOVE;
    let height = floating(ui.ctx()).map_or(theme::PLAYER_BAR_HEIGHT, |f| {
        f.height_or(theme::PLAYER_BAR_HEIGHT)
    });
    let to = bar_top + height + SHADE_BELOW;
    // The gradient's alpha at the bar's top.
    let at_bar = SHADE_ALPHA * SHADE_ABOVE / (to - from);
    let fade = 1.0 - view.max(0.0);
    let rect = Rect::from_min_max(pos2(window.left(), from), pos2(window.right(), bar_top));
    let clear = Color32::TRANSPARENT;
    let dark = Color32::from_black_alpha((255.0 * at_bar * fade).round() as u8);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), clear);
    mesh.colored_vertex(rect.right_top(), clear);
    mesh.colored_vertex(rect.right_bottom(), dark);
    mesh.colored_vertex(rect.left_bottom(), dark);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn docked_bar_id() -> egui::Id {
    egui::Id::new("player-bar-docked-box")
}

/// A theme's outer `box-shadow` on TIDAL's docked bar (`#footerPlayer`, fixed
/// over the page), painted over the page above it once the page is drawn:
/// the astronaut ice cream themes' `0 0 22px 5px` light glow above the bar.
/// The bar was drawn before the page here, so its shadow lay under the
/// page. A floating bar lays its own (see [`show`]). Faded out with the
/// now-playing view up.
pub fn paint_docked_shadow(ui: &egui::Ui, view: f32) {
    if view >= 1.0 || !plugin_dom::on() || floating(ui.ctx()).is_some() {
        return;
    }
    let pass = ui.ctx().cumulative_pass_nr();
    let Some(bar) = ui
        .data(|d| d.get_temp::<(u64, Rect)>(docked_bar_id()))
        .filter(|(drawn, _)| *drawn == pass)
        .map(|(_, r)| r)
    else {
        return;
    };
    let Some(look) = plugin_dom::anchor_look(keys::FOOTER) else {
        return;
    };
    let Some(mut shadow) = look.shadow else {
        return;
    };
    shadow.color = shadow.color.gamma_multiply(1.0 - view.max(0.0));
    let corners = look.corners.unwrap_or(egui::CornerRadius::ZERO);
    // Above the bar only: the bar, drawn already, keeps its own edge.
    let clip = ui.clip_rect();
    let above = Rect::from_min_max(clip.min, pos2(clip.right(), bar.top().min(clip.bottom())));
    ui.painter()
        .with_clip_rect(above)
        .add(plugin_dom::outer_shadow_shape(bar, corners, shadow));
}

/// The rest of that shade, over a see-through bar's own fill: `::before` lies
/// in the bar's box, over its background, where no TIDAL glass covers it
/// (TidalCustomTheme's bar darkens to its foot as the gradient goes on).
fn paint_shade_on_bar(ui: &egui::Ui, bar: Rect, corners: egui::CornerRadius) {
    if !plugin_dom::footer_shade() {
        return;
    }
    let span = SHADE_ABOVE + bar.height() + SHADE_BELOW;
    let alpha = |at: f32| (255.0 * SHADE_ALPHA * at / span).round() as u8;
    let top = Color32::from_black_alpha(alpha(SHADE_ABOVE));
    let bottom = Color32::from_black_alpha(alpha(SHADE_ABOVE + bar.height()));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(bar.left_top(), top);
    mesh.colored_vertex(bar.right_top(), top);
    mesh.colored_vertex(bar.right_bottom(), bottom);
    mesh.colored_vertex(bar.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    if corners != egui::CornerRadius::ZERO {
        mesh = plugin_dom::clip_mesh_rounded(&mesh, bar, corners);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// How far TIDAL's shade reaches above the bar and below it.
const SHADE_ABOVE: f32 = 80.0;
const SHADE_BELOW: f32 = 12.0;
/// The shade's alpha at its foot.
const SHADE_ALPHA: f32 = 0.15;

/// The height the bar takes from the bottom of the window: its own, plus
/// the gaps of a floating bar a theme sets.
pub fn reserved_height(ctx: &egui::Context) -> f32 {
    floating(ctx).map_or(theme::PLAYER_BAR_HEIGHT, |f| {
        f.height_or(theme::PLAYER_BAR_HEIGHT) + f.vertical()
    })
}

/// How wide the words beside the heart are: the title, the second line, or
/// what plugins put after the title or in place of the artists, whichever is
/// widest, within the room.
fn words_width(title: f32, subtitle: f32, plugin_line: f32, room: f32) -> f32 {
    title.max(subtitle).max(plugin_line).min(room)
}

/// A plugin hid every artist link of the line (AltPlay hides them and
/// writes its own text beside), so none of them is drawn.
/// The colour of the bar's title: the theme's, as TIDAL draws it, where
/// the theme's card round the words (`._trackContent_`) is drawn under
/// them, since the theme coloured them for that card (Sugarcoat's light
/// words on its dark glass). With no card drawn the theme's colour stays
/// only where it reads over the bar (`bar`, laid over `window`): a theme
/// may colour the words for a box Tidalfast does not paint. Else `native`.
fn title_color(
    themed: Option<Color32>,
    card_drawn: bool,
    bar: impl FnOnce() -> Color32,
    window: Color32,
    native: Color32,
) -> Color32 {
    themed
        .and_then(|c| {
            if card_drawn {
                Some(c)
            } else {
                plugin_dom::readable_text(c, bar(), window)
            }
        })
        .unwrap_or(native)
}

fn artists_hidden(artists: &[crate::api::models::ArtistRef]) -> bool {
    !artists.is_empty()
        && (0..artists.len()).all(|i| plugin_dom::hidden(&format!("{}:{i}", keys::ARTIST)))
}

/// What TIDAL's sheet changes in the bar by the window's width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BarRules {
    /// `._player_ { gap }`, between the grid's three columns.
    column_gap: f32,
    /// `._playbackControls_ { gap }`: shuffle and repeat to the skip buttons.
    controls_gap: f32,
    /// `._utilityButtons_ { gap }`.
    utility_gap: f32,
    /// `._trackContent_ { gap }`: the words to the heart.
    words_gap: f32,
    /// `._qualityBadgeContainer_` is shown.
    badge: bool,
    /// `._actions_ ._blockButton_, ._contextMenuButton_` are shown.
    track_menu: bool,
    /// `._artworkContainer_` is shown.
    cover: bool,
}

impl BarRules {
    /// The rules of a window `width` wide: TIDAL's `@media (width <= 992px)`
    /// and `(width <= 768px)`. Its `(width <= 576px)` bar, a phone's, is
    /// below the window's own least width (`window::MAIN_MIN_SIZE`).
    fn at(width: f32) -> Self {
        let narrow = width <= 992.0;
        Self {
            column_gap: if narrow { 16.0 } else { 32.0 },
            controls_gap: if narrow { 8.0 } else { 12.0 },
            utility_gap: if narrow { 4.0 } else { 8.0 },
            words_gap: if narrow { 8.0 } else { 24.0 },
            badge: !narrow,
            track_menu: !narrow,
            cover: width > 768.0,
        }
    }
}

/// The width of each side of a bar `width` wide, inside its padding:
/// TIDAL's `grid-template-columns: 1fr 1.5fr 1fr` with `gap` between them,
/// or what plugins `need` up to leaving the centre [`centre_least`].
fn sides(width: f32, need: f32, gap: f32) -> f32 {
    let side = (width - 2.0 * gap) / 3.5;
    side.max(need.min((width - centre_least(width)) / 2.0 - gap))
}

/// The least the centre keeps when plugins widen the sides: the seek bar
/// is TIDAL's 704 points (with the times beside it 816 for the centre) once
/// the window has room, about 37 % of it, and plugin items leave by
/// priority before they take that from it. Down at 320 in a narrow bar.
fn centre_least(width: f32) -> f32 {
    (width * 0.42).clamp(320.0, 816.0)
}

/// Half of the transport's buttons (216 wide) and a gap beside them: the
/// side content stops this far from the middle of the bar.
const CONTROLS_REACH: f32 = 108.0 + 12.0;

/// How far past its side a side's content may go: the centre's room beyond
/// the transport's buttons. The seek bar's row lies below the sides' row.
fn slack(center_width: f32) -> f32 {
    (center_width / 2.0 - CONTROLS_REACH).max(0.0)
}

/// What the bar's right side holds that may be left out when it does not
/// fit, in the order they stay (a lower rank stays longer): the quality
/// pill, TIDAL's own element, outlasts everything a plugin adds; then
/// plugin buttons; then the tags by the pill; the plugins' text (`UTILITY`'s
/// and what is put before the queue button) goes first.
const RIGHT_ITEMS: usize = 13;
const PILL: usize = 1;
const QUALITY_APPENDED: usize = 2;
const QUALITY_PREPENDED: usize = 3;
const RIGHT_RANK: [u8; RIGHT_ITEMS] = [3, 0, 2, 2, 1, 1, 1, 1, 1, 1, 1, 3, 3];
const RIGHT_ORDER: [usize; RIGHT_ITEMS] = {
    let mut order = [0usize; RIGHT_ITEMS];
    let mut i = 0;
    while i < RIGHT_ITEMS {
        order[i] = i;
        i += 1;
    }
    let mut a = 1;
    while a < RIGHT_ITEMS {
        let key = order[a];
        let mut b = a;
        while b > 0
            && (RIGHT_RANK[order[b - 1]] > RIGHT_RANK[key]
                || (RIGHT_RANK[order[b - 1]] == RIGHT_RANK[key] && order[b - 1] > key))
        {
            order[b] = order[b - 1];
            b -= 1;
        }
        order[b] = key;
        a += 1;
    }
    order
};

/// What the right side measured last frame: the room its native buttons
/// take and each optional item's width (-1: not seen yet, 0: nothing).
#[derive(Clone, Copy, PartialEq)]
struct RightFit {
    natives: f32,
    widths: [f32; RIGHT_ITEMS],
}

impl Default for RightFit {
    fn default() -> Self {
        let mut widths = [-1.0; RIGHT_ITEMS];
        // The native quality pill has a known minimum width (MIN_WIDTH + 6 + spacing),
        // so when the bar is clearly wide enough we can place it on frame 0 instead
        // of hiding it for one frame and triggering a rect-only tree update.
        widths[PILL] = super::quality_pill::MIN_WIDTH + 16.0;
        Self {
            natives: 160.0,
            widths,
        }
    }
}

impl RightFit {
    /// Which optional items are drawn in `budget`: those that fit together
    /// with the native buttons, in order of rank, stopping at the first
    /// that does not (a lower-priority item never stays where a
    /// higher-priority one was dropped). One not measured yet is laid out
    /// aside for a frame first, never drawn where it does not belong.
    fn shown(&self, budget: f32) -> [bool; RIGHT_ITEMS] {
        let mut shown = [true; RIGHT_ITEMS];
        let mut used = self.natives;
        let mut fits = true;
        for i in RIGHT_ORDER {
            let width = self.widths[i];
            if width < 0.0 {
                shown[i] = false;
            } else if width > 0.0 {
                if fits && used + width <= budget + 0.5 {
                    used += width;
                } else {
                    fits = false;
                    shown[i] = false;
                }
            }
        }
        shown
    }

    /// Whether `other` differs by enough to be drawn again.
    fn moved(&self, other: &Self) -> bool {
        (self.natives - other.natives).abs() > 0.5
            || self
                .widths
                .iter()
                .zip(&other.widths)
                .any(|(a, b)| (a - b).abs() > 0.5)
    }
}

/// One frame of the right side's items.
struct RightRun {
    shown: [bool; RIGHT_ITEMS],
    widths: [f32; RIGHT_ITEMS],
    drawn: f32,
}

impl RightRun {
    /// Luna elements at `key`/`position` as item `i`.
    fn slot(&mut self, ui: &mut egui::Ui, i: usize, key: &str, position: Position) {
        let width = plugin_slots::inline_fit(ui, key, position, self.shown[i]);
        self.widths[i] = width;
        if self.shown[i] {
            self.drawn += width;
        }
    }
}

/// What the player bar shows, for Luna's `#footerPlayer`.
fn note_player_bar(app: &App, rect: Rect, now: Option<&NowPlaying>, view_open: bool) {
    plugin_dom::note(|f| {
        let mut bar = dom_anchors::PlayerBar {
            rect: plugin_dom::rect(rect),
            now_playing_visible: view_open,
            queue_open: app.show_queue_panel || matches!(app.page(), Page::Queue),
            repeat: "off".into(),
            volume: f32::from(crate::app::volume_to_percent(app.local.volume)) / 100.0,
            ..Default::default()
        };
        if let Some(now) = now {
            bar.track_id = now
                .id
                .clone()
                .or_else(|| Some(plugin_dom::uri_id(&now.uri)));
            bar.title = now.title.clone();
            bar.artists = plugin_dom::artist_links(&now.artists);
            bar.cover_url = now.art_small.clone().or_else(|| now.art_url.clone());
            bar.favorite = app.is_saved(&now.uri).unwrap_or(false);
            bar.playing = now.playing;
            bar.shuffle = now.shuffle;
            bar.repeat = match now.repeat {
                RepeatMode::Off => "off",
                RepeatMode::Context => "all",
                RepeatMode::Track => "one",
            }
            .into();
            // Whole seconds, all the anchors show: a frame noted again
            // within the same second is then the frame before, and no
            // tree is built to find that out.
            bar.position = (now.position_ms / 1000) as f32;
            bar.duration = now.duration_ms as f32 / 1000.0;
            bar.volume = f32::from(now.volume_percent) / 100.0;
            bar.muted = now.volume_percent == 0;
            // The badge's quality until a stream here says, for every
            // song (one on another device too).
            bar.expected_quality = Some(app.badge_quality(now).api_name().to_string());
        }
        bar.playing_from = app.playing_from().map(|from| {
            (
                from.name.clone(),
                from.page.as_ref().map(plugin_dom::tidal_path),
            )
        });
        f.player = Some(bar);
    });
}

/// Where the bar's words start without its cover (over the now-playing
/// view): TIDAL desktop's 40 from the window's edge.
const NOW_PLAYING_TEXT_INSET: f32 = 24.0;

/// [`NOW_PLAYING_TEXT_INSET`], or 10 points less where a plugin sets
/// `display: flex` on TIDAL's `track-info`: in TIDAL the words then start
/// 30 from the window's edge instead of 40 while the cover is left out
/// (tidal-genres' layout override, seen in reference captures).
fn now_playing_text_inset() -> f32 {
    let flex = plugin_dom::display(keys::TRACK_INFO).is_some_and(|d| d.contains("flex"));
    if flex {
        NOW_PLAYING_TEXT_INSET - 10.0
    } else {
        NOW_PLAYING_TEXT_INSET
    }
}

/// The track info on the bar's left; returns how far right plugin elements
/// in it reached (the region's left edge when there are none). Plugin
/// elements that do not fit in the region, and `slack` beyond it, are left
/// out whole.
fn now_playing_block(
    app: &mut App,
    ui: &mut egui::Ui,
    region: Rect,
    rules: BarRules,
    slack: f32,
    tail_limit: f32,
    now: Option<&NowPlaying>,
) -> f32 {
    let palette = bar_palette(app, ui.ctx());
    let mut reach = region.left();
    // How far right the title line and the artist line (with what plugins put in or after them) reach.
    let mut line_end = region.left();
    let cy = region.center().y;
    let cover_rect = Rect::from_min_size(pos2(region.left(), cy - 26.0), Vec2::splat(52.0));

    let Some(now) = now else {
        let text_left = if rules.cover {
            super::widgets::paint_cover(ui, &palette, None, cover_rect, 6.0, Icon::Music, None);
            cover_rect.right() + 12.0
        } else {
            region.left()
        };
        let text_rect = Rect::from_min_size(
            pos2(text_left, cy - 17.0),
            vec2((region.right() - text_left - 8.0).max(40.0), 34.0),
        );
        let mut text_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        text_ui.spacing_mut().item_spacing.y = 2.0;
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Nothing playing"),
            theme::medium(14.0),
            palette.secondary,
        );
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Pick a track, album, or playlist"),
            theme::regular(12.0),
            palette.dim,
        );
        return reach;
    };

    // A plugin that plays its own item (AltPlay's Jellyfin song) puts that
    // item's picture on the cover element: shown in place of TIDAL's.
    let plugin_cover = plugin_dom::picture(|| keys::COVER_IMG)
        .filter(|src| Some(src.as_str()) != now.art_small.as_deref())
        .filter(|src| Some(src.as_str()) != now.art_url.as_deref());
    // TIDAL: while the now-playing view shows the cover large, the bar
    // leaves it out and its words move to the left.
    let cover_shown = !app.now_playing_view && rules.cover;
    if cover_shown {
        super::widgets::playing_cover(
            ui,
            &palette,
            app.backend.art(),
            "player-bar",
            plugin_cover
                .as_deref()
                .or_else(|| app.small_art(now, cover_rect.width())),
            cover_rect,
            3.0,
            plugin_dom::playing_cover_style(0).as_ref(),
        );
    }
    let song = app.now_playing_item();
    let drag_sense = if song.is_some() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let cover_response = cover_shown.then(|| {
        ui.interact(cover_rect, egui::Id::new("now-playing-cover"), drag_sense)
            .on_hover_cursor(if song.is_some() {
                egui::CursorIcon::Grab
            } else {
                egui::CursorIcon::Default
            })
    });
    // Hovering the cover offers to dock the art large at the sidebar's
    // bottom, the way TIDAL expands it. (#92)
    let art_available = now.art_url.is_some() || now.art_small.is_some();
    let expand_rect = Rect::from_center_size(
        pos2(cover_rect.right() - 10.0, cover_rect.top() + 10.0),
        Vec2::splat(18.0),
    );
    let offer_expand =
        cover_shown && art_available && !app.settings.art_expanded && app.settings.sidebar_visible;
    let over_expand = offer_expand && ui.rect_contains_pointer(expand_rect);
    // A cover left out is not under the pointer for plugins either.
    if let Some(cover_response) = &cover_response {
        plugin_dom::player_part(PlayerPart::Cover, cover_rect);
        plugin_dom::host_clicks(ui, keys::COVER, cover_response);
    }
    // CatJam and the like append their element to the cover's figure,
    // which TIDAL does not clip. The picture is a block in that figure, so
    // an appended element flows in under it, from the cover's bottom left;
    // CatJam's `top: -52px` lifts its cat back over the cover, as in TIDAL.
    // While the now-playing view leaves the cover out, what is in it goes
    // with it: the cat stayed over the words that moved to its place.
    if cover_shown {
        plugin_slots::at_unclipped(
            ui,
            keys::COVER,
            Position::Append,
            cover_rect.left_bottom(),
            egui::Align2::LEFT_TOP,
        );
    }
    // TIDAL: the cover opens the now-playing view, or closes it.
    if cover_response.as_ref().is_some_and(|r| r.clicked()) && !over_expand {
        app.actions.push(Action::ToggleNowPlaying);
    }
    if offer_expand && (cover_response.as_ref().is_some_and(|r| r.hovered()) || over_expand) {
        let expand = ui.interact(
            expand_rect,
            egui::Id::new("now-playing-art-expand"),
            Sense::click(),
        );
        ui.painter()
            .circle_filled(expand_rect.center(), 9.0, palette.panel.gamma_multiply(0.9));
        Icon::ChevronUp.image(palette.text, 12.0).paint_at(
            ui,
            Rect::from_center_size(expand_rect.center(), Vec2::splat(12.0)),
        );
        if expand.clicked() {
            app.settings.art_expanded = true;
            app.actions.push(Action::SettingsChanged);
        }
    }
    // TIDAL: a song of a mix or radio has "Don't play this" between the
    // heart and the "…".
    let block = app.can_block_playing_track();
    let block = block && rules.track_menu;
    let more_shift = match (rules.track_menu, block) {
        (false, _) => 0.0,
        (true, false) => 28.0,
        (true, true) => 56.0,
    };
    // TIDAL: the heart stands `._trackContent_`'s gap past the words, the
    // 24-point heart and "…" 4 apart.
    let heart_width = rules.words_gap + 24.0 + more_shift;
    // Room for plugin elements: after the "…" up to the transport, and
    // for those on the title's and artist's lines up to where the heart
    // can stand (it never stands past the region's end).
    let reachable = x_range(region.left(), region.right() + slack);
    let line_room = x_range(
        region.left(),
        region.right() - rules.words_gap - 12.0 - more_shift,
    );
    let text_left = if cover_shown {
        cover_rect.right() + 16.0
    } else if rules.cover {
        region.left() + now_playing_text_inset()
    } else {
        // Left out at this width: the words stand where it stood, and
        // TIDAL's `transform: none !important` holds them there.
        region.left()
    };
    // A theme's card round the words, the heart and the "…"
    // (`._trackContent_`): TIDAL's flex row puts the card where the words
    // were, and its padding and border move them in (Sugarcoat's words sit
    // 14 points further right than with no theme).
    let card = end_box(app, ui.ctx(), keys::TRACK_CONTENT);
    let card_inset = card
        .as_deref()
        .map_or([0.0; 4], |c| plugin_dom::card_inset(keys::TRACK_CONTENT, c));
    let text_left = text_left + card_inset[3];
    // Plugin elements after the "…": the words give way to them, down to
    // a readable minimum. Those on the heart's row (star ratings, a genre chip)
    // need only clear the transport, as the seek row lies below them; a card
    // at the track info's end (up-next's) is as tall as the bar and must end
    // before the seek row's start time. Each in turn takes room from the
    // words down to LEAST_WORDS; one that does not fit even then is left out
    // whole and takes none.
    let words_cap = {
        let width = |key, position| plugin_slots::slot_width(ui.ctx(), key, position);
        let row_limit = region.right() + slack;
        let mut taken = 0.0;
        let mut cap: Option<f32> = None;
        for (item, limit) in [
            (
                width(keys::ACTIONS, Position::Append).map(|w| w + 8.0),
                row_limit,
            ),
            (
                width(keys::TRACK_CONTENT, Position::Append).map(|w| w + 8.0),
                row_limit,
            ),
            (width(keys::TRACK_INFO, Position::Append), tail_limit),
        ] {
            let Some(w) = item else { continue };
            let after_words = rules.words_gap + 24.0 + 12.0 + more_shift;
            if let Some(room) = words_fit(limit, text_left, after_words, taken + w) {
                taken += w;
                cap = Some(cap.map_or(room, |c: f32| c.min(room)));
            }
        }
        cap
    };
    let text_width = (region.right() - text_left - heart_width).max(40.0);
    let text_width = words_cap.map_or(text_width, |cap| text_width.min(cap));
    // TIDAL's third line: where the playing thing comes from.
    let source = app.playing_from();
    // The words' box is TIDAL 2.46.0's `_titleArtistStack_`, centred in the
    // bar: the title's line box 22, the artists' 20 and the source's 2 + 18,
    // 1 apart (64; 43 without a source). When plugins inject elements above
    // the title, below the artist row, or at the stack's end, the stack
    // expands cleanly up to the bar's height so those rows remain visible.
    let base_stack = if source.is_some() {
        TRACK_STACK
    } else {
        TRACK_STACK_NO_SOURCE
    };
    let bar_overlay = plugin_dom::has_injected()
        .then(plugin_dom::overlay)
        .flatten();
    let slot_h = |key, pos| {
        bar_overlay
            .as_deref()
            .and_then(|o| plugin_slots::slot_size_in(ui.ctx(), o, key, pos))
            .map(|v| v.y)
            .unwrap_or(0.0)
    };
    let above_h = if bar_overlay.is_some() {
        slot_h(keys::TITLE_STACK, Position::Prepend).max(slot_h(keys::TITLE, Position::Before))
    } else {
        0.0
    };
    let above_step = if above_h > 0.5 {
        above_h + LINE_GAP
    } else {
        0.0
    };
    let artist_row_block = bar_overlay
        .as_deref()
        .is_some_and(|o| plugin_slots::slot_is_block_in(o, keys::ARTIST_ROW, Position::Append));
    let below_artist_h1 = if artist_row_block {
        slot_h(keys::ARTIST_ROW, Position::Append)
    } else {
        0.0
    };
    let below_artist_h2 = if bar_overlay.is_some() {
        slot_h(keys::ARTIST_ROW, Position::After)
    } else {
        0.0
    };
    let below_artist_step = (if below_artist_h1 > 0.5 {
        below_artist_h1 + LINE_GAP
    } else {
        0.0
    }) + (if below_artist_h2 > 0.5 {
        below_artist_h2 + LINE_GAP
    } else {
        0.0
    });
    let stack_end_h = if bar_overlay.is_some() {
        slot_h(keys::TITLE_STACK, Position::Append)
    } else {
        0.0
    };
    let stack_end_step = if stack_end_h > 0.5 {
        stack_end_h + LINE_GAP
    } else {
        0.0
    };
    let stack = (base_stack + above_step + below_artist_step + stack_end_step)
        .min(region.height().max(base_stack));
    let text_rect = Rect::from_min_size(pos2(text_left, cy - stack / 2.0), vec2(text_width, stack));
    let info_response = ui.interact(text_rect, egui::Id::new("now-playing-info"), drag_sense);
    // The space around the title and artists is the bar's own: it opens
    // the now-playing view too. The links over it take their own clicks.
    if info_response.clicked() {
        app.actions.push(Action::ToggleNowPlaying);
    }
    // A theme's card behind the title and artists (`._trackContent_`):
    // its place is kept under the words and filled once they are laid out.
    let card = card.map(|c| (c, ui.painter().add(Shape::Noop)));
    let mut text_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text_ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
    // Each line is laid in its own line box, as TIDAL's are, not one glyph
    // row after the other.
    text_ui.spacing_mut().item_spacing.y = 0.0;
    let row = |font: egui::FontId| text_ui.fonts_mut(|f| f.row_height(&font));
    let (title_row, small_row) = (row(theme::semibold(14.0)), row(theme::regular(12.0)));
    let stack_top = text_rect.top();
    if plugin_dom::on() {
        let mut ax = text_left;
        for (key, position) in [
            (keys::TITLE_STACK, Position::Prepend),
            (keys::TITLE, Position::Before),
        ] {
            if let Some(r) = plugin_slots::at_within(
                ui,
                key,
                position,
                egui::pos2(ax, stack_top),
                egui::Align2::LEFT_TOP,
                line_room,
            ) {
                ax = r.right() + 6.0;
                reach = reach.max(r.right());
                line_end = line_end.max(r.right());
            }
        }
    }
    let title_top = stack_top + above_step;
    advance_to(&mut text_ui, title_top);
    line_at(&mut text_ui, title_top + TITLE_LINE.1, title_row);
    // Luna plugins may rewrite the title (translators) or hide it.
    // A title a plugin gave the song in a TIDAL answer comes first.
    let shown = now
        .id
        .as_deref()
        .and_then(|id| app.plugins.retitles.get(id))
        .cloned()
        .unwrap_or_else(|| now.title.clone());
    let title_text = match plugin_dom::text(keys::TITLE_SPAN, &shown) {
        text @ std::borrow::Cow::Owned(_) => text,
        _ => plugin_dom::text(keys::TITLE_LINK, &shown),
    };
    let title_look_color = plugin_dom::color(keys::TITLE_SPAN)
        .or_else(|| plugin_dom::color(keys::TITLE_LINK))
        .or_else(|| {
            plugin_dom::on().then(|| {
                plugin_dom::anchor_look(keys::TITLE_SPAN)
                    .and_then(|l| l.words())
                    .or_else(|| plugin_dom::anchor_look(keys::TITLE_LINK).and_then(|l| l.words()))
            })?
        });
    let native_footer_bg = if palette.tidal_dark() {
        Color32::from_rgb(30, 30, 30)
    } else {
        palette.panel
    };
    let title_color = title_color(
        title_look_color,
        card.is_some(),
        || plugin_dom::surface(keys::FOOTER, native_footer_bg),
        palette.window,
        palette.text,
    );
    let title_hidden = [keys::TITLE, keys::TITLE_LINK, keys::TITLE_SPAN]
        .into_iter()
        .any(plugin_dom::hidden);
    let (title_response, title_natural_width) = if title_hidden {
        let w = ui
            .painter()
            .layout_no_wrap(title_text.into_owned(), theme::semibold(14.0), palette.text)
            .size()
            .x;
        (
            text_ui.allocate_response(vec2(0.0, 17.0), Sense::hover()),
            w,
        )
    } else {
        theme::link_measured(
            &mut text_ui,
            title_text.into_owned(),
            theme::semibold(14.0),
            title_color,
        )
    };
    plugin_dom::player_part(PlayerPart::Title, title_response.rect);
    // Explicit tracks carry TIDAL's inline E badge right after the title,
    // followed by the upload badge when applicable.
    let mut after_title = title_response.rect.right_center() + vec2(6.0, 0.0);
    if matches!(&song, Some(crate::api::models::PlayableItem::Track(track)) if track.explicit)
        && !title_hidden
    {
        let badge = Rect::from_min_size(after_title - vec2(0.0, 8.0), vec2(16.0, 16.0));
        if badge.right() <= text_rect.right() {
            super::widgets::paint_explicit(&text_ui, &palette, badge);
            after_title.x = badge.right() + 6.0;
            reach = reach.max(badge.right());
            line_end = line_end.max(badge.right());
        }
    }
    if matches!(&song, Some(crate::api::models::PlayableItem::Track(track)) if track.upload)
        && !title_hidden
    {
        let badge = Rect::from_min_size(after_title - vec2(0.0, 8.0), vec2(16.0, 16.0));
        if badge.right() <= text_rect.right() {
            let mut badge_ui = text_ui.new_child(UiBuilder::new().max_rect(badge));
            super::widgets::upload_badge(&mut badge_ui, &palette);
            after_title.x = badge.right() + 6.0;
            reach = reach.max(badge.right());
            line_end = line_end.max(badge.right());
        }
    }
    if let Some(r) = plugin_slots::at_within(
        ui,
        keys::TITLE,
        Position::Append,
        after_title,
        egui::Align2::LEFT_CENTER,
        line_room,
    ) {
        reach = reach.max(r.right());
        line_end = line_end.max(r.right());
    }
    if title_response.clicked()
        && let Some(id) = &now.album_id
    {
        app.actions.push(Action::Open(Page::Album(id.clone())));
    }
    // A theme's colour for the artist links (Cotton Candy Twilight's
    // `._trackContent_ a { color }`).
    let artist_color = plugin_dom::on()
        .then(|| plugin_dom::color("footer-artist:0").or_else(|| plugin_dom::color(keys::ARTIST)))
        .flatten()
        .unwrap_or(if palette.tidal_dark() {
            Color32::from_white_alpha(140)
        } else {
            palette.secondary
        });
    // A line a plugin left out takes no room; one it hid keeps it.
    let artist_shown = [keys::ARTIST_ROW, keys::ARTIST].map(plugin_dom::shown);
    let artist_gone = artist_shown.contains(&plugin_dom::Shown::Gone);
    let mut line_top = title_top + TITLE_LINE.0 + LINE_GAP;
    advance_to(&mut text_ui, line_top);
    if !artist_gone {
        line_at(&mut text_ui, line_top + ARTIST_LINE.1, small_row);
    }
    let artist_row = text_ui.horizontal_top(|ui| -> Option<f32> {
        let shown = artist_shown;
        if artist_gone {
            return Some(0.0);
        }
        if shown.contains(&plugin_dom::Shown::Invisible) {
            ui.allocate_space(vec2(0.0, 15.0));
            return Some(
                ui.painter()
                    .layout_no_wrap(
                        now.subtitle.clone(),
                        theme::regular(12.0),
                        palette.secondary,
                    )
                    .size()
                    .x,
            );
        }
        if artists_hidden(&now.artists) {
            // The plugin's own line takes the row's place.
            ui.allocate_space(vec2(0.0, 15.0));
            return Some(0.0);
        }
        if now.artists.is_empty() {
            let (_, width) =
                theme::link_measured(ui, &now.subtitle, theme::regular(12.0), artist_color);
            Some(width)
        } else {
            let artists =
                plugin_dom::artist_names(&now.artists, |i| format!("{}:{i}", keys::ARTIST));
            let links = super::widgets::collect_artist_links(ui, |ui| {
                super::widgets::artist_links(ui, app, &artists, theme::regular(12.0), artist_color);
            });
            if plugin_dom::on() {
                plugin_dom::note(|f| {
                    if let Some(p) = f.player.as_mut() {
                        p.artist_links = links.iter().map(|r| plugin_dom::rect(*r)).collect();
                    }
                });
            }
            None
        }
    });
    let subtitle_natural_width = artist_row
        .inner
        .unwrap_or_else(|| artist_row.response.rect.width());
    if plugin_dom::on() {
        let artist_rect = artist_row.response.rect;
        plugin_dom::player_part(PlayerPart::Artist, artist_rect);
        // After the title, and in or after the artist line.
        let mut x = artist_rect.right() + 6.0;
        for (key, position) in [
            (keys::TITLE, Position::After),
            (keys::ARTIST, Position::Append),
            (keys::ARTIST, Position::After),
        ] {
            if let Some(r) = plugin_slots::at_within(
                ui,
                key,
                position,
                egui::pos2(x, artist_rect.center().y),
                egui::Align2::LEFT_CENTER,
                line_room,
            ) {
                x = r.right() + 6.0;
                reach = reach.max(r.right());
                line_end = line_end.max(r.right());
            }
        }
        if !artist_row_block
            && let Some(r) = plugin_slots::at_within(
                ui,
                keys::ARTIST_ROW,
                Position::Append,
                egui::pos2(x, artist_rect.center().y),
                egui::Align2::LEFT_CENTER,
                line_room,
            )
        {
            reach = reach.max(r.right());
            line_end = line_end.max(r.right());
        }
    }
    if !artist_gone {
        line_top += ARTIST_LINE.0 + LINE_GAP;
    }
    if plugin_dom::on() {
        if artist_row_block
            && let Some(r) = plugin_slots::at_within(
                ui,
                keys::ARTIST_ROW,
                Position::Append,
                egui::pos2(text_left, line_top),
                egui::Align2::LEFT_TOP,
                line_room,
            )
        {
            reach = reach.max(r.right());
            line_end = line_end.max(r.right());
            if below_artist_h1 > 0.5 {
                line_top += below_artist_h1 + LINE_GAP;
            }
        }
        if let Some(r) = plugin_slots::at_within(
            ui,
            keys::ARTIST_ROW,
            Position::After,
            egui::pos2(text_left, line_top),
            egui::Align2::LEFT_TOP,
            line_room,
        ) {
            reach = reach.max(r.right());
            line_end = line_end.max(r.right());
            if below_artist_h2 > 0.5 {
                line_top += below_artist_h2 + LINE_GAP;
            }
        }
    }
    if let Some(from) = source {
        advance_to(&mut text_ui, line_top);
        line_at(&mut text_ui, line_top + SOURCE_LINE.1, small_row);
        source_line(app, &mut text_ui, &from, artist_color);
        line_top += SOURCE_LINE.0 + LINE_GAP;
    }
    if plugin_dom::on()
        && let Some(r) = plugin_slots::at_within(
            ui,
            keys::TITLE_STACK,
            Position::Append,
            egui::pos2(text_left, line_top),
            egui::Align2::LEFT_TOP,
            line_room,
        )
    {
        reach = reach.max(r.right());
        line_end = line_end.max(r.right());
    }
    if (cover_response
        .as_ref()
        .is_some_and(|r| r.drag_started_by(egui::PointerButton::Primary))
        || info_response.drag_started_by(egui::PointerButton::Primary))
        && let Some(item) = &song
    {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                title: item.name().to_string(),
                image: item.image(64).map(str::to_string),
                items: vec![item.clone()],
                from: None,
                source_playlist: None,
            },
        );
    }

    // The playing thing answers the same right-click menu as a table row,
    // from the cover, the empty space around the words, or the words.
    if let Some(item) = &song {
        for response in cover_response
            .as_ref()
            .into_iter()
            .chain([&info_response, &title_response])
        {
            let popup_id = egui::Popup::default_response_id(response);
            if response.secondary_clicked() || egui::Popup::is_id_open(ui.ctx(), popup_id) {
                super::widgets::context_popup(response)
                    .frame(super::widgets::menu_frame(&app.palette))
                    .show(|ui| {
                        let context = app.editable_context_playlist();
                        super::widgets::playing_menu(ui, app, item, context.as_ref());
                    });
            }
        }
    }

    let saved = app.is_saved(&now.uri).unwrap_or(false);
    // A liked heart stays green under the pointer, like shuffle.
    // TIDAL's heart is white, filled once liked.
    let (icon, color, hover, tooltip) = if saved {
        (
            Icon::HeartFilled,
            palette.text,
            palette.text,
            gettext(app.locale, "Remove from My Collection"),
        )
    } else {
        (
            Icon::Heart,
            rest_ink(&palette),
            palette.text,
            gettext(app.locale, "Add to My Collection"),
        )
    };
    // Sit the heart just past the actual text, not at the region's far
    // edge, so it stays visually attached to the title.
    let natural = {
        // What plugins put after the title (SongReleaseDate's date) or in
        // place of the artists is part of the words: the heart clears it.
        let plugin_line = (line_end - text_left).max(0.0);
        words_width(
            title_natural_width,
            subtitle_natural_width,
            plugin_line,
            text_width,
        )
    };
    let heart_x =
        (text_left + natural + rules.words_gap + 12.0).min(region.right() - 16.0 - more_shift);
    let heart_rect = Rect::from_center_size(pos2(heart_x, cy), Vec2::splat(24.0));
    // The card holds the words, the heart and the "…" beside the title.
    if let Some((card, slot)) = card {
        let words = text_ui.min_rect();
        let actions = heart_rect.union(heart_rect.translate(vec2(more_shift, 0.0)));
        // Down the card holds TIDAL's lines, centred in the bar (the
        // words' box, `_titleArtistStack_`).
        let content = Rect::from_min_max(
            pos2(words.left(), cy - stack / 2.0),
            pos2(actions.right().max(words.right()), cy + stack / 2.0),
        );
        let over = super::now_playing::slide(ui.ctx(), super::now_playing::open(app));
        if card.ramp.is_some() && over > 0.0 && over < 1.0 {
            super::theme_gradient::without_mesh_cache(|| {
                plugin_dom::paint_card(ui, slot, keys::TRACK_CONTENT, &card, content);
            });
        } else {
            plugin_dom::paint_card(ui, slot, keys::TRACK_CONTENT, &card, content);
        }
    }
    let mut heart_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(heart_rect)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    // A theme's fill for the heart's sprite (Cotton Candy Twilight's
    // `._button_c372e89 svg { fill }`, dark on its light bar).
    let themed_heart = plugin_dom::on()
        .then(|| {
            plugin_dom::icon_fill(keys::FAVORITE_ICON, keys::FAVORITE_ICON_USE)
                .or_else(|| {
                    plugin_dom::anchor_look(keys::FAVORITE_ICON)
                        .and_then(|l| l.icon.or(l.text))
                        .filter(|c| c.a() > 0)
                })
                .or_else(|| {
                    plugin_dom::anchor_look(keys::FAVORITE)
                        .and_then(|l| l.icon.or(l.text))
                        .filter(|c| c.a() > 0)
                })
        })
        .flatten();
    if themed_heart.is_some() {
        plugin_dom::claim_words_of(keys::FAVORITE_ICON);
        plugin_dom::claim_words_of(keys::FAVORITE);
    }
    let (color, hover) = themed_heart.map_or((color, hover), |c| (c, c));
    if !plugin_dom::hidden(keys::FAVORITE) {
        let heart_resp =
            theme::player_icon_button(&mut heart_ui, icon, 14.0, color, hover, &tooltip);
        plugin_dom::note_focus_widget(heart_resp.id, keys::FAVORITE, false);
        if heart_resp.clicked() {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }
    plugin_dom::player_part(PlayerPart::Favorite, heart_rect);
    if block {
        let block_rect = heart_rect.translate(vec2(28.0, 0.0));
        let noted_block = plugin_dom::rect(block_rect);
        plugin_dom::note(|f| {
            if let Some(bar) = f.player.as_mut() {
                bar.block_rect = noted_block;
            }
        });
        if !plugin_dom::hidden(keys::BLOCK) {
            let mut block_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(block_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            let themed_block = plugin_dom::on()
                .then(|| {
                    plugin_dom::bar_icon(keys::BLOCK)
                        .or_else(|| plugin_dom::color(keys::BLOCK))
                        .or_else(|| {
                            plugin_dom::anchor_look(keys::BLOCK)
                                .and_then(|l| l.icon.or(l.words()))
                                .filter(|c| c.a() > 0)
                        })
                })
                .flatten();
            if themed_block.is_some() {
                plugin_dom::claim_words_of(keys::BLOCK);
            }
            let block_resp = theme::player_icon_button(
                &mut block_ui,
                Icon::Ban,
                14.0,
                themed_block.unwrap_or(rest_ink(&palette)),
                themed_block.unwrap_or(palette.text),
                &gettext(app.locale, "Don't play this"),
            );
            plugin_dom::note_focus_widget(block_resp.id, keys::BLOCK, false);
            if block_resp.clicked() {
                app.actions.push(Action::BlockTrack(now.uri.clone()));
            }
        }
    }
    // star-ratings: before the heart; up-next and the like: the end of
    // the track info, past the "..." button.
    plugin_slots::at_within(
        ui,
        keys::FAVORITE,
        Position::Before,
        heart_rect.left_center() - vec2(4.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        reachable,
    );
    // star-ratings now appends to the heart's own row (`_actions_`),
    // past the "..." button; the track info's end follows it.
    let actions_end = plugin_slots::at_within(
        ui,
        keys::ACTIONS,
        Position::Append,
        heart_rect.right_center() + vec2(more_shift + 12.0, 0.0),
        egui::Align2::LEFT_CENTER,
        reachable,
    )
    .map_or(heart_rect.right() + more_shift + 12.0, |r| {
        reach = reach.max(r.right());
        r.right() + 8.0
    });
    // What follows the `_actions_` row inside `_trackContent_` (its next
    // sibling: tidal-genres' badge, right of the heart and the "...").
    let actions_end = plugin_slots::at_within(
        ui,
        keys::TRACK_CONTENT,
        Position::Append,
        pos2(actions_end, heart_rect.center().y),
        egui::Align2::LEFT_CENTER,
        reachable,
    )
    .map_or(actions_end, |r| {
        reach = reach.max(r.right());
        r.right() + 8.0
    });
    if let Some(r) = plugin_slots::at_within(
        ui,
        keys::TRACK_INFO,
        Position::Append,
        pos2(actions_end, heart_rect.center().y),
        egui::Align2::LEFT_CENTER,
        x_range(region.left(), tail_limit.min(region.right() + slack)),
    ) {
        reach = reach.max(r.right());
    }
    // A plugin that hides it (`display: none`, `visibility: hidden`)
    // leaves nothing there, as in TIDAL.
    if let Some(item) = song
        .as_ref()
        .filter(|_| rules.track_menu && !plugin_dom::hidden(keys::TRACK_MORE))
    {
        let more_rect = heart_rect.translate(vec2(more_shift, 0.0));
        let mut more_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(more_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        // A theme's colour for it (Cotton Candy Twilight's
        // `._contextMenuButton_9741d3a { color }`).
        let themed_more = plugin_dom::on()
            .then(|| {
                plugin_dom::color(keys::TRACK_MORE).or_else(|| {
                    plugin_dom::anchor_look(keys::TRACK_MORE).and_then(|l| l.icon.or(l.words()))
                })
            })
            .flatten();
        let more = theme::player_icon_button(
            &mut more_ui,
            Icon::Ellipsis,
            14.0,
            themed_more.unwrap_or(rest_ink(&palette)),
            themed_more.unwrap_or(palette.text),
            &gettext(app.locale, "More"),
        );
        plugin_dom::note_focus_widget(more.id, keys::TRACK_MORE, false);
        plugin_dom::player_part(PlayerPart::TrackMore, more.rect);
        // A plugin's `click()` on it opens its menu, as in TIDAL
        // (right-click-context-menu clicks it on a right-click of the
        // track info).
        if plugin_dom::take_click(keys::TRACK_MORE) {
            egui::Popup::toggle_id(ui.ctx(), egui::Popup::default_response_id(&more));
        }
        crate::ui::widgets::menu_popup(&more)
            .frame(super::widgets::menu_frame(&app.palette))
            .show(|ui| {
                let context = app.editable_context_playlist();
                super::widgets::playing_menu(ui, app, item, context.as_ref());
            });
    }
    // What sits on the title's and artist's lines pushes the heart and the
    // "…" past it: the side asks for room for them too.
    if line_end > region.left() {
        reach = reach.max(line_end + rules.words_gap + 12.0 + more_shift);
    }
    reach
}

/// TIDAL 2.46.0's `_titleArtistStack_` with a source line: the title's
/// line box, the artists' and the source's (2 + 18), 1 apart.
const TRACK_STACK: f32 = 64.0;

/// The same without a source line.
const TRACK_STACK_NO_SOURCE: f32 = 43.0;

/// The gap between two of the stack's line boxes.
const LINE_GAP: f32 = 1.0;

/// Each line box's height and where its words' glyph row is centred in it
/// (from the box's top), so that the glyphs lie where TIDAL's do (TIDAL
/// 2.46.0's captured bar replayed in Chromium in the same face): the
/// title's 22 (`line-height: 22px`), the artists' 20, and the source's 2
/// (its top margin) + 18.
const TITLE_LINE: (f32, f32) = (22.0, 10.0);
const ARTIST_LINE: (f32, f32) = (20.0, 11.0);
const SOURCE_LINE: (f32, f32) = (20.0, 11.0);

/// Moves `ui`'s cursor down to `y` (never up).
fn advance_to(ui: &mut egui::Ui, y: f32) {
    let gap = y - ui.cursor().top();
    if gap > 0.0 {
        ui.add_space(gap);
    }
}

/// Moves `ui`'s cursor down so that a row `height` tall added next is
/// centred on `centre`.
fn line_at(ui: &mut egui::Ui, centre: f32, height: f32) {
    advance_to(ui, centre - height / 2.0);
}

/// Room kept between the end of the track info's plugin elements and the
/// seek row's start time.
const TAIL_GAP: f32 = 2.0;

/// The least room the title keeps beside the cover when plugin elements at
/// the track info's end take the rest.
const LEAST_WORDS: f32 = 58.0;

/// The width of the seek bar in a centre `width` wide: TIDAL's 704 points
/// once there is room, leaving the times beside it.
fn slider_width(width: f32) -> f32 {
    (width - 96.0).clamp(120.0, 704.0)
}

/// Where the seek row's start time begins in the centre `region`.
fn seek_start(region: Rect) -> f32 {
    region.center().x - slider_width(region.width()) / 2.0 - 40.0
}

/// How wide the title's column may be beside the cover so that `tail`
/// (plugin elements after the "…") still ends by `limit`: `after_words`
/// is what the actions take past the words (the heart's place, the "…" and
/// their gaps). `None` (no room asked: what is there is left out whole)
/// when even the least words leave it no room.
fn words_fit(limit: f32, text_left: f32, after_words: f32, tail: f32) -> Option<f32> {
    let room = limit - tail - text_left - after_words;
    (room >= LEAST_WORDS).then_some(room)
}

/// A horizontal span for [`plugin_slots::at_within`], any height.
fn x_range(left: f32, right: f32) -> Rect {
    Rect::from_x_y_ranges(left..=right, -1.0e6..=1.0e6)
}

/// The player bar's source line: a small link icon and the name of the
/// playlist, album, mix or shelf playing, which opens it on click.
fn source_line(app: &mut App, ui: &mut egui::Ui, from: &crate::model::PlayingFrom, color: Color32) {
    let page = from.page.clone();
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
        let icon = Rect::from_center_size(icon_rect.center() + vec2(0.0, 1.0), Vec2::splat(12.0));
        let source_icon = match page.as_ref() {
            Some(Page::Mix(_) | Page::Radio(_)) => Icon::Radio,
            Some(Page::Playlist(_)) => Icon::ListMusic,
            Some(Page::Album(_)) => Icon::Disc,
            _ => Icon::Link,
        };
        source_icon.image(color, 12.0).paint_at(ui, icon);
        let words = if page.is_some() {
            theme::link(ui, from.name.as_str(), theme::regular(12.0), color)
        } else {
            theme::text(ui, from.name.as_str(), theme::regular(12.0), color)
        };
        if plugin_dom::on() {
            plugin_dom::player_part(PlayerPart::SourceIcon, icon);
            plugin_dom::player_part(PlayerPart::SourceText, words.rect);
        }
        words
    });
    if plugin_dom::on() {
        plugin_dom::player_part(PlayerPart::PlayingFrom, row.response.rect);
    }
    if row.inner.clicked()
        && let Some(page) = page
    {
        app.actions.push(Action::Open(page));
    }
}

fn transport(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    region: Rect,
    bar_rect: Rect,
    rules: BarRules,
) {
    let palette = bar_palette(app, ui.ctx());
    // Everything here is placed with explicit rects: egui's implicit rows
    // centre each widget in the row height known when it is added, which
    // left earlier icons riding high next to the play disc.
    //
    // The buttons row (36) and the progress row (~15, after a 6px gap) form
    // one cluster, centred as a group in the 88px bar: the buttons sit 8px
    // above the bar's midline and the progress row 23px below it. When a
    // theme reorders the scrubber row before the buttons (`order: -1`), the
    // two vertical bands swap so the times sit above the transport controls.
    let scrubber_above =
        plugin_dom::on() && plugin_dom::css_order(keys::PROGRESS).is_some_and(|order| order < 0);
    let cy = if scrubber_above {
        region.top() + 56.0
    } else {
        region.top() + 32.0
    };
    let enabled = now.map_or_else(|| app.is_connected(), |now| now.can_control);
    let playing = now.is_some_and(|now| now.playing);
    let loading = now.is_some_and(|now| now.loading);
    let shuffle = now.map_or_else(|| app.playing_context_shuffle(), |now| now.shuffle);
    let repeat = now.map_or_else(|| app.idle_repeat(), |now| now.repeat);
    let dim = if enabled {
        rest_ink(&palette)
    } else {
        palette.dim
    };
    let market = plugin_dom::market_text(&palette);
    let bright = if enabled { market } else { palette.dim };

    // TIDAL: shuffle and repeat 32, `._playbackControls_`'s gap from
    // previous and next, which with play are 40 and 8 apart.
    let widths = [32.0, 40.0, 40.0, 40.0, 32.0];
    let gaps = [rules.controls_gap, 8.0, 8.0, rules.controls_gap];
    // A button a plugin left out (`display: none`) takes no room and the
    // others close up round the centre, as in TIDAL's flex row; one it hid
    // (`visibility: hidden`) keeps its room with nothing drawn.
    let parts = [
        keys::SHUFFLE,
        keys::PREVIOUS,
        keys::PLAY,
        keys::NEXT,
        keys::REPEAT,
    ]
    .map(plugin_dom::shown);
    let gone = |i: usize| parts[i] == plugin_dom::Shown::Gone;
    let drawn = |i: usize| parts[i] == plugin_dom::Shown::Drawn;
    // The gap after a button, none after the last one kept.
    let gap_after = |i: usize| {
        let more = (i + 1..widths.len()).any(|next| !gone(next));
        if more {
            gaps[i.min(gaps.len() - 1)]
        } else {
            0.0
        }
    };
    let total: f32 = (0..widths.len())
        .filter(|i| !gone(*i))
        .map(|i| widths[i] + gap_after(i))
        .sum();
    // Chromium places a box on a whole pixel.
    let mut x = (region.center().x - total / 2.0).round();
    let mut slot = |i: usize| {
        if gone(i) {
            return Rect::from_center_size(pos2(x, cy), vec2(0.0, 40.0));
        }
        let width = widths[i];
        let rect = Rect::from_center_size(pos2(x + width / 2.0, cy), vec2(width, 40.0));
        x += width + gap_after(i);
        rect
    };
    let centered = |ui: &mut egui::Ui, rect: Rect, i: usize| {
        let mut cell = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if !enabled {
            cell.disable();
        }
        if !drawn(i) {
            cell.set_invisible();
        }
        cell
    };

    // An active shuffle or repeat: the white glyph on a round grey fill.
    // A theme's colour for the glyph (`._shuffleButton_, ._repeatButton_ {
    // color }`) while the control works.
    let themed_glyph = |key: &str| {
        (enabled && plugin_dom::on())
            .then(|| {
                plugin_dom::bar_icon(key)
                    .or_else(|| plugin_dom::color(key))
                    .or_else(|| plugin_dom::anchor_look(key).and_then(|l| l.icon.or(l.words())))
            })
            .flatten()
    };
    let shuffle_color = themed_glyph(keys::SHUFFLE).unwrap_or(if shuffle { market } else { dim });
    let shuffle_slot = slot(0);
    plugin_dom::player_part(PlayerPart::Shuffle, shuffle_slot);
    // The button as the theme scales it (the cotton candy family's
    // `._shuffleButton_ { transform: scale(.9) }`).
    let shuffle_button = plugin_dom::scaled(ui, keys::SHUFFLE, shuffle_slot, |ui| {
        if shuffle && drawn(0) {
            let active_fill = if plugin_dom::on() {
                plugin_dom::fill(keys::SHUFFLE)
            } else {
                None
            };
            match active_fill {
                Some(c) if c.a() == 0 => {}
                Some(c) => {
                    let r = plugin_dom::radius(keys::SHUFFLE).unwrap_or(16.0);
                    ui.painter().rect_filled(
                        Rect::from_center_size(shuffle_slot.center(), Vec2::splat(32.0)),
                        egui::CornerRadius::same(r.clamp(0.0, 16.0) as u8),
                        c,
                    );
                }
                None => {
                    ui.painter().circle_filled(
                        shuffle_slot.center(),
                        16.0,
                        if palette.dark {
                            Color32::from_white_alpha(26)
                        } else {
                            Color32::from_black_alpha(18)
                        },
                    );
                }
            }
        }
        let mut cell = centered(ui, shuffle_slot, 0);
        let button = theme::player_icon_button(
            &mut cell,
            Icon::PlayerShuffle,
            // `._shuffleButton_[aria-checked=true] svg { width: 14px }`.
            if shuffle { 14.0 } else { 16.0 },
            shuffle_color,
            plugin_dom::bar_icon(keys::SHUFFLE).unwrap_or(market),
            &gettext(app.locale, "Shuffle"),
        );
        button.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                cell.is_enabled(),
                shuffle,
                gettext(app.locale, "Shuffle"),
            )
        });
        button
    });
    plugin_dom::note_focus_widget(shuffle_button.id, keys::SHUFFLE, false);
    if enabled && shuffle_button.clicked() {
        app.actions.push(Action::ToggleShuffle);
    }

    // A theme's colour for the skip glyphs (Tidal TUI's `[data-test=next]
    // { color: transparent }` leaves only Play and the clock in TIDAL).
    let skip_glyph = |key: &str| {
        plugin_dom::on()
            .then(|| {
                plugin_dom::bar_icon(key)
                    .or_else(|| plugin_dom::color(key))
                    .or_else(|| plugin_dom::anchor_look(key).and_then(|l| l.icon.or(l.words())))
            })
            .flatten()
    };
    let previous_slot = slot(1);
    plugin_dom::player_part(PlayerPart::Previous, previous_slot);
    let mut cell = centered(ui, previous_slot, 1);
    let previous_color = skip_glyph(keys::PREVIOUS);
    let previous_resp = theme::player_icon_button(
        &mut cell,
        Icon::PlayerPrevious,
        16.0,
        previous_color.unwrap_or(bright),
        previous_color.unwrap_or(market),
        &gettext(app.locale, "Previous"),
    );
    plugin_dom::note_focus_widget(previous_resp.id, keys::PREVIOUS, false);
    let previous_clicked = previous_resp.clicked();
    // A plugin's `button.click()` on a transport button is a click.
    let previous_plugin = plugin_dom::take_click(keys::PREVIOUS);
    if enabled && (previous_clicked || previous_plugin) {
        app.actions.push(Action::Previous);
    }

    let disc = slot(2);
    plugin_dom::player_part(PlayerPart::Play, disc);
    if loading || app.any_play_pending() {
        let mut cell = centered(ui, disc, 2);
        theme::spinner(&mut cell, 22.0, market);
    } else {
        let icon = if playing {
            Icon::PlayerPause
        } else {
            Icon::PlayerPlay
        };
        let mut cell = centered(ui, disc, 2);
        // A theme's fill for the button (Mocha Blue's
        // `button[aria-label="Play"] { background-color }`): a rounded box
        // behind the glyph, which takes the theme's colour on it. Nothing
        // changes without such a fill.
        let ink = play_ink();
        let (bright, hover) = match plugin_dom::on().then(|| plugin_dom::fill(keys::PLAY)) {
            Some(Some(fill)) => {
                let side = 32.0_f32.min(disc.width()).min(disc.height());
                let radius = plugin_dom::radius(keys::PLAY).unwrap_or(8.0);
                cell.painter().rect_filled(
                    Rect::from_center_size(disc.center(), Vec2::splat(side)),
                    egui::CornerRadius::same(radius.clamp(0.0, 16.0) as u8),
                    fill,
                );
                let ink = ink.or(plugin_dom::color(keys::PLAY)).unwrap_or(bright);
                (ink, ink)
            }
            _ => (ink.unwrap_or(bright), ink.unwrap_or(market)),
        };
        let play_resp = theme::player_icon_button(
            &mut cell,
            icon,
            22.0,
            bright,
            hover,
            &if playing {
                gettext(app.locale, "Pause")
            } else {
                gettext(app.locale, "Play")
            },
        );
        plugin_dom::note_focus_widget(play_resp.id, keys::PLAY, false);
        let play_clicked = play_resp.clicked();
        let play_plugin = plugin_dom::take_click(keys::PLAY);
        if enabled && (play_clicked || play_plugin) {
            app.actions.push(Action::TogglePlay);
        }
    }
    // A plugin that plays its own item lays a round element over the button.
    if plugin_dom::on() {
        let mut over = ui.new_child(
            UiBuilder::new()
                .max_rect(disc)
                .layout(Layout::top_down(Align::Min)),
        );
        plugin_slots::positioned_in(&mut over, keys::PLAY_WRAP);
        plugin_slots::positioned_in(&mut over, keys::PLAY_INNER);
    }

    let next_slot = slot(3);
    plugin_dom::player_part(PlayerPart::Next, next_slot);
    let mut cell = centered(ui, next_slot, 3);
    let next_color = skip_glyph(keys::NEXT);
    let next_resp = theme::player_icon_button(
        &mut cell,
        Icon::PlayerNext,
        16.0,
        next_color.unwrap_or(bright),
        next_color.unwrap_or(market),
        &gettext(app.locale, "Next"),
    );
    plugin_dom::note_focus_widget(next_resp.id, keys::NEXT, false);
    let next_clicked = next_resp.clicked();
    let next_plugin = plugin_dom::take_click(keys::NEXT);
    if enabled && (next_clicked || next_plugin) {
        app.actions.push(Action::Next);
    }

    let (repeat_icon, repeat_color, tooltip) = match repeat {
        RepeatMode::Off => (Icon::PlayerRepeat, dim, gettext(app.locale, "Repeat")),
        RepeatMode::Context => (
            Icon::PlayerRepeat,
            market,
            gettext(app.locale, "Repeat one"),
        ),
        RepeatMode::Track => (
            Icon::PlayerRepeatOnce,
            market,
            gettext(app.locale, "Repeat off"),
        ),
    };
    let repeat_color = themed_glyph(keys::REPEAT).unwrap_or(repeat_color);
    let repeat_slot = slot(4);
    plugin_dom::player_part(PlayerPart::Repeat, repeat_slot);
    let repeat_button = plugin_dom::scaled(ui, keys::REPEAT, repeat_slot, |ui| {
        if repeat != RepeatMode::Off && drawn(4) {
            let active_fill = if plugin_dom::on() {
                plugin_dom::fill(keys::REPEAT)
            } else {
                None
            };
            match active_fill {
                Some(c) if c.a() == 0 => {}
                Some(c) => {
                    let r = plugin_dom::radius(keys::REPEAT).unwrap_or(16.0);
                    ui.painter().rect_filled(
                        Rect::from_center_size(repeat_slot.center(), Vec2::splat(32.0)),
                        egui::CornerRadius::same(r.clamp(0.0, 16.0) as u8),
                        c,
                    );
                }
                None => {
                    ui.painter().circle_filled(
                        repeat_slot.center(),
                        16.0,
                        if palette.dark {
                            Color32::from_white_alpha(26)
                        } else {
                            Color32::from_black_alpha(18)
                        },
                    );
                }
            }
        }
        let mut cell = centered(ui, repeat_slot, 4);
        theme::player_icon_button(
            &mut cell,
            repeat_icon,
            16.0,
            repeat_color,
            plugin_dom::bar_icon(keys::REPEAT).unwrap_or(market),
            &tooltip,
        )
    });
    plugin_dom::note_focus_widget(repeat_button.id, keys::REPEAT, false);
    if enabled && repeat_button.clicked() {
        app.actions.push(Action::CycleRepeat);
    }

    // Progress row, below the buttons by default (or above them when
    // `._scrubberRow_` sets a negative flex `order`).
    // TIDAL: a 704-point bar 67 under the top, the times 12-point in white
    // at 35 %, 8 into 40-point cells 8 off the bar's ends.
    let row_cy = if scrubber_above {
        region.top() + 22.0
    } else {
        region.top() + 67.0
    };
    let slider_width = slider_width(region.width());
    let (position, duration) = now
        .map(|now| (now.position_ms, now.duration_ms))
        .unwrap_or((0, 0));
    let shown_position = match app.seek_preview {
        Some(fraction) => (fraction * duration as f32) as u32,
        None => position,
    };
    // TIDAL's 35 % white times fall short of AA on a light cover; the Light
    // theme, drawn here in the dark palette over the view, uses 63 %.
    let over_cover = !app.palette.dark;
    let time_color = if now.is_some() && palette.tidal_dark() {
        Color32::from_white_alpha(if over_cover { 160 } else { 89 })
    } else if now.is_some() {
        palette.secondary
    } else {
        palette.dim
    };
    // TIDAL lights them while the pointer is on the bar, or drags it.
    let seek_id = egui::Id::new("seek-slider");
    let seek_response = ui.ctx().read_response(seek_id);
    let bar_hovered = seek_response.as_ref().is_some_and(egui::Response::hovered);
    let held = seek_response.as_ref().is_some_and(|bar| {
        bar.hovered() || bar.is_pointer_button_down_on() || bar.dragged() || bar.has_focus()
    });
    let time_color = crate::motion::color(
        ui.ctx(),
        seek_id.with("times"),
        held && now.is_some(),
        time_color,
        palette.text,
        crate::motion::tidal::ICON,
    );
    // A theme's colour for the times (Cotton Candy Twilight's
    // `._scrubberTime_ { color }`).
    let clock_color = |key: &str, wrap: &str| -> Color32 {
        if !plugin_dom::on() {
            return time_color;
        }
        let wrap_look = plugin_dom::anchor_look(wrap);
        let after_wrap = plugin_dom::color(wrap)
            .unwrap_or_else(|| plugin_dom::look_text(wrap, wrap_look.as_deref(), time_color));
        let leaf_look = plugin_dom::anchor_look(key);
        plugin_dom::color(key)
            .unwrap_or_else(|| plugin_dom::look_text(key, leaf_look.as_deref(), after_wrap))
    };
    let current_time_color = clock_color(keys::CURRENT_TIME, keys::CURRENT_TIME_WRAP);
    let duration_color = clock_color(keys::DURATION, keys::DURATION_WRAP);
    let slider_left = region.center().x - slider_width / 2.0;
    // A time a plugin hid is not drawn (radiant-lyrics' integrated seek
    // bar hides TIDAL's).
    let time_shown = |key: &str| plugin_dom::shown(key) == plugin_dom::Shown::Drawn;
    let time_row = Rect::from_x_y_ranges(region.x_range(), (row_cy - 8.0)..=(row_cy + 8.0));
    // A theme that lifts `._scrubberBar_` out of the scrubber row with
    // `position: absolute` (e.g. a full-width top-edge seek bar) resolves its
    // CSS box against its containing block (`._scrubberRow_` when positioned,
    // otherwise the fixed `#footerPlayer` bar).
    let bar_css_h = plugin_dom::on()
        .then(|| {
            plugin_dom::css_size(keys::SCRUBBER_BAR, bar_rect.size())
                .1
                .or_else(|| plugin_dom::css_size(keys::PROGRESS_BAR, bar_rect.size()).1)
        })
        .flatten();
    let css_bar = plugin_dom::on()
        .then(|| {
            let container = if plugin_dom::is_positioned(keys::PROGRESS) {
                time_row
            } else {
                bar_rect
            };
            plugin_dom::positioned_box_in(
                keys::SCRUBBER_BAR,
                container,
                vec2(slider_width, bar_css_h.unwrap_or(4.0)),
            )
        })
        .flatten()
        .map(|(rect, _)| rect);
    let bar_thickness = css_bar
        .map(|r| r.height())
        .or(bar_css_h)
        .unwrap_or(4.0)
        .clamp(2.0, 16.0);
    let bar_radius = plugin_dom::on()
        .then(|| {
            plugin_dom::radius(keys::PROGRESS_RANGE)
                .or_else(|| plugin_dom::radius(keys::PROGRESS_INDICATOR))
        })
        .flatten();
    // When `._scrubberBar_` is taken out of flow and `._scrubberRow_` sets an
    // explicit CSS `width`, the two remaining in-flow flex children (current
    // time and duration) sit at the left and right edges of that centred box.
    let css_row_width = (css_bar.is_some() && plugin_dom::on())
        .then(|| plugin_dom::css_size(keys::PROGRESS, region.size()).0)
        .flatten()
        .map(|w| w.clamp(60.0, region.width()));
    let (current_time_at, current_time_anchor, duration_at, duration_anchor) =
        if let Some(row_w) = css_row_width {
            (
                pos2(region.center().x - row_w / 2.0, row_cy),
                egui::Align2::LEFT_CENTER,
                pos2(region.center().x + row_w / 2.0, row_cy),
                egui::Align2::RIGHT_CENTER,
            )
        } else {
            (
                pos2(seek_start(region), row_cy),
                egui::Align2::LEFT_CENTER,
                pos2(slider_left + slider_width + 16.0, row_cy),
                egui::Align2::LEFT_CENTER,
            )
        };
    let mut current_time_rect =
        Rect::from_center_size(pos2(slider_left - 24.0, row_cy), vec2(32.0, 14.0));
    let (slider_rect, slider_w) = if let Some(css_r) = css_bar {
        (
            Rect::from_center_size(css_r.center(), vec2(css_r.width(), bar_thickness.max(16.0))),
            css_r.width(),
        )
    } else {
        (
            Rect::from_center_size(pos2(region.center().x, row_cy), vec2(slider_width, 16.0)),
            slider_width,
        )
    };
    let mut slider_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(slider_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    if let Some(css_r) = css_bar {
        slider_ui.set_clip_rect(bar_rect);
        if let Some(look) = plugin_dom::anchor_look(keys::SCRUBBER_BAR) {
            let corner = egui::CornerRadius::same(
                bar_radius
                    .unwrap_or(bar_thickness / 2.0)
                    .clamp(0.0, bar_thickness / 2.0) as u8,
            );
            plugin_dom::paint_look(&slider_ui, keys::SCRUBBER_BAR, &look, css_r, corner);
        }
    }
    let fraction = if duration > 0 {
        position as f32 / duration as f32
    } else {
        0.0
    };
    // The bar's next visible step, on the clock's half or whole second; the
    // clock's own second is the app's next pass (`App::next_pass`).
    if now.is_some_and(|now| now.playing)
        && app.seek_preview.is_none()
        && !crate::theme::unseen(ui.ctx())
    {
        let pixels = slider_w * ui.ctx().pixels_per_point();
        if let Some(wait) = progress_step_wait(position, duration, pixels) {
            ui.ctx().request_repaint_after(wait);
        }
    }
    // A plugin that plays its own item (AltPlay's Jellyfin song) hides the
    // range and lays its own bar over the progress element.
    let plugin_bar =
        plugin_dom::hidden(keys::PROGRESS_RANGE) || plugin_dom::hidden(keys::PROGRESS_INDICATOR);
    let slider_event = if plugin_bar {
        plugin_slots::positioned_in(&mut slider_ui, keys::PROGRESS_BAR);
        SliderEvent::None
    } else {
        let tinted;
        let palette = match played_fill(app, ui.ctx(), &palette) {
            Some(color) => {
                tinted = crate::theme::Palette {
                    text: color,
                    accent: color,
                    ..palette
                };
                &tinted
            }
            None => &palette,
        };
        // A theme that clears `_range_` (`background-color: transparent`) and
        // paints the visible rail on `_progressBarWrapper_` (Sugarcoat, Cotton
        // Candy Nights) gets that wrapper fill as the slider rail.
        let rail = plugin_dom::fill(keys::PROGRESS_RANGE)
            .filter(|c| c.a() > 0)
            .or_else(|| plugin_dom::fill(keys::PROGRESS_WRAPPER).filter(|c| c.a() > 0))
            .or_else(|| plugin_dom::fill(keys::PROGRESS_RANGE));
        styled_railed_slider(
            &mut slider_ui,
            palette,
            seek_id,
            &gettext(app.locale, "Playback position (%)"),
            fraction,
            slider_w,
            None,
            rail,
            bar_thickness,
            bar_radius,
            Some([keys::PROGRESS_RANGE, keys::PROGRESS_INDICATOR]),
        )
    };
    match slider_event {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            if duration > 0 {
                app.actions
                    .push(Action::Seek((value * duration as f32) as u32));
            }
        }
        SliderEvent::None => {}
    }
    if !plugin_bar && duration > 0 && (bar_hovered || app.seek_preview.is_some()) {
        let hover_x = ui
            .ctx()
            .input(|input| input.pointer.hover_pos().map(|pos| pos.x));
        if let Some(pointer_x) = hover_x {
            let clamped_x = pointer_x.clamp(slider_rect.left(), slider_rect.right());
            let hover_frac = if slider_w > 0.0 {
                ((clamped_x - slider_rect.left()) / slider_w).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let hover_ms = (hover_frac * duration as f32).round() as u32;
            paint_seek_hover_pill(ui, &palette, slider_rect, clamped_x, hover_ms);
        }
    }
    let mut duration_rect = Rect::from_center_size(
        pos2(slider_left + slider_width + 32.0, row_cy),
        vec2(32.0, 14.0),
    );
    let bar_fill_color = played_fill(app, ui.ctx(), &palette).unwrap_or(palette.text);
    let bar_rail_color = plugin_dom::fill(keys::PROGRESS_RANGE)
        .filter(|c| c.a() > 0)
        .or_else(|| plugin_dom::fill(keys::PROGRESS_WRAPPER).filter(|c| c.a() > 0))
        .unwrap_or(palette.surface);
    let footer_bg = plugin_dom::fill(keys::FOOTER)
        .filter(|c| c.a() == 255)
        .unwrap_or(if palette.tidal_dark() {
            Color32::from_rgb(30, 30, 30)
        } else {
            palette.panel
        });
    let clock_bg_at = |keys_pair: [&str; 2], fallback_at: egui::Pos2| -> Color32 {
        let probe = plugin_dom::positioned_box_in(keys_pair[1], time_row, vec2(32.0, 14.0))
            .or_else(|| plugin_dom::positioned_box_in(keys_pair[0], time_row, vec2(32.0, 14.0)))
            .map_or(fallback_at, |(r, _)| r.center());
        if slider_rect.contains(probe) {
            let filled_x = slider_rect.left() + slider_w * fraction.clamp(0.0, 1.0);
            if probe.x <= filled_x {
                bar_fill_color
            } else {
                bar_rail_color
            }
        } else {
            footer_bg
        }
    };
    if time_shown(keys::CURRENT_TIME) {
        let bg = clock_bg_at(
            [keys::CURRENT_TIME_WRAP, keys::CURRENT_TIME],
            current_time_at,
        );
        let blended = plugin_dom::blend_over(
            &[keys::CURRENT_TIME, keys::CURRENT_TIME_WRAP],
            current_time_color,
            bg,
        );
        current_time_rect = time_text(
            ui,
            [keys::CURRENT_TIME_WRAP, keys::CURRENT_TIME],
            current_time_at,
            current_time_anchor,
            time_row,
            plugin_dom::text(
                keys::CURRENT_TIME,
                &util::format_duration_ms(shown_position),
            ),
            blended,
        );
    }
    if time_shown(keys::DURATION) {
        let bg = clock_bg_at([keys::DURATION_WRAP, keys::DURATION], duration_at);
        let blended =
            plugin_dom::blend_over(&[keys::DURATION, keys::DURATION_WRAP], duration_color, bg);
        duration_rect = time_text(
            ui,
            [keys::DURATION_WRAP, keys::DURATION],
            duration_at,
            duration_anchor,
            time_row,
            plugin_dom::text(keys::DURATION, &util::format_duration_ms(duration)),
            blended,
        );
    }
    if plugin_dom::on() {
        plugin_dom::player_part(PlayerPart::Progress, slider_rect);
        plugin_dom::player_part(PlayerPart::CurrentTime, current_time_rect);
        plugin_dom::player_part(PlayerPart::Duration, duration_rect);
    }
}

/// One of the progress row's times, anchored at `at`, as the theme
/// positions, sizes or scales its two boxes (`keys`: the wrapper and the time,
/// e.g. Cotton Candy's `scale(.96)` or Tidal TUI's `position: absolute; left:
/// 50%; width: 175px; transform: translateX(...)`). Returns the drawn text box.
fn time_text(
    ui: &mut egui::Ui,
    keys: [&str; 2],
    at: egui::Pos2,
    anchor: egui::Align2,
    row: Rect,
    text: impl ToString,
    color: Color32,
) -> Rect {
    let size = if plugin_dom::on() {
        plugin_dom::font_size(keys[1])
            .or_else(|| plugin_dom::font_size(keys[0]))
            .map_or(12.0, |s| s.clamp(8.0, 24.0))
    } else {
        12.0
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::regular(size), color);
    if let Some((css_box, align)) = plugin_dom::positioned_box_in(keys[1], row, galley.size()) {
        let anchor = match align {
            Some(egui::Align::Min) => egui::Align2::LEFT_CENTER,
            Some(egui::Align::Max) => egui::Align2::RIGHT_CENTER,
            _ => egui::Align2::CENTER_CENTER,
        };
        let point = match align {
            Some(egui::Align::Min) => pos2(css_box.left(), css_box.center().y),
            Some(egui::Align::Max) => pos2(css_box.right(), css_box.center().y),
            _ => css_box.center(),
        };
        let r = anchor.anchor_size(point, galley.size());
        plugin_dom::scaled(ui, keys[0], r, |ui| {
            ui.painter().galley(r.min, galley, color);
        });
        return r;
    }
    let r = anchor.anchor_size(at, galley.size());
    plugin_dom::scaled(ui, keys[0], r, |ui| {
        plugin_dom::scaled(ui, keys[1], r, |ui| {
            ui.painter().galley(r.min, galley, color);
        });
    });
    r
}

/// The bar's right side, TIDAL's order from left to right: play queue,
/// sound output, volume, compact mode, then the quality pill at the far
/// right. Buttons are 30 wide, 10 apart (TIDAL: 32 boxes on a 40 pitch);
/// the pill sits 16 after the last.
///
/// Elements that do not fit in `budget` are left out, plugins' before the
/// buttons (see [`RIGHT_RANK`]); returns the width the run would take with
/// none left out.
fn extras(
    app: &mut App,
    ui: &mut egui::Ui,
    now: Option<&NowPlaying>,
    budget: f32,
    rules: BarRules,
) -> f32 {
    let palette = bar_palette(app, ui.ctx());
    let fit_id = egui::Id::new("player-bar-right-fit");
    let before: RightFit = ui.data(|d| d.get_temp(fit_id)).unwrap_or_default();
    let start = ui.cursor().right();
    let mut run = RightRun {
        shown: before.shown(budget),
        widths: [-1.0; RIGHT_ITEMS],
        drawn: 0.0,
    };
    // `._qualityBadgeContainer_ { display: none }` takes what is in the badge
    // along; it asks for no room, so it costs the bar nothing.
    if !rules.badge {
        run.shown[PILL] = false;
        run.shown[QUALITY_APPENDED] = false;
        run.shown[QUALITY_PREPENDED] = false;
    }
    // A theme's card behind the buttons (`._utilityButtons_`), filled once
    // they are laid out; the quality pill to their right stays outside it.
    let card = end_box(app, ui.ctx(), keys::UTILITY_BUTTONS);
    ui.spacing_mut().item_spacing.x = 10.0;
    // Right to left: Luna slots are added in reverse visual order.
    run.slot(ui, 0, keys::UTILITY, Position::Append);
    // The quality pill sits at the bar's far right, as in TIDAL. Only this
    // computer's playback knows what it actually plays.
    if let Some(now) = now.filter(|now| now.local) {
        let mut badge = badge(app, now);
        // Exclusive output that reaches the device untouched.
        if app.local.output.bit_perfect {
            badge.detail = format!("{} · {}", badge.detail, gettext(app.locale, "Bit-perfect"));
        }
        run.slot(ui, QUALITY_APPENDED, keys::QUALITY, Position::Append);
        // Plugins may write their own text into the badge's label span
        // (Tidal Tags: the stream's format) and colour the badge.
        let label = match plugin_dom::text(keys::QUALITY_LABEL, &badge.label) {
            text @ std::borrow::Cow::Owned(_) => text,
            _ => plugin_dom::text(keys::QUALITY_TEXT, &badge.label),
        };
        // The text's colour is its own span's (`._badgeText_` sets TIDAL's
        // teal or gold): a colour on the badge or its container (Tidal
        // Tags' quality colour) does not reach it.
        let color = [keys::QUALITY_LABEL, keys::QUALITY_TEXT]
            .into_iter()
            .find_map(|key| {
                plugin_dom::color(key)
                    .or_else(|| plugin_dom::anchor_look(key).and_then(|l| l.words()))
            });
        // A pill that does not fit is sized aside and left out.
        let show_pill = run.shown[PILL];
        let pill_from = ui.cursor().right();
        let mut aside;
        let pill_ui: &mut egui::Ui = if show_pill {
            &mut *ui
        } else {
            aside = ui.new_child(
                UiBuilder::new()
                    .max_rect(ui.available_rect_before_wrap())
                    .layout(*ui.layout())
                    .invisible(),
            );
            &mut aside
        };
        let pill = super::quality_pill::show(
            pill_ui,
            &label,
            &badge.label,
            &badge.detail,
            badge.tone,
            color,
            plugin_dom::quality_badge(badge.quality.api_name()),
            super::quality_pill::Parts::of_plugins(),
        );
        if show_pill {
            plugin_dom::player_part(PlayerPart::Quality, pill.rect);
            if let Some(label) = super::quality_pill::label_rect(pill_ui) {
                plugin_dom::player_part(PlayerPart::QualityLabel, label);
            }
        }
        if show_pill && pill.clicked() {
            pill_ui.data_mut(|d| d.insert_temp(egui::Id::new("sound-output-open"), false));
            super::settings::open_on(pill_ui.ctx(), super::settings::SettingsTab::Playback);
            app.actions.push(Action::Open(Page::Settings));
        }
        pill_ui.add_space(6.0);
        run.widths[PILL] = (pill_from - pill_ui.cursor().right()).max(0.0);
        if show_pill {
            run.drawn += run.widths[PILL];
        }
        if !rules.badge {
            run.widths[PILL] = 0.0;
        }
        // Tidal Tags and the like put their tags in front of the pill.
        run.slot(ui, QUALITY_PREPENDED, keys::QUALITY, Position::Prepend);
        // Between the buttons' box and the badge's.
        if !rules.badge {
            run.widths[QUALITY_APPENDED] = 0.0;
            run.widths[QUALITY_PREPENDED] = 0.0;
        }
        run.slot(ui, 8, keys::UTILITY_BUTTONS, Position::After);
        // TIDAL's badge reads the pill's words, except where the pill names
        // the tier for want of figures (TIDAL's then read its fallback).
        let words =
            (!matches!(badge.label.as_str(), "MAX" | "LOSSLESS")).then(|| badge.label.clone());
        plugin_dom::note(|f| {
            if let Some(bar) = f.player.as_mut() {
                bar.quality_words = words;
                bar.quality = Some(
                    match badge.quality {
                        crate::tidal_engine::Quality::HiResLossless => "HI_RES_LOSSLESS",
                        crate::tidal_engine::Quality::Lossless => "LOSSLESS",
                        crate::tidal_engine::Quality::High => "HIGH",
                        crate::tidal_engine::Quality::Low => "LOW",
                    }
                    .into(),
                );
            }
        });
    }
    // The buttons' box from here: its card under them, and what the theme
    // scales with it (the cotton candy family's `scale(1.04)`).
    let buttons_start = plugin_dom::shapes_mark(ui);
    let inset = card.as_ref().map_or([0.0; 4], |c| {
        plugin_dom::card_inset(keys::UTILITY_BUTTONS, c)
    });
    let card = card.map(|c| (c, ui.painter().add(Shape::Noop)));
    // TIDAL's row: `._utilityButtons_ { gap: 8px }` of 32-point buttons,
    // inside the box's padding and border, the box's right edge 16 points
    // from the badge. A theme's sizes (the cotton candy family's 30-point
    // buttons, the sound output held at 32 by its `min-width`) and gap lay
    // it out as they do there.
    let buttons_right = ui.cursor().right();
    ui.add_space(inset[1]);
    let gap = plugin_dom::column_gap(keys::UTILITY_BUTTONS).unwrap_or(rules.utility_gap);
    ui.spacing_mut().item_spacing.x = gap;
    let boxes = UtilityBoxes::read();
    run.slot(ui, 4, keys::UTILITY_BUTTONS, Position::Append);
    // TIDAL's compact mode: the small player window.
    let compact_color = utility_glyph(keys::MINI_PLAYER);
    // Each button a plugin hid is left out or keeps its room empty.
    let compact = plugin_dom::anchored(ui, keys::MINI_PLAYER, |ui| {
        in_box(ui, boxes.compact, |ui| {
            theme::player_icon_button(
                ui,
                Icon::PlayerCompact,
                16.0,
                compact_color.unwrap_or(if app.compact_mode {
                    palette.text
                } else {
                    rest_ink(&palette)
                }),
                compact_color.unwrap_or(palette.text),
                &gettext(app.locale, "Compact mode"),
            )
        })
    });
    if compact.as_ref().is_some_and(egui::Response::clicked) {
        app.actions.push(Action::ToggleCompactMode);
    }
    if let Some(compact) = &compact {
        plugin_dom::note_focus_widget(compact.id, keys::MINI_PLAYER, false);
        plugin_dom::player_part(PlayerPart::MiniPlayer, compact.rect);
    }
    run.slot(ui, 5, keys::SLIDER, Position::After);
    run.slot(ui, 9, keys::SLIDER, Position::Append);
    // VolumeScroll takes the wheel over the slider when it listens.
    let plugin_wheel = plugin_dom::listens(keys::SLIDER, "wheel");
    let native_range = !plugin_dom::hidden(keys::VOLUME_RANGE);
    let volume = now
        .map(|now| now.volume_percent)
        .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume));
    let shown = match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u8,
        None => volume,
    };
    // Some remote devices, such as a phone playing over Bluetooth, refuse
    // volume changes from other apps: show their volume but don't offer to
    // change it.
    // Bit-perfect output plays at 100%: the volume is fixed.
    let locked = now.is_none_or(|now| now.local) && app.local.output.volume_locked;
    let adjustable = now.is_none_or(|now| now.can_set_volume) && !locked;
    // TIDAL: the speaker alone; its slider pops up above it under the
    // pointer.
    let controls = plugin_dom::anchored(ui, keys::MUTE, |ui| {
        in_box(ui, boxes.volume, |ui| {
            super::player_utility::volume(app, ui, shown, adjustable, native_range, !plugin_wheel)
        })
    });
    if let Some(controls) = controls {
        if controls.button.clicked() {
            app.actions.push(Action::ToggleMute);
        }
        match controls.event {
            SliderEvent::Dragging(value) => {
                app.volume_preview = Some(value);
                // Local volume is cheap to apply continuously; remote goes on release.
                if now.is_none_or(|now| now.local) {
                    app.actions
                        .push(Action::PreviewVolume((value * 100.0).round() as u8));
                }
            }
            SliderEvent::Committed(value) => {
                app.volume_preview = None;
                app.actions
                    .push(Action::SetVolume((value * 100.0).round() as u8));
            }
            SliderEvent::None => {}
        }
        if !adjustable {
            ui.interact(
                controls.button.rect,
                egui::Id::new("volume-fixed"),
                egui::Sense::hover(),
            )
            .on_hover_text(if locked {
                gettext(
                    app.locale,
                    "Bit-perfect playback: the volume stays at 100%. Turn the volume down on your device.",
                )
            } else {
                gettext(
                    app.locale,
                    "This device's volume can't be changed from Tidalfast",
                )
            });
        }
        let slider_rect = controls.popup.map_or(controls.button.rect, |popup| {
            popup.union(controls.button.rect)
        });
        plugin_dom::player_part(PlayerPart::Slider, slider_rect);
        // The speaker is TIDAL's mute button; its range is the popup alone,
        // so a plugin hiding the range (HorizontalVolumeSlider) keeps the
        // speaker.
        plugin_dom::player_part(PlayerPart::Mute, controls.button.rect);
        if let Some(popup) = controls.popup {
            plugin_dom::player_part(PlayerPart::VolumeRange, popup);
        }
        plugin_dom::wheel(ui, keys::SLIDER, controls.button.rect);
    }
    run.slot(ui, 10, keys::SLIDER, Position::Prepend);
    // What follows the sound output in the document precedes the speaker
    // (OneClickLyrics' `sliderContainer.before(button)`).
    run.slot(ui, 6, keys::SOUND_OUTPUT, Position::After);
    if let Some(output) = plugin_dom::anchored(ui, keys::SOUND_OUTPUT, |ui| {
        in_box(ui, boxes.output, |ui| {
            super::player_utility::sound_output(app, ui)
        })
    }) {
        plugin_dom::player_part(PlayerPart::SoundOutput, output.rect);
    }
    run.slot(ui, 7, keys::QUEUE, Position::After);
    let queue_open = app.show_queue_panel || matches!(app.page(), Page::Queue);
    // TIDAL desktop: three lines, on a 32-point disc of white at 8 % while
    // the queue is open. The disc goes under the button, drawn first.
    let disc = ui.painter().add(egui::Shape::Noop);
    let queue_color = utility_glyph(keys::QUEUE);
    let queue_button = plugin_dom::anchored(ui, keys::QUEUE, |ui| {
        in_box(ui, boxes.queue, |ui| {
            theme::player_icon_button(
                ui,
                Icon::PlayerQueue,
                16.0,
                queue_color.unwrap_or(if queue_open {
                    palette.text
                } else {
                    rest_ink(&palette)
                }),
                queue_color.unwrap_or(palette.text),
                &gettext(app.locale, "Queue"),
            )
        })
    });
    if let Some(queue_button) = queue_button {
        plugin_dom::note_focus_widget(queue_button.id, keys::QUEUE, false);
        // A theme's background for the button (Tidal TUI's `[data-test=
        // play-queue-button] { background: transparent }`) replaces the disc.
        if queue_open {
            let disc_fill = plugin_dom::on()
                .then(|| plugin_dom::fill(keys::QUEUE))
                .flatten();
            if plugin_dom::on() && plugin_dom::paints_box(keys::QUEUE) {
                // A theme's box for TIDAL's pressed button (`._activeButton_122ab25`:
                // the cotton candy family's rounded gradient) in the button's
                // box, the glyph drawn again over it.
                let r = egui::Rect::from_center_size(queue_button.rect.center(), boxes.queue);
                plugin_dom::paint_themed_box(ui, keys::QUEUE, r, egui::CornerRadius::same(16));
                plugin_dom::paint_themed_icon(
                    ui,
                    keys::QUEUE,
                    Icon::PlayerQueue,
                    r,
                    16.0,
                    queue_color.unwrap_or(palette.text),
                );
            } else if disc_fill.is_none_or(|c| c.a() > 0) {
                ui.painter().set(
                    disc,
                    egui::Shape::circle_filled(
                        queue_button.rect.center(),
                        16.0,
                        disc_fill.unwrap_or(if palette.dark {
                            egui::Color32::from_white_alpha(20)
                        } else {
                            egui::Color32::from_black_alpha(16)
                        }),
                    ),
                );
            }
        }
        if queue_button.clicked() {
            app.actions.push(Action::ToggleQueuePanel);
        }
        plugin_dom::player_part(PlayerPart::Queue, queue_button.rect);
        // A dragged song dropped on the queue button queues it, same as the
        // "Add to queue" menu item.
        // Taking a payload of the wrong type would discard the dragged song.
        if egui::DragAndDrop::has_payload_of_type::<crate::model::DragContext>(ui.ctx())
            && let Some(context) = queue_button.dnd_release_payload::<crate::model::DragContext>()
            && crate::util::uri_kind(&context.uri) != Some("artist")
        {
            app.actions.push(Action::PlayNextContext {
                uri: context.uri.clone(),
                label: context.title.clone(),
            });
        }
        if let Some(track) = queue_button.dnd_release_payload::<DragTrack>() {
            app.actions.push(Action::QueueMany {
                songs: track
                    .items
                    .iter()
                    .map(|item| (item.uri().to_string(), item.name().to_string()))
                    .collect(),
            });
        }
    }
    run.slot(ui, 11, keys::UTILITY_BUTTONS, Position::Prepend);
    let buttons_end = plugin_dom::shapes_mark(ui);
    let buttons_left = ui.cursor().right() + gap;
    ui.add_space(inset[3]);
    run.slot(ui, 12, keys::UTILITY, Position::Prepend);
    // The row's height is its tallest button's, about the bar's middle.
    let buttons = Rect::from_x_y_ranges(
        buttons_left..=(buttons_right - inset[1]).max(buttons_left),
        egui::Rangef::point(ui.min_rect().center().y).expand(boxes.height() / 2.0),
    );
    let [t, r, b, l] = inset;
    let buttons_box = Rect::from_min_max(buttons.min - vec2(l, t), buttons.max + vec2(r, b));
    plugin_dom::player_part(PlayerPart::UtilityButtons, buttons_box);
    if let Some((card, slot)) = card {
        let over = super::now_playing::slide(ui.ctx(), super::now_playing::open(app));
        if card.ramp.is_some() && over > 0.0 && over < 1.0 {
            super::theme_gradient::without_mesh_cache(|| {
                plugin_dom::paint_card(ui, slot, keys::UTILITY_BUTTONS, &card, buttons);
            });
        } else {
            plugin_dom::paint_card(ui, slot, keys::UTILITY_BUTTONS, &card, buttons);
        }
    }
    plugin_dom::scale_shapes(
        ui,
        keys::UTILITY_BUTTONS,
        buttons_start..buttons_end,
        buttons_box,
    );
    let after = RightFit {
        natives: (start - ui.cursor().right() - run.drawn).max(0.0),
        widths: run.widths,
    };
    if after.moved(&before) {
        ui.data_mut(|d| d.insert_temp(fit_id, after));
        ui.ctx().request_repaint();
    }
    // The run's trailing gap is not content.
    let spacing = ui.spacing().item_spacing.x;
    let all: f32 = after.widths.iter().filter(|w| **w > 0.0).sum();
    (after.natives + all - spacing).max(0.0)
}

/// A theme's colour for the play glyph: the `svg`'s fill, else the button's
/// `color`, which TIDAL's glyph takes (the Cotton Candy Nights family's
/// `._playButton_ button { color }`).
pub(crate) fn play_ink() -> Option<Color32> {
    plugin_dom::on()
        .then(|| {
            plugin_dom::bar_icon(keys::PLAY)
                .or_else(|| plugin_dom::color(keys::PLAY))
                .or_else(|| plugin_dom::anchor_look(keys::PLAY).and_then(|l| l.icon.or(l.words())))
        })
        .flatten()
}

/// A utility button's cell inside its [`UtilityBoxes`] box.
const UTILITY_CELL: f32 = 16.0 + theme::ICON_BUTTON_PAD;

/// The boxes TIDAL gives the bar's utility buttons, with a theme's sizes:
/// `._utilityButtons_ button { width: 32px; height: 32px }`,
/// `._soundOutputButton_ { min-width: 32px; min-height: 32px }`.
#[derive(Clone, Copy)]
struct UtilityBoxes {
    queue: Vec2,
    output: Vec2,
    volume: Vec2,
    compact: Vec2,
}

impl UtilityBoxes {
    fn read() -> Self {
        let size = |key| plugin_dom::box_size(key, Vec2::splat(32.0));
        Self {
            queue: size(keys::QUEUE),
            output: size(keys::SOUND_OUTPUT),
            volume: size(keys::MUTE),
            compact: size(keys::MINI_PLAYER),
        }
    }

    fn height(&self) -> f32 {
        [self.queue, self.output, self.volume, self.compact]
            .map(|size| size.y)
            .into_iter()
            .fold(0.0, f32::max)
    }
}

/// Lays a utility button's cell in the middle of its box, the rest of the
/// box's width either side of it.
fn in_box<R>(ui: &mut egui::Ui, size: Vec2, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let side = ((size.x - UTILITY_CELL) / 2.0).max(0.0);
    ui.add_space(side);
    let inner = add(ui);
    ui.add_space(side);
    inner
}

/// The progress fill's colour: a theme's background for the fill itself
/// (`._indicator_[data-test=progress-indicator]`: Lunallena's and Giorgeous's 7 %
/// white, none under Tidal TUI, whose colour variable has no value), else
/// `#progressBar`'s colour, which TIDAL's fill takes (`currentColor`: Tidal
/// Tags tints it with the quality's colour), else TIDAL's
/// `--wave-color-solid-contrast-fill` token when the theme overrides it
/// (Synthwave '77's neon purple). `None` keeps the app's.
pub(crate) fn progress_fill() -> Option<Color32> {
    plugin_dom::ink_fill(keys::PROGRESS_INDICATOR)
        .or_else(|| plugin_dom::color(keys::PROGRESS_BAR))
        .or_else(|| plugin_dom::root_token("--wave-color-solid-contrast-fill"))
}

/// Progress fill colour drawn on the bar: the explicit [`progress_fill`]
/// override, else TIDAL's default `--wave-color-solid-contrast-fill` (`#ffffff`)
/// when a Luna theme stylesheet is active on a dark palette so themes that do
/// not restyle the progress indicator match TIDAL's white bar rather than
/// Tidalfast's cyan, while Luna-on with no theme still draws identically to
/// Luna-off.
pub(crate) fn effective_progress_fill(palette: &crate::theme::Palette) -> Option<Color32> {
    progress_fill().or_else(|| match crate::native_theme::active() {
        // Its own colours fill the bar whatever plugins run.
        Some(nt) => nt.progress,
        None => (plugin_dom::has_visual_theme() && palette.dark).then_some(Color32::WHITE),
    })
}

/// A theme's colour for a button on the bar's right (Cotton Candy
/// Twilight's `._utilityButtons_ button { color }`): the button's own, else
/// the one its rules give TIDAL's utility buttons, among which TIDAL 2.43.2
/// lays the queue and sound output buttons too.
pub(crate) fn utility_glyph(key: &str) -> Option<Color32> {
    plugin_dom::on()
        .then(|| {
            plugin_dom::bar_icon(key)
                .or_else(|| plugin_dom::color(key))
                .or_else(|| plugin_dom::anchor_look(key).and_then(|l| l.icon.or(l.words())))
                .or_else(|| plugin_dom::color(keys::MINI_PLAYER))
        })
        .flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QualityBadge {
    /// What the pill reads, as TIDAL writes it: the actual format,
    /// "16-bit 44.1kHz" or "24-bit 96.0kHz", or the bit rate of a lossy
    /// stream, "320 kbps".
    pub label: String,
    pub tone: PillTone,
    /// The tier and codec, "MAX · FLAC", for the tooltip.
    pub detail: String,
    /// The tier, for Luna's player state.
    pub quality: crate::tidal_engine::Quality,
}

/// The player bar's quality pill for what is playing. What TIDAL said
/// decides the tier (MAX, LOSSLESS, HIGH, LOW) and so the colour; the
/// decoded format decides when it said nothing, and when TIDAL said Max
/// for what turned out CD quality. TIDAL's text: `${bits}-bit
/// ${(rate / 1e3).toFixed(1)}kHz` for lossless, else "320 kbps" (High) or
/// "96 kbps" (Low).
pub(crate) fn quality_badge(format: &crate::tidal_engine::StreamFormat) -> Option<QualityBadge> {
    use crate::tidal_engine::Quality;
    // A music video: TIDAL's pill names the picture's resolution.
    if let Some((_, height)) = format.video_size {
        return Some(QualityBadge {
            label: format!("{height}P"),
            tone: PillTone::Lossy,
            detail: format!("VIDEO · {height}P · AAC"),
            quality: Quality::High,
        });
    }
    let codec = format.codec.to_ascii_lowercase();
    if codec.is_empty() && format.quality.is_none() {
        return None;
    }
    let lossless =
        matches!(codec.as_str(), "flac" | "alac" | "wav" | "pcm") || format.bit_depth.is_some();
    let hires = lossless && (format.bit_depth.unwrap_or(16) > 16 || format.sample_rate > 48_000);
    let quality = format.quality.unwrap_or(if hires {
        Quality::HiResLossless
    } else if lossless {
        Quality::Lossless
    } else {
        Quality::High
    });
    let quality = if quality == Quality::HiResLossless && lossless && !hires {
        Quality::Lossless
    } else {
        quality
    };
    let (tier, tone) = match quality {
        Quality::HiResLossless => ("MAX", PillTone::Max),
        Quality::Lossless => ("LOSSLESS", PillTone::Lossless),
        Quality::High => ("HIGH", PillTone::Lossy),
        Quality::Low => ("LOW", PillTone::Lossy),
    };
    let label = match (format.bit_depth, format.sample_rate) {
        (Some(bits), rate) if rate > 0 && lossless => {
            format!("{bits}-bit {:.1}kHz", f64::from(rate) / 1000.0)
        }
        _ => match quality {
            Quality::Low => "96 kbps".to_string(),
            Quality::High => "320 kbps".to_string(),
            _ => tier.to_string(),
        },
    };
    let detail = if codec.is_empty() {
        tier.to_string()
    } else {
        format!("{tier} · {}", codec.to_ascii_uppercase())
    };
    Some(QualityBadge {
        label,
        tone,
        detail,
        quality,
    })
}

/// The badge of what plays: the stream's own quality when it plays here,
/// else the one it is expected at.
fn badge(app: &App, now: &NowPlaying) -> QualityBadge {
    let stream = app.local.format.as_ref().filter(|_| now.local);
    stream
        .and_then(quality_badge)
        .unwrap_or_else(|| expected_quality_badge(app.badge_quality(now)))
}

/// The quality of what plays, which TIDAL colours it by.
pub(crate) fn playing_quality(app: &App) -> crate::tidal_engine::Quality {
    app.now_playing_shared()
        .map_or_else(Default::default, |now| badge(app, &now).quality)
}

/// The colour of a song's title in a list: the playing one's by its quality.
pub(crate) fn title_ink(app: &App, current: bool) -> egui::Color32 {
    if current {
        app.palette.playing(playing_quality(app))
    } else {
        app.palette.text
    }
}

fn expected_quality_badge(quality: crate::tidal_engine::Quality) -> QualityBadge {
    use crate::tidal_engine::Quality;
    let (tier, tone, label) = match quality {
        Quality::HiResLossless => ("MAX", PillTone::Max, "MAX"),
        Quality::Lossless => ("LOSSLESS", PillTone::Lossless, "LOSSLESS"),
        Quality::High => ("HIGH", PillTone::Lossy, "320 kbps"),
        Quality::Low => ("LOW", PillTone::Lossy, "96 kbps"),
    };
    QualityBadge {
        label: label.to_string(),
        tone,
        detail: tier.to_string(),
        quality,
    }
}

#[cfg(test)]
mod side_tests {
    use super::{rest_ink, sides};

    /// TIDAL's `#ffffff8c` is see-through: 153 over the bar's grey, where the
    /// opaque grey the same colour gives on a black page reads darker. A
    /// theme's palette keeps its own.
    #[test]
    fn the_bars_resting_icons_are_see_through() {
        let dark = crate::theme::Palette::dark();
        let over = crate::motion::blend(
            egui::Color32::from_rgb(30, 30, 30),
            rest_ink(&dark).to_opaque(),
            f32::from(rest_ink(&dark).a()) / 255.0,
        );
        assert!((i32::from(over.r()) - 153).abs() <= 1, "{over:?}");
        let themed = crate::theme::Palette {
            themed: true,
            own_surfaces: false,
            ..dark
        };
        assert_eq!(rest_ink(&themed), themed.secondary);
    }

    /// Several Luna player-bar plugins together (up-next, total-play-time,
    /// mode buttons) widen both sides evenly instead of covering the
    /// progress bar's times, but the transport keeps 320 points.
    #[test]
    fn plugin_content_widens_the_sides_down_to_a_minimum_centre() {
        // TIDAL's grid, 1fr 1.5fr 1fr with 32 between the columns.
        assert_eq!(sides(1280.0, 0.0, 32.0), 1216.0 / 3.5);
        assert_eq!(sides(1280.0, 300.0, 32.0), 1216.0 / 3.5);
        // The centre keeps the seek bar's share of a window: 42 % of the
        // bar up to 816 points (TIDAL's 704-point bar and its times).
        assert_eq!(sides(1280.0, 430.0, 32.0), 1216.0 / 3.5);
        assert_eq!(sides(1280.0, 900.0, 32.0), 1216.0 / 3.5);
        assert_eq!(sides(2000.0, 0.0, 32.0), 1936.0 / 3.5);
        assert_eq!(sides(2000.0, 500.0, 32.0), 1936.0 / 3.5);
        assert_eq!(sides(2000.0, 900.0, 32.0), 560.0);
        assert_eq!(sides(600.0, 0.0, 16.0), 568.0 / 3.5);
        assert_eq!(sides(600.0, 400.0, 16.0), 568.0 / 3.5);
    }
}

#[cfg(test)]
mod quality_badge_tests {
    use super::*;
    use crate::tidal_engine::{Quality, StreamFormat};

    fn format(codec: &str, rate: u32, bits: Option<u32>, quality: Option<Quality>) -> StreamFormat {
        StreamFormat {
            codec: codec.into(),
            sample_rate: rate,
            bit_depth: bits,
            channels: 2,
            quality,
            ..StreamFormat::default()
        }
    }

    #[test]
    fn a_videos_pill_names_its_resolution() {
        let video = StreamFormat {
            codec: "aac".into(),
            sample_rate: 44_100,
            video_size: Some((1920, 1080)),
            ..StreamFormat::default()
        };
        assert_eq!(quality_badge(&video).unwrap().label, "1080P");
    }

    #[test]
    fn the_pill_reads_the_actual_format_and_max_is_gold() {
        let max = quality_badge(&format(
            "flac",
            96_000,
            Some(24),
            Some(Quality::HiResLossless),
        ))
        .unwrap();
        // TIDAL always writes one decimal: `toFixed(1)`.
        assert_eq!(
            (max.label.as_str(), max.tone),
            ("24-bit 96.0kHz", PillTone::Max)
        );
        assert_eq!(max.detail, "MAX · FLAC");
        let cd = quality_badge(&format("flac", 44_100, Some(16), Some(Quality::Lossless))).unwrap();
        assert_eq!(
            (cd.label.as_str(), cd.tone),
            ("16-bit 44.1kHz", PillTone::Lossless)
        );
        // Asked for Max, got CD quality: the pill tells the truth.
        let fallback = quality_badge(&format(
            "flac",
            44_100,
            Some(16),
            Some(Quality::HiResLossless),
        ))
        .unwrap();
        assert_eq!(fallback.tone, PillTone::Lossless);
        // Lossy streams read their bit rate on the grey pill.
        let aac = quality_badge(&format("aac", 44_100, None, None)).unwrap();
        assert_eq!(
            (aac.label.as_str(), aac.tone),
            ("320 kbps", PillTone::Lossy)
        );
        let low = quality_badge(&format("aac", 44_100, None, Some(Quality::Low))).unwrap();
        assert_eq!(low.label, "96 kbps");
        assert!(quality_badge(&StreamFormat::default()).is_none());
    }
}

/// Paints the time under the pointer above a seek bar, as TIDAL does: black
/// on a white 28-point box with 4-point corners, 9 above the bar's middle.
pub(super) fn paint_seek_hover_pill(
    ui: &egui::Ui,
    palette: &crate::theme::Palette,
    bar_rect: Rect,
    clamped_x: f32,
    ms: u32,
) {
    let text = util::format_duration_ms(ms);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("seek-hover-pill"),
    ));
    let (bg, fg) = if palette.tidal_dark() {
        (Color32::WHITE, Color32::BLACK)
    } else {
        (palette.overlay, palette.text)
    };
    let galley = painter.layout_no_wrap(text, theme::medium(12.0), fg);
    let size = vec2(galley.size().x + 12.0, 28.0);
    let bounds = ui.ctx().content_rect().shrink(4.0);
    let half_w = size.x * 0.5;
    let cx = clamped_x.clamp(
        bounds.left() + half_w,
        (bounds.right() - half_w).max(bounds.left() + half_w),
    );
    let bottom = (bar_rect.center().y - 9.0).max(bounds.top() + size.y);
    let pill_rect = Rect::from_min_size(pos2(cx - half_w, bottom - size.y), size);
    let corner = egui::CornerRadius::same(4);
    painter.rect_filled(pill_rect, corner, bg);
    if !palette.tidal_dark() {
        painter.rect_stroke(
            pill_rect,
            corner,
            egui::Stroke::new(1.0, palette.outline),
            egui::StrokeKind::Inside,
        );
    }
    let at = pill_rect.center() - galley.size() / 2.0;
    painter.galley(at, galley, fg);
}

/// How long until a playing progress bar `pixels` wide should be drawn
/// again: every half second when its fill moves a pixel that fast, every
/// second otherwise. Both land on the clock's own second (with the same
/// slack as `App::next_pass`), so the bar and the time share one frame and
/// a playing window draws two or three times a second, not four or more.
pub(super) fn progress_step_wait(
    position: u32,
    duration: u32,
    pixels: f32,
) -> Option<std::time::Duration> {
    if duration == 0 || pixels < 1.0 || position >= duration {
        return None;
    }
    let per_pixel = f64::from(duration) / f64::from(pixels);
    let step: u32 = if per_pixel <= 500.0 { 500 } else { 1000 };
    let wait = step - position % step + 30;
    Some(std::time::Duration::from_millis(u64::from(wait.max(50))))
}

#[cfg(test)]
mod title_color_tests {
    use super::title_color;
    use egui::Color32;

    /// Sugarcoat colours the bar's title near white for its dark glass card
    /// round the words; its bar's own fill, a light pink, reads as too pale
    /// for it. TIDAL draws the words white on the card, and so does
    /// Tidalfast now that it draws the card: before, the light words gave
    /// way to the app's dark text. With no card drawn the pale words still
    /// give way.
    #[test]
    fn the_title_keeps_the_themes_colour_over_the_themes_card() {
        let words = Color32::from_rgb(255, 251, 237);
        let bar = || Color32::from_rgba_unmultiplied(255, 156, 194, 163);
        let window = Color32::from_rgb(250, 230, 238);
        let native = Color32::from_rgb(20, 20, 20);
        assert_eq!(title_color(Some(words), true, bar, window, native), words);
        assert_eq!(title_color(Some(words), false, bar, window, native), native);
        assert_eq!(title_color(None, true, bar, window, native), native);
    }
}

#[cfg(test)]
mod progress_step_tests {
    use super::progress_step_wait;

    /// A long track redraws its bar once a second, a short one twice, on
    /// the clock's half and whole seconds.
    #[test]
    fn the_bar_redraws_when_its_fill_moves_a_pixel() {
        let ms = |position, duration, pixels| {
            progress_step_wait(position, duration, pixels).map(|wait| wait.as_millis())
        };
        assert_eq!(ms(0, 3_600_000, 704.0), Some(1_030), "an hour-long mix");
        assert_eq!(
            ms(0, 60_000, 1_408.0),
            Some(530),
            "never above twice a second"
        );
        // 704 px over 352 s is 500 ms a pixel; 100 ms in, 400 ms remain.
        assert_eq!(ms(100, 352_000, 704.0), Some(430));
        assert_eq!(ms(0, 0, 704.0), None, "no length, nothing to move");
        assert_eq!(
            ms(352_000, 352_000, 704.0),
            None,
            "at the end it stands still"
        );
    }
}

#[cfg(test)]
mod plugin_item_tests {
    use super::*;
    use crate::api::models::ArtistRef;
    use crate::luna::dom::{DomOverlay, HostOverride, Style};

    /// SongReleaseDate puts the date after the title: the heart sits past it,
    /// not on it.
    #[test]
    fn the_heart_clears_what_plugins_put_after_the_title() {
        assert_eq!(words_width(100.0, 60.0, 0.0, 300.0), 100.0, "no plugin");
        assert_eq!(
            words_width(100.0, 60.0, 170.0, 300.0),
            170.0,
            "a date after"
        );
        assert_eq!(
            words_width(100.0, 60.0, 400.0, 300.0),
            300.0,
            "within the room"
        );
    }

    fn artist(name: &str) -> ArtistRef {
        ArtistRef {
            id: Some("1".into()),
            name: name.into(),
            uri: None,
            picture: None,
        }
    }

    fn hidden() -> HostOverride {
        HostOverride {
            style: Style {
                display: Some("none".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        }
    }

    /// AltPlay hides TIDAL's artist links and writes its own text beside
    /// them: the links are not drawn, and one hidden link of two still is.
    #[test]
    fn a_plugin_that_hides_every_artist_link_replaces_the_line() {
        let artists = [artist("A"), artist("B")];
        let mut overlay = DomOverlay::default();
        overlay
            .hosts
            .insert("footer-artist-name:0".into(), hidden());
        plugin_dom::test_overlay(Some(overlay.clone()));
        assert!(!artists_hidden(&artists), "one of two");
        overlay
            .hosts
            .insert("footer-artist-name:1".into(), hidden());
        plugin_dom::test_overlay(Some(overlay));
        assert!(artists_hidden(&artists));
        assert!(!artists_hidden(&[]), "no links, nothing to replace");
        plugin_dom::test_overlay(None);
    }

    /// The picture a plugin put on the cover element.
    /// tidal-genres sets `display: flex !important` on `track-info`; over the
    /// now-playing view TIDAL's words then start 10 points further left (30
    /// from the window's edge, not 40). Without it they stay where they were.
    #[test]
    fn a_flex_track_info_moves_the_words_left_over_now_playing() {
        plugin_dom::test_overlay(Some(DomOverlay::default()));
        assert_eq!(now_playing_text_inset(), NOW_PLAYING_TEXT_INSET);
        let mut overlay = DomOverlay::default();
        overlay.hosts.insert(
            keys::TRACK_INFO.into(),
            HostOverride {
                style: crate::luna::dom::Style {
                    display: Some("flex !important".into()),
                    ..Default::default()
                },
                ..HostOverride::default()
            },
        );
        plugin_dom::test_overlay(Some(overlay));
        let inset = now_playing_text_inset();
        plugin_dom::test_overlay(None);
        assert_eq!(inset, NOW_PLAYING_TEXT_INSET - 10.0);
    }

    #[test]
    fn the_cover_source_a_plugin_set_is_read() {
        let mut overlay = DomOverlay::default();
        overlay.hosts.insert(
            "cover-img".into(),
            HostOverride {
                attrs: vec![("src".into(), "http://127.0.0.1:1/cover.png".into())],
                ..HostOverride::default()
            },
        );
        plugin_dom::test_overlay(Some(overlay));
        assert_eq!(
            plugin_dom::attr("cover-img", "src").as_deref(),
            Some("http://127.0.0.1:1/cover.png")
        );
        assert_eq!(plugin_dom::attr("cover-img", "alt"), None);
        plugin_dom::test_overlay(None);
    }
}

#[cfg(test)]
mod narrow_tests {
    use super::*;
    use crate::luna::dom::{DomOverlay, Injected, VNode};

    fn chip(id: u64, text: &str) -> VNode {
        VNode {
            id,
            tag: "button".into(),
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some(text.into()),
                ..VNode::default()
            }],
            listens: vec!["click".into()],
            ..VNode::default()
        }
    }

    /// Plugin items as a profile with many Luna plugins has them: a genre
    /// chip after the title, star ratings and an Up Next card after the
    /// heart, a total-play-time pill and a button on the right.
    const MARKS: [&str; 5] = [
        "GENRE-Hip-Hop/Rap",
        "STARS-STARS-STARS",
        "UPNEXT-CARD-WITH-A-TITLE",
        "TOTAL-00:09:34",
        "PLUGIN-BUTTON",
    ];

    fn overlay() -> DomOverlay {
        let at = |anchor: &str, position, id, text: &str| Injected {
            anchor: anchor.into(),
            position,
            nodes: vec![chip(id, text)],
        };
        DomOverlay {
            version: 1,
            injected: vec![
                at(keys::TITLE, Position::Append, 1, MARKS[0]),
                at(keys::ACTIONS, Position::Append, 2, MARKS[1]),
                at(keys::TRACK_INFO, Position::Append, 3, MARKS[2]),
                at(keys::UTILITY, Position::Append, 4, MARKS[3]),
                at(keys::UTILITY_BUTTONS, Position::Append, 5, MARKS[4]),
            ],
            ..DomOverlay::default()
        }
    }

    fn app() -> App {
        let root = crate::paths::unique_test_dir("narrow-bar-test");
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
        app.reveal_theme_changes = false;
        app
    }

    /// Every text drawn in a window `width` wide once the bar has settled.
    fn settled(ctx: &egui::Context, app: &mut App, width: f32) -> Vec<(String, Rect)> {
        fn texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
                egui::epaint::Shape::Text(text) => out.push((
                    text.galley.text().to_string(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for _ in 0..6 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(app, ui),
            );
            output.textures_delta.clear();
            crate::ui::plugin_dom::end_frame(ctx);
            found.clear();
            for clipped in &output.shapes {
                texts(&clipped.shape, &mut found);
            }
        }
        found
    }

    /// Where each plugin item is drawn in a bar `width` wide, if it is.
    fn drawn(ctx: &egui::Context, app: &mut App, width: f32) -> Vec<(&'static str, Rect)> {
        let found = settled(ctx, app, width);
        MARKS
            .into_iter()
            .filter_map(|mark| {
                found
                    .iter()
                    .find(|(text, _)| text.contains(mark))
                    .map(|(_, rect)| (mark, *rect))
            })
            .collect()
    }

    fn setup() -> (egui::Context, App) {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut app = app();
        app.attach(&ctx);
        // Finished frames: each one shows where its animations end.
        app.motion.force(true);
        crate::motion::apply(&ctx, true);
        crate::demo::populate(&mut app);
        crate::ui::plugin_dom::test_overlay(Some(overlay()));
        (ctx, app)
    }

    /// At a narrow width the plugin items beside the track info and the
    /// utility buttons were drawn over the transport's buttons and the seek
    /// bar. Now the transport keeps its place: every item that is drawn is
    /// clear of it (the bar's middle, 108 points either side), and what
    /// does not fit is left out whole. A wide bar draws them all.
    #[test]
    fn plugin_items_never_cover_the_transport_of_a_narrow_bar() {
        let (ctx, mut app) = setup();
        let wide = drawn(&ctx, &mut app, 2000.0);
        let names: Vec<&str> = wide.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, MARKS, "a wide bar draws every plugin item");
        for width in [760.0, 820.0, 900.0] {
            let middle = width / 2.0;
            let narrow = drawn(&ctx, &mut app, width);
            for (name, rect) in &narrow {
                let left_side = *name != MARKS[3] && *name != MARKS[4];
                if left_side {
                    assert!(
                        rect.right() <= middle - 108.0,
                        "{name} at {width}: {rect:?} runs into the transport"
                    );
                } else {
                    assert!(
                        rect.left() >= middle + 108.0,
                        "{name} at {width}: {rect:?} runs into the transport"
                    );
                }
            }
            if width == 760.0 {
                let shown: Vec<&str> = narrow.iter().map(|(name, _)| *name).collect();
                assert!(
                    !shown.contains(&MARKS[2]),
                    "the Up Next card does not fit: {shown:?}"
                );
            }
        }
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// A plugin's `click()` on TIDAL's "..." in the bar
    /// (`[data-test=footer-context-menu]`) opens its menu, as in TIDAL:
    /// right-click-context-menu clicks it when the track info is
    /// right-clicked. The click reached nothing.
    #[test]
    fn a_script_click_on_the_bars_more_button_opens_its_menu() {
        let (ctx, mut app) = setup();
        let menu = |found: &[(String, Rect)]| found.iter().any(|(t, _)| t == "Go to album");
        let before = menu(&settled(&ctx, &mut app, 1600.0));
        crate::ui::plugin_dom::test_click(keys::TRACK_MORE);
        let after = menu(&settled(&ctx, &mut app, 1600.0));
        crate::ui::plugin_dom::test_overlay(None);
        assert_eq!((before, after), (false, true));
    }

    /// The bar's menus stay open under a click on what a plugin put in
    /// them, as a song row's menu does: the plugin closes it, or tells there
    /// how it goes. They closed.
    #[test]
    fn a_click_on_a_plugins_row_leaves_the_bars_menus_open() {
        let (ctx, mut app) = setup();
        let mut o = overlay();
        o.injected.push(Injected {
            anchor: "contextmenu:0:li".into(),
            position: Position::After,
            nodes: vec![chip(9, "PLUGIN-ROW")],
        });
        crate::ui::plugin_dom::test_overlay(Some(o));
        let click = |app: &mut App, at: egui::Pos2, button| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![egui::Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
            ] {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 820.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| crate::ui::show(app, ui),
                );
                output.textures_delta.clear();
                crate::ui::plugin_dom::end_frame(&ctx);
            }
        };
        let title = app.now_playing().expect("the demo plays a song").title;
        let mut open = Vec::new();
        for by_button in [true, false] {
            let bar = settled(&ctx, &mut app, 1600.0);
            if by_button {
                crate::ui::plugin_dom::test_click(keys::TRACK_MORE);
            } else {
                let (_, at) = bar
                    .iter()
                    .find(|(t, r)| *t == title && r.min.y > 700.0)
                    .expect("the title in the bar");
                click(&mut app, at.center(), egui::PointerButton::Secondary);
            }
            let menu = settled(&ctx, &mut app, 1600.0);
            let (_, row) = menu
                .iter()
                .find(|(t, _)| t.contains("PLUGIN-ROW"))
                .expect("the plugin's row in the menu");
            click(&mut app, row.center(), egui::PointerButton::Primary);
            let after = settled(&ctx, &mut app, 1600.0);
            open.push(after.iter().any(|(t, _)| t == "Go to album"));
            egui::Popup::close_all(&ctx);
        }
        crate::ui::plugin_dom::test_overlay(None);
        assert_eq!(open, [true, true], "opened by the button, by a right-click");
    }

    /// tidal-genres puts its badge after the heart and "..." row
    /// (`div._actions_`), its next sibling in `_trackContent_`: TIDAL shows
    /// it right of the "...", before what follows the track info. It was
    /// never drawn.
    #[test]
    fn what_follows_the_heart_row_in_the_track_content_is_drawn_after_it() {
        let (ctx, mut app) = setup();
        let mut o = overlay();
        o.injected.push(Injected {
            anchor: keys::TRACK_CONTENT.into(),
            position: Position::Append,
            nodes: vec![chip(9, "GENRE-BADGE")],
        });
        crate::ui::plugin_dom::test_overlay(Some(o));
        let found = settled(&ctx, &mut app, 2000.0);
        let at = |mark: &str| {
            found
                .iter()
                .find(|(text, _)| text.contains(mark))
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("{mark} is drawn"))
        };
        let (stars, badge) = (at(MARKS[1]), at("GENRE-BADGE"));
        assert!(badge.left() >= stars.right(), "{badge:?} after {stars:?}");
        // What follows the track info comes after it, when it fits.
        if let Some((_, next)) = found.iter().find(|(text, _)| text.contains(MARKS[2])) {
            assert!(next.left() >= badge.right(), "{next:?} after {badge:?}");
        }
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// The source line under the artists ("Late night focus") lost the
    /// bottom of its letters: the words' box was 52 points, less than the
    /// title, the artists and the source line take, and it clips what it
    /// holds, so a "g" or "y" was cut ("Lana Del Rey" read "Rev"). Each of
    /// the three lines is drawn whole.
    #[test]
    fn the_track_info_lines_are_drawn_whole() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        let source = app.playing_from().expect("the demo plays from a source");
        let mut found = Vec::new();
        for _ in 0..4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1240.0, 800.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(&mut app, ui),
            );
            output.textures_delta.clear();
            found.clear();
            for clipped in &output.shapes {
                if let egui::epaint::Shape::Text(text) = &clipped.shape {
                    found.push((
                        text.galley.text().to_string(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                        clipped.clip_rect,
                    ));
                }
            }
        }
        let (_, rect, clip) = found
            .iter()
            .find(|(text, rect, _)| *text == source.name && rect.top() > 700.0)
            .expect("the source line is drawn");
        assert!(
            rect.bottom() <= clip.bottom() + 0.01 && rect.top() >= clip.top() - 0.01,
            "{:?} is cut by {clip:?}: {rect:?}",
            source.name
        );
    }

    /// TIDAL 2.46.0 lays the bar's words in line boxes (its
    /// `_titleArtistStack_`, 64 points centred in the bar: the title's 22,
    /// the artists' 20 and the source's 2 + 18, 1 apart), so their glyph
    /// rows' middles lie 22 above the bar's middle, 2 below it and 23
    /// below it (TIDAL's captured bar replayed in Chromium in Tidalfast's
    /// face). Tidalfast stacked the glyph rows 2 apart in a 54-point box:
    /// the title 4 points low and the source line 4 high.
    #[test]
    fn the_track_infos_lines_lie_in_tidals_line_boxes() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        let source = app.playing_from().expect("the demo plays from a source");
        let now = app.now_playing().expect("the demo plays a song");
        let height = 820.0;
        let found = settled(&ctx, &mut app, 1240.0);
        let middle = |text: &str| {
            found
                .iter()
                .find(|(t, rect)| t == text && rect.top() > height - 88.0)
                .unwrap_or_else(|| panic!("{text:?} is not in the bar"))
                .1
                .center()
                .y
        };
        let bar = height - 44.0;
        let artist = now
            .artists
            .first()
            .map_or(now.subtitle.clone(), |a| a.name.clone());
        for (text, want) in [
            (now.title.as_str(), bar - 22.0),
            (artist.as_str(), bar + 2.0),
            (source.name.as_str(), bar + 23.0),
        ] {
            let got = middle(text);
            assert!(
                (got - want).abs() <= 0.5,
                "{text:?}: its row's middle at {got}, TIDAL's at {want}"
            );
        }
    }

    /// CatJam appends its cat to the bar's cover. While the now-playing view
    /// is up the bar leaves its cover out and the words move to its place,
    /// but the cat stayed, pale over the title and the artists. What is in
    /// the cover now goes with it.
    #[test]
    fn what_a_plugin_put_in_the_cover_goes_with_it_under_now_playing() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: keys::COVER.into(),
                position: Position::Append,
                nodes: vec![chip(1, "CAT-OVER-THE-COVER")],
            }],
            ..DomOverlay::default()
        }));
        let drawn = |app: &mut App| {
            settled(&ctx, app, 1240.0)
                .iter()
                .any(|(text, _)| text.contains("CAT-OVER-THE-COVER"))
        };
        assert!(drawn(&mut app), "on the cover");
        app.now_playing_view = true;
        assert!(
            !drawn(&mut app),
            "the cover is left out, and the cat with it"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// The now-playing view sliding up or down (`now_playing_sliding`) is
    /// shown only above the player bar. Its panel set its own clip, so its
    /// cover was drawn over the bar while it slid.
    #[test]
    fn the_sliding_now_playing_view_stays_above_the_bar() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        let bar_top = 800.0 - 88.0;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1240.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    let window = ui.max_rect();
                    let above = Rect::from_min_max(window.min, pos2(window.right(), bar_top));
                    crate::ui::now_playing_sliding(&mut app, ui, window, above, 300.0);
                },
            );
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        assert!(!shapes.is_empty());
        for s in &shapes {
            // Nothing to see: the panel's empty frame.
            let invisible = match &s.shape {
                egui::epaint::Shape::Noop => true,
                egui::epaint::Shape::Rect(r) => r.fill.a() == 0 && r.stroke.is_empty(),
                _ => false,
            };
            if invisible {
                continue;
            }
            assert!(
                s.clip_rect.bottom() <= bar_top + 0.5 && s.clip_rect.top() >= 300.0 - 0.5,
                "drawn past the view's visible part: {:?} {}",
                s.clip_rect,
                format!("{:?}", s.shape)
                    .chars()
                    .take(300)
                    .collect::<String>()
            );
        }
    }

    /// TIDAL's play queue floats over the now-playing view. Once the view
    /// is up it does here too, but while it slid in or out its header and
    /// cover were drawn over the queue (the view's layer was on top of every
    /// floating panel).
    #[test]
    fn the_queue_floats_over_the_sliding_now_playing_view() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        app.show_queue_panel = true;
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1240.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    let window = ui.max_rect();
                    let above = Rect::from_min_max(window.min, pos2(window.right(), 712.0));
                    crate::ui::now_playing_sliding(&mut app, ui, window, above, 300.0);
                    crate::ui::queue::floating_panel(&mut app, ui);
                },
            );
            output.textures_delta.clear();
        }
        let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
        let at = |layer: egui::LayerId| order.iter().position(|l| *l == layer);
        let view = at(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("now-playing-sliding"),
        ));
        let queue = at(crate::ui::queue::floating_layer());
        assert!(
            matches!((view, queue), (Some(v), Some(q)) if q > v),
            "the view at {view:?}, the queue at {queue:?} (top is last)"
        );
    }

    /// radiant-lyrics floats the bar 10 points off the window's edges. In
    /// TIDAL the page runs on under it to the window's bottom (it shows in
    /// the gaps round the bar); Tidalfast ended the page above the bar. The
    /// page is now drawn down to the bottom, the bar over it.
    #[test]
    fn the_page_runs_on_under_a_floating_bar() {
        let (ctx, mut app) = setup();
        let mut hosts = std::collections::BTreeMap::new();
        hosts.insert(
            keys::FOOTER.to_string(),
            crate::luna::dom::HostOverride {
                style: crate::luna::dom::Style {
                    bottom: Some("10px".into()),
                    left: Some("10px".into()),
                    right: Some("10px".into()),
                    width: Some("calc(100% - 20px)".into()),
                    border_radius: Some("5px".into()),
                    background_color: Some("rgba(0, 0, 0, 0.5)".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 3,
            ..DomOverlay::default()
        }));
        let above = page_bottom(&ctx, &mut app);
        assert!(
            above > 0.0 && above <= 820.0 - theme::PLAYER_BAR_HEIGHT + 0.5,
            "{above}"
        );
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 4,
            hosts: hosts.into(),
            ..DomOverlay::default()
        }));
        assert!(page_runs_under(&ctx));
        let under = page_bottom(&ctx, &mut app);
        assert!(
            (under - 820.0).abs() < 0.5,
            "the page reaches the window's bottom: {under}"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// How far down the page's words may be drawn: the clip of the shelves'
    /// headings, in a 1400 by 820 window.
    fn page_bottom(ctx: &egui::Context, app: &mut App) -> f32 {
        let mut bottom = 0.0f32;
        for _ in 0..4 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(app, ui),
            );
            out.textures_delta.clear();
            bottom = out
                .shapes
                .iter()
                .filter(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == "Recently played"))
                .map(|c| c.clip_rect.bottom())
                .fold(0.0, f32::max);
        }
        bottom
    }

    /// The bar's usual top line went over the one a theme gives the bar.
    #[test]
    fn a_themes_own_top_line_is_the_one_that_shows() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        let css = "body, #main { background: #101010; }
             #footerPlayer { background: #181818; border-top: 1px solid #cc4400; }";
        let (theme, _) =
            crate::native_theme::importer::import_css("t".into(), "T".into(), None, None, css);
        let resolved = crate::native_theme::resolve(&theme, true, 1).unwrap();
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 820.0))),
                ..Default::default()
            },
            |ui| show(&mut app, ui),
        );
        crate::native_theme::clear();
        out.textures_delta.clear();
        let mut lines = Vec::new();
        for c in &out.shapes {
            crate::ui::theme_edges_tests::lines(&c.shape, &mut lines);
        }
        lines.retain(|(r, _)| r.width() > 1000.0 && r.height() < 2.0);
        let colors: Vec<Color32> = lines.into_iter().map(|(_, color)| color).collect();
        assert_eq!(colors, [Color32::from_rgb(0xcc, 0x44, 0)]);
    }

    /// A see-through bar on the window's edge that filters what lies under
    /// it has the page there, as TIDAL's fixed bar has: it stopped above
    /// the bar, and the filter had only the window's colour to blur.
    #[test]
    fn the_page_runs_on_under_a_bar_that_filters_it() {
        let _drawn = crate::ui::backdrop::force(true);
        let (ctx, mut app) = setup();
        let mut hosts = std::collections::BTreeMap::new();
        hosts.insert(
            keys::FOOTER.to_string(),
            crate::luna::dom::HostOverride {
                style: crate::luna::dom::Style {
                    background_color: Some("rgba(10, 20, 30, 0.25)".into()),
                    ..Default::default()
                },
                after: Some(crate::luna::dom::Style {
                    background_color: Some("transparent".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 5,
            hosts: hosts.into(),
            ..DomOverlay::default()
        }));
        let under = page_bottom(&ctx, &mut app);
        crate::ui::plugin_dom::test_overlay(None);
        assert!(
            (under - 820.0).abs() < 0.5,
            "the page reaches the window's bottom: {under}"
        );
    }

    /// The same under a `backdrop-filter` the theme sets on the bar itself
    /// (TidalCustomTheme's): the page's gradient goes on under it in TIDAL
    /// and ended flat here, at the bar's top.
    #[test]
    fn the_page_runs_on_under_a_bar_with_a_filter_of_its_own() {
        let _drawn = crate::ui::backdrop::force(true);
        let (ctx, mut app) = setup();
        let mut hosts = std::collections::BTreeMap::new();
        hosts.insert(
            keys::FOOTER.to_string(),
            crate::luna::dom::HostOverride {
                style: crate::luna::dom::Style {
                    background_color: Some("rgba(10, 20, 30, 0.25)".into()),
                    backdrop_filter: Some("blur(9px)".into()),
                    ..Default::default()
                },
                after: Some(crate::luna::dom::Style {
                    background_image: Some("none".into()),
                    backdrop_filter: Some("none".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 5,
            hosts: hosts.into(),
            ..DomOverlay::default()
        }));
        let under = page_bottom(&ctx, &mut app);
        let frame = ctx.run_ui(egui::RawInput::default(), |ui| show(&mut app, ui));
        crate::ui::plugin_dom::test_overlay(None);
        assert!(
            (under - 820.0).abs() < 0.5,
            "the page reaches the window's bottom: {under}"
        );
        // TIDAL's shade goes on over the bar's own fill, darker to its foot.
        let mut frame = frame;
        frame.textures_delta.clear();
        let shade = frame.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Mesh(m) if m.vertices.len() == 4 && m.vertices[0].color.r() == 0 => {
                Some((m.vertices[0].color.a(), m.vertices[2].color.a()))
            }
            _ => None,
        });
        assert!(
            shade.is_some_and(|(top, foot)| top > 0 && foot > top),
            "{shade:?}"
        );
    }

    /// up-next's card at the end of the track info, which in a narrowing
    /// window ran on into the centre over the seek row's start time. Now
    /// the title gives it room (TIDAL's flex row shrinks the words) and it
    /// ends before that time, or is left out whole; a wide bar keeps the
    /// whole title.
    #[test]
    fn the_up_next_card_never_covers_the_start_time() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 2,
            injected: vec![Injected {
                anchor: keys::TRACK_INFO.into(),
                position: Position::Append,
                nodes: vec![chip(3, MARKS[2])],
            }],
            ..DomOverlay::default()
        }));
        let title = app.now_playing().expect("the demo plays a song").title;
        // How wide the bar's title is drawn (an elided label keeps its text
        // and draws narrower).
        let title_width = |found: &[(String, Rect)]| {
            found
                .iter()
                .find(|(text, rect)| text == &title && rect.top() > 700.0)
                .map(|(_, rect)| rect.width())
                .expect("the bar's title")
        };
        let whole = title_width(&settled(&ctx, &mut app, 2400.0));
        let mut shown_narrowed = false;
        for width in (1000..=1600).step_by(25).map(|w| w as f32) {
            let found = settled(&ctx, &mut app, width);
            let start = found
                .iter()
                .filter(|(text, rect)| {
                    rect.top() > 700.0
                        && text.split(':').count() == 2
                        && text
                            .split(':')
                            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                })
                .map(|(_, rect)| *rect)
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .expect("the start time");
            if let Some((_, card)) = found.iter().find(|(text, _)| text.contains(MARKS[2])) {
                assert!(
                    card.right() <= start.left(),
                    "at {width}: the card {card:?} covers the start time {start:?}"
                );
                if title_width(&found) < whole - 1.0 {
                    shown_narrowed = true;
                }
            }
            if width >= 1600.0 {
                assert!(
                    title_width(&found) >= whole - 0.5,
                    "a wide bar keeps the whole title"
                );
            }
        }
        assert!(shown_narrowed, "somewhere the title made room for the card");
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// What plugins add after the heart on its own row (star ratings, a
    /// genre chip) only has to clear the transport: the seek row's start
    /// time lies below that row. Only a card as tall as the bar (up-next's)
    /// has to end before that time, and one left out because it does not
    /// fit takes no room. With star ratings and a genre chip the title was
    /// cut to its first letters ("Bl…") in a wide window, with the room
    /// beside them empty.
    #[test]
    fn items_after_the_heart_leave_the_title_whole_where_they_fit() {
        let (ctx, mut app) = setup();
        let title = app.now_playing().expect("the demo plays a song").title;
        let title_width = |found: &[(String, Rect)]| {
            found
                .iter()
                .find(|(text, rect)| text == &title && rect.top() > 700.0)
                .map(|(_, rect)| rect.width())
                .expect("the bar's title")
        };
        let at = |anchor: &str, id, text: &str| Injected {
            anchor: anchor.into(),
            position: Position::Append,
            nodes: vec![chip(id, text)],
        };
        let wide_card = "UPNEXT-A-CARD-FAR-TOO-WIDE-FOR-ANY-BAR-".repeat(4);
        let items = |card: bool| {
            let mut injected = vec![
                at(keys::ACTIONS, 2, MARKS[1]),
                at(keys::TRACK_CONTENT, 6, MARKS[0]),
            ];
            if card {
                injected.push(at(keys::TRACK_INFO, 3, &wide_card));
            }
            DomOverlay {
                version: if card { 4 } else { 3 },
                injected,
                ..DomOverlay::default()
            }
        };
        for width in [1600.0, 2000.0] {
            crate::ui::plugin_dom::test_overlay(None);
            let whole = title_width(&settled(&ctx, &mut app, width));
            for card in [false, true] {
                crate::ui::plugin_dom::test_overlay(Some(items(card)));
                let found = settled(&ctx, &mut app, width);
                assert!(
                    !found.iter().any(|(text, _)| text.contains("UPNEXT-A-CARD")),
                    "at {width}: the card does not fit and is left out"
                );
                for mark in [MARKS[0], MARKS[1]] {
                    assert!(
                        found.iter().any(|(text, _)| text.contains(mark)),
                        "at {width}: {mark} is drawn"
                    );
                }
                let shown = title_width(&found);
                assert!(
                    shown >= whole - 0.5,
                    "at {width} (card {card}): the title is {shown} wide, {whole} whole"
                );
            }
        }
        // A narrower bar: a chip that is left out takes no room either.
        // The stars alone set what the title keeps.
        let wide_chip = "GENRE-A-CHIP-TOO-WIDE-FOR-THIS-BAR-".repeat(3);
        for width in [1100.0, 1200.0] {
            crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
                version: 5,
                injected: vec![at(keys::ACTIONS, 2, MARKS[1])],
                ..DomOverlay::default()
            }));
            let stars_only = title_width(&settled(&ctx, &mut app, width));
            crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
                version: 6,
                injected: vec![
                    at(keys::ACTIONS, 2, MARKS[1]),
                    at(keys::TRACK_CONTENT, 6, &wide_chip),
                ],
                ..DomOverlay::default()
            }));
            let found = settled(&ctx, &mut app, width);
            assert!(
                !found.iter().any(|(text, _)| text.contains("GENRE-A-CHIP")),
                "at {width}: the chip does not fit and is left out"
            );
            let shown = title_width(&found);
            assert!(
                shown >= stars_only - 0.5,
                "at {width}: the title is {shown} wide, {stars_only} with the stars alone"
            );
        }
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// Multiple inline plugin chips appended to the title, actions,
    /// track-content, and track-info anchors must never crush the native
    /// track title down to a few characters.
    #[test]
    fn inline_plugin_chips_keep_the_title_readable() {
        let (ctx, mut app) = setup();
        // Match a real short-titled song + source line (as in r2-batchA-album).
        app.local_ready = true;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:change".into(),
            title: "Change".into(),
            artists: vec![crate::api::models::ArtistRef {
                id: Some("1".into()),
                name: "NF".into(),
                ..Default::default()
            }],
            album: "The Search".into(),
            album_uri: Some("tidal:album:alb0".into()),
            duration_ms: 234_000,
            ..Default::default()
        });
        app.local.context_uri = Some("tidal:album:alb0".into());
        app.local.playback = crate::player::Playback::Playing;
        let at = |anchor: &str, id, text: &str| Injected {
            anchor: anchor.into(),
            position: Position::Append,
            nodes: vec![chip(id, text)],
        };
        crate::ui::plugin_dom::test_overlay(None);
        let whole_width = settled(&ctx, &mut app, 1454.0)
            .iter()
            .find(|(text, rect)| text == "Change" && rect.top() > 700.0)
            .map(|(_, rect)| rect.width())
            .expect("untruncated title width");

        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 7,
            injected: vec![
                at(keys::TITLE, 1, "26-07-2019"),
                at(keys::TRACK_CONTENT, 2, "Hip Hop"),
                at(keys::TRACK_INFO, 3, "Up Next: My Stress - NF"),
            ],
            ..DomOverlay::default()
        }));
        let found = settled(&ctx, &mut app, 1454.0);
        let drawn_width = found
            .iter()
            .find(|(text, rect)| text == "Change" && rect.top() > 700.0)
            .map(|(_, rect)| rect.width())
            .expect("title is drawn in player bar");
        assert!(
            drawn_width >= whole_width - 0.5,
            "short title 'Change' should not be crushed (drawn {drawn_width}, whole {whole_width})"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// OneClickLyrics puts its button before `_sliderContainer_`, which in
    /// TIDAL 2.46.0's document follows the sound output: TIDAL draws it
    /// between the sound output and the speaker, and what follows the queue
    /// button between it and the sound output.
    #[test]
    fn an_item_before_the_speaker_sits_after_the_sound_output() {
        let (ctx, mut app) = setup();
        let at = |anchor: &str, position, id, text: &str| Injected {
            anchor: anchor.into(),
            position,
            nodes: vec![chip(id, text)],
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 2,
            injected: vec![
                at(keys::QUEUE, Position::After, 11, "AFTER-QUEUE"),
                at(keys::SOUND_OUTPUT, Position::After, 12, "AFTER-OUTPUT"),
                at(keys::SLIDER, Position::After, 13, "AFTER-SLIDER"),
            ],
            ..DomOverlay::default()
        }));
        let found = settled(&ctx, &mut app, 2000.0);
        let x = |mark: &str| {
            found
                .iter()
                .find(|(text, _)| text.contains(mark))
                .map(|(_, rect)| rect.center().x)
                .unwrap_or_else(|| panic!("{mark} is not drawn"))
        };
        assert!(
            x("AFTER-QUEUE") < x("AFTER-OUTPUT") && x("AFTER-OUTPUT") < x("AFTER-SLIDER"),
            "after the queue {}, after the sound output {}, after the slider {}",
            x("AFTER-QUEUE"),
            x("AFTER-OUTPUT"),
            x("AFTER-SLIDER")
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// OneClickLyrics opens now playing on its Lyrics tab with
    /// `#footerPlayer.click()` and a click on the Lyrics toggle, which in
    /// TIDAL 2.46.0 is the view's Lyrics tab (the bar has none); with the
    /// tab shown, a click on the bar closes the view.
    #[test]
    fn plugin_clicks_on_the_bar_and_the_lyrics_toggle_open_the_lyrics() {
        let (ctx, mut app) = setup();
        let frame = |ctx: &egui::Context, app: &mut App| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(app, ui),
            );
            output.textures_delta.clear();
        };
        frame(&ctx, &mut app);
        app.actions.clear();
        crate::ui::plugin_dom::test_click(keys::FOOTER);
        frame(&ctx, &mut app);
        let lyrics = crate::model::NowPlayingTab::Lyrics;
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::ToggleNowPlaying)),
            "the bar's click opens now playing"
        );
        app.actions.clear();
        app.now_playing_view = true;
        app.now_playing_tab = None;
        // Words on their way: the view has its Lyrics tab.
        app.lyrics = crate::model::Loadable::Loading;
        frame(&ctx, &mut app);
        crate::ui::plugin_dom::test_click(&keys::now_playing_tab("lyrics"));
        frame(&ctx, &mut app);
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::SetNowPlayingTab(Some(t)) if *t == lyrics)),
            "the toggle's click opens the Lyrics tab"
        );
        // Shown: the toggle's click leaves the tab.
        app.actions.clear();
        app.now_playing_view = true;
        app.now_playing_tab = Some(lyrics);
        frame(&ctx, &mut app);
        crate::ui::plugin_dom::test_click(&keys::now_playing_tab("lyrics"));
        frame(&ctx, &mut app);
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, Action::SetNowPlayingTab(None))),
            "the toggle's click leaves the Lyrics tab"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// TIDAL's seek bar is wide, about 37 % of a 2000-point window, whatever
    /// plugins add beside the track info and the utility buttons: they used
    /// to widen the sides until the bar was left 200 points. The items that
    /// do not fit leave instead.
    #[test]
    fn plugin_items_leave_the_seek_bar_its_width() {
        let (ctx, mut app) = setup();
        let found = settled(&ctx, &mut app, 2000.0);
        // The progress row's two times: minutes and seconds in the bar's
        // lower line.
        let mut times: Vec<Rect> = found
            .iter()
            .filter(|(text, rect)| {
                rect.top() > 700.0
                    && text.split_once(':').is_some_and(|(minutes, seconds)| {
                        minutes.parse::<u32>().is_ok()
                            && seconds.len() == 2
                            && seconds.parse::<u32>().is_ok()
                    })
            })
            .map(|(_, rect)| *rect)
            .collect();
        times.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert_eq!(times.len(), 2, "the bar's two times: {times:?}");
        // The times sit 8 points off the bar's ends, in 40-point cells.
        let seek = times[1].left() - 16.0 - (times[0].left() + 40.0);
        assert!(
            seek >= 0.33 * 2000.0,
            "the seek bar is {seek} points wide in a 2000-point window"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// Resizing across the limits leaves items out in a fixed order, each
    /// once: sweeping down then up shows the same items at each width, and
    /// an item that has gone does not come back until the window widens.
    #[test]
    fn items_leave_a_shrinking_bar_once_and_in_the_same_order() {
        let (ctx, mut app) = setup();
        let widths: Vec<f32> = (0..=26).map(|i| 2000.0 - 50.0 * i as f32).collect();
        let down: Vec<Vec<&str>> = widths
            .iter()
            .map(|w| {
                drawn(&ctx, &mut app, *w)
                    .into_iter()
                    .map(|(n, _)| n)
                    .collect()
            })
            .collect();
        let up: Vec<Vec<&str>> = widths
            .iter()
            .rev()
            .map(|w| {
                drawn(&ctx, &mut app, *w)
                    .into_iter()
                    .map(|(n, _)| n)
                    .collect()
            })
            .collect();
        for (i, width) in widths.iter().enumerate() {
            assert_eq!(
                down[i],
                up[widths.len() - 1 - i],
                "the same items at {width} on the way down and up"
            );
        }
        assert_eq!(down[0], MARKS, "every item at the widest");
        assert!(
            down.last().is_some_and(|last| last.len() < MARKS.len()),
            "items are left out at the narrowest: {down:?}"
        );
        // At 992 TIDAL's rules close the gaps and leave out the "…" and the
        // badge, at 768 the cover, which gives room back: the order holds
        // on each side of those.
        for pair in widths.iter().zip(&down).collect::<Vec<_>>().windows(2) {
            let [(wider, before), (narrower, after)] = pair else {
                continue;
            };
            if [992.0, 768.0]
                .iter()
                .any(|at| **wider > *at && **narrower <= *at)
            {
                continue;
            }
            assert!(
                after.iter().all(|name| before.contains(name)),
                "an item came back as the bar narrowed: {pair:?}"
            );
        }
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// A plugin's text before the queue button goes before the quality
    /// pill, which is TIDAL's own: in a bar with room for one of them, the
    /// pill stays. (At 992 and under TIDAL leaves the pill out itself.)
    #[test]
    fn plugin_text_leaves_a_narrowing_bar_before_the_quality_pill() {
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: keys::UTILITY_BUTTONS.into(),
                position: Position::Prepend,
                nodes: vec![chip(9, "TOTAL-00:09:34")],
            }],
            ..DomOverlay::default()
        }));
        crate::demo::apply_flags(&mut app, Some("home"), Some("quality-pill"));
        let mut only_pill = false;
        for width in (1000..=1500).step_by(10) {
            let found = settled(&ctx, &mut app, width as f32);
            let has = |s: &str| found.iter().any(|(text, _)| text.contains(s));
            let (pill, text) = (has("16-bit"), has("TOTAL-00:09:34"));
            assert!(pill || !text, "{width}: the text stays where the pill went");
            only_pill |= pill && !text;
        }
        assert!(
            only_pill,
            "some width has room for the pill but not the text"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// This computer's playback shows the quality pill at the bar's far
    /// right. In a bar too narrow for it and the buttons it was drawn over
    /// the transport's repeat button; now it is left out, and stays where
    /// it was in a bar that has room.
    #[test]
    fn the_quality_pill_leaves_a_bar_too_narrow_for_it() {
        crate::ui::plugin_dom::test_overlay(None);
        let (ctx, mut app) = setup();
        crate::ui::plugin_dom::test_overlay(None);
        crate::demo::apply_flags(&mut app, Some("home"), Some("quality-pill"));
        let pill = |ctx: &egui::Context, app: &mut App, width: f32| {
            settled(ctx, app, width)
                .into_iter()
                .find(|(text, _)| text.contains("16-bit"))
                .map(|(_, rect)| rect)
        };
        let wide = pill(&ctx, &mut app, 1400.0).expect("the pill in a wide bar");
        assert!(wide.left() >= 700.0 + 108.0);
        for width in [760.0, 800.0] {
            assert!(
                pill(&ctx, &mut app, width).is_none(),
                "no pill at {width}: it would cover the repeat button"
            );
        }
        for width in [1000.0, 1100.0, 1400.0] {
            let rect = pill(&ctx, &mut app, width).expect("the pill with room");
            assert!(rect.left() >= width / 2.0 + 108.0, "{width}: {rect:?}");
        }
    }

    /// TIDAL colours the playing song by its quality. Once another device
    /// plays, the last stream of this computer says nothing about it.
    #[test]
    fn the_playing_title_takes_its_qualitys_colour() {
        use crate::tidal_engine::Quality;
        let (_ctx, mut app) = setup();
        for (show, quality) in [
            ("quality-pill", Quality::Lossless),
            ("quality-pill-max", Quality::HiResLossless),
        ] {
            crate::demo::apply_flags(&mut app, Some("home"), Some(show));
            app.refresh_frame_now();
            assert_eq!(playing_quality(&app), quality);
            assert_eq!(title_ink(&app, true), app.palette.playing(quality));
            assert_eq!(title_ink(&app, false), app.palette.text);
        }
        assert!(app.local.format.is_some());
        app.local.track = None;
        app.refresh_frame_now();
        assert!(!app.now_playing().unwrap().local);
        assert_ne!(playing_quality(&app), Quality::HiResLossless);
    }

    /// Every shape drawn in a window `width` wide once the bar settled.
    fn shapes(ctx: &egui::Context, app: &mut App, width: f32) -> Vec<egui::epaint::Shape> {
        fn flat(shape: &egui::epaint::Shape, out: &mut Vec<egui::epaint::Shape>) {
            match shape {
                egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat(s, out)),
                other => out.push(other.clone()),
            }
        }
        let mut found = Vec::new();
        for _ in 0..6 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(app, ui),
            );
            output.textures_delta.clear();
            found.clear();
            for clipped in &output.shapes {
                flat(&clipped.shape, &mut found);
            }
        }
        found
    }

    /// Tidal Tags writes "16-bit 44.1kHz 951kb/s" into the quality pill's
    /// label and gives the pill's container and `#progressBar` the
    /// quality's colour. In TIDAL the pill keeps its size and the text
    /// wraps inside it onto two centred 18-point lines, the text keeps the
    /// pill's own teal (its span's class colour), and the progress fill
    /// (`currentColor`) turns #33FFEE. Tidalfast drew the text on one line,
    /// in the container's colour, and left the fill white.
    #[test]
    fn tidal_tags_text_wraps_in_the_pill_and_tints_the_progress_fill() {
        use crate::luna::dom::{HostOverride, Style};
        let (ctx, mut app) = setup();
        let tinted = |text: Option<&str>| HostOverride {
            style: Style {
                color: text.is_none().then(|| "#33FFEE".into()),
                text_align: text.is_none().then(|| "center".into()),
                ..Style::default()
            },
            text: text.map(str::to_string),
            ..HostOverride::default()
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            hosts: [
                (keys::QUALITY.to_string(), tinted(None)),
                (
                    keys::QUALITY_LABEL.to_string(),
                    tinted(Some("16-bit 44.1kHz 951kb/s")),
                ),
                (keys::PROGRESS_BAR.to_string(), tinted(None)),
            ]
            .into_iter()
            .collect(),
            ..DomOverlay::default()
        }));
        crate::demo::apply_flags(&mut app, Some("home"), Some("quality-pill"));
        let drawn = shapes(&ctx, &mut app, 2000.0);
        let label = drawn
            .iter()
            .find_map(|s| match s {
                egui::epaint::Shape::Text(t) if t.galley.text() == "16-bit 44.1kHz 951kb/s" => {
                    Some(t.clone())
                }
                _ => None,
            })
            .expect("the plugin's text in the pill");
        assert_eq!(label.galley.rows.len(), 2, "two lines");
        let size = label.galley.rect.size();
        assert!((size.y - 36.0).abs() < 1.0, "18-point lines: {size:?}");
        assert!(
            size.x <= super::super::quality_pill::MIN_WIDTH - 32.0 + 0.5,
            "within the pill's 121 less its padding: {size:?}"
        );
        assert_eq!(
            label.galley.job.sections[0].format.color,
            super::super::quality_pill::TEAL,
            "the text keeps the pill's teal"
        );
        let teal = egui::Color32::from_rgb(0x33, 0xff, 0xee);
        assert!(
            drawn.iter().any(|s| matches!(
                s,
                egui::epaint::Shape::Rect(r) if r.fill == teal && r.rect.top() > 700.0
            )),
            "the progress fill takes #progressBar's colour"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    /// The cards a theme puts round the track info (`._trackContent_`) and
    /// the right-hand buttons (`._utilityButtons_`) are painted with their
    /// anchor's whole look: an outer shadow round the fill, and a gradient
    /// with no fill of its own. Only a plain fill was drawn, and a card
    /// without a `background-color` not at all.
    #[test]
    fn the_bar_cards_take_their_anchors_whole_look() {
        use crate::luna::dom::{HostOverride, Style};
        fn count(shape: &egui::epaint::Shape) -> usize {
            match shape {
                egui::epaint::Shape::Vec(v) => v.iter().map(count).sum(),
                egui::epaint::Shape::Noop => 0,
                _ => 1,
            }
        }
        let shapes = |style: Style| {
            let (ctx, mut app) = setup();
            let mut o = overlay();
            for key in [keys::TRACK_CONTENT, keys::UTILITY_BUTTONS] {
                o.hosts.insert(
                    key.into(),
                    HostOverride {
                        style: style.clone(),
                        ..HostOverride::default()
                    },
                );
            }
            crate::ui::plugin_dom::test_overlay(Some(o));
            fn mesh_verts(shape: &egui::Shape) -> usize {
                match shape {
                    egui::Shape::Mesh(m) => m.vertices.len(),
                    egui::Shape::Vec(v) => v.iter().map(mesh_verts).sum(),
                    _ => 0,
                }
            }
            let mut n = 0;
            let mut verts = 0;
            for _ in 0..4 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 820.0))),
                        ..Default::default()
                    },
                    |ui| crate::ui::show(&mut app, ui),
                );
                output.textures_delta.clear();
                n = output.shapes.iter().map(|c| count(&c.shape)).sum();
                verts = output.shapes.iter().map(|c| mesh_verts(&c.shape)).sum();
            }
            crate::ui::plugin_dom::test_overlay(None);
            (n, verts)
        };
        let fill = || Style {
            background_color: Some("rgb(250, 200, 240)".into()),
            border_radius: Some("12px".into()),
            ..Style::default()
        };
        let (none, _) = shapes(Style::default());
        let (flat, flat_verts) = shapes(fill());
        assert!(flat > none, "the cards' fills: {none} -> {flat}");
        let (shadowed, shadowed_verts) = shapes(Style {
            box_shadow: Some("0 0 1em rgba(0, 0, 0, .4)".into()),
            ..fill()
        });
        assert!(
            shadowed > flat && shadowed_verts > flat_verts + 100,
            "outer shadows: {flat} ({flat_verts}v) -> {shadowed} ({shadowed_verts}v)"
        );
        let (gradient, _) = shapes(Style {
            background_image: Some(
                "linear-gradient(90deg, rgb(250, 200, 240), rgb(150, 200, 255))".into(),
            ),
            ..Style::default()
        });
        assert!(gradient > none, "gradient cards: {none} -> {gradient}");
    }

    /// The colour the bar shows at `p`, away from its words and buttons,
    /// with `footer` as the theme's look for `#footerPlayer` and `palette`
    /// as the app's.
    fn bar_colour(
        footer: Option<crate::luna::dom::Style>,
        palette: Option<crate::theme::Palette>,
    ) -> [u8; 3] {
        use crate::luna::dom::HostOverride;
        let (ctx, mut app) = setup();
        if let Some(p) = palette {
            app.palette = p;
        }
        let mut o = overlay();
        if let Some(style) = footer {
            o.hosts.insert(
                keys::FOOTER.into(),
                HostOverride {
                    style,
                    ..HostOverride::default()
                },
            );
        }
        crate::ui::plugin_dom::test_overlay(Some(o));
        let mut colour = [0; 3];
        for _ in 0..4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(&mut app, ui),
            );
            output.textures_delta.clear();
            let c = crate::ui::plugin_dom::test_colour_at(
                &output.shapes,
                pos2(650.5, 740.5),
                Color32::BLACK,
            );
            colour = [c.r(), c.g(), c.b()];
        }
        crate::ui::plugin_dom::test_overlay(None);
        colour
    }

    fn near(got: [u8; 3], want: [u8; 3]) -> bool {
        got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3)
    }

    /// TIDAL's bar glass is the bar's `::after` with `z-index: -1` (TIDAL
    /// 2.46.0): it lies over the bar's own background colour and pictures.
    /// Sugarcoat and Cotton Candy give the bar a colour and a radial glow;
    /// TIDAL shows the glow under the glass (Sugarcoat's bar rgb(91, 56,
    /// 72)), and Tidalfast laid the glow over the glass (rgb(134, 77, 96)).
    /// Here a pink bar under a white 50 % picture: TIDAL's glass over both
    /// is rgb(87, 75, 81), Chromium's composition of the same layers.
    #[test]
    fn a_themes_bar_pictures_lie_under_tidals_glass() {
        let footer = crate::luna::dom::Style {
            background_color: Some("rgb(200, 100, 150)".into()),
            background_image: Some(
                "linear-gradient(rgba(255, 255, 255, 0.5), rgba(255, 255, 255, 0.5))".into(),
            ),
            ..crate::luna::dom::Style::default()
        };
        let got = bar_colour(Some(footer), None);
        assert!(near(got, [87, 75, 81]), "{got:?}");
    }

    /// The colours at `points` with the theme's looks `hosts` (anchor key and
    /// style) over a blue main container.
    fn colours_with(
        hosts: &[(&str, crate::luna::dom::HostOverride)],
        points: &[[f32; 2]],
    ) -> Vec<Color32> {
        use crate::luna::dom::{HostOverride, Style};
        let (ctx, mut app) = setup();
        let mut o = overlay();
        o.hosts.insert(
            keys::MAIN_CONTAINER.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(0, 0, 255)".into()),
                    background_image: Some(
                        "linear-gradient(rgb(0, 0, 255), rgb(0, 0, 255))".into(),
                    ),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        for (key, host) in hosts {
            o.hosts.insert((*key).into(), host.clone());
        }
        crate::ui::plugin_dom::test_overlay(Some(o));
        let mut colours = Vec::new();
        for _ in 0..4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(&mut app, ui),
            );
            output.textures_delta.clear();
            colours = points
                .iter()
                .map(|[x, y]| {
                    crate::ui::plugin_dom::test_colour_at(
                        &output.shapes,
                        pos2(*x + 0.5, *y + 0.5),
                        Color32::BLACK,
                    )
                })
                .collect();
        }
        crate::ui::plugin_dom::test_overlay(None);
        colours
    }

    /// A theme's outer `box-shadow` on a floating card lies outside the
    /// card, as a browser draws it: a see-through card (the cotton candy
    /// family's 28 % sidebar over its page, their bar with TIDAL's glass
    /// cleared) shows the page through it, not its own shadow. egui's frame
    /// shadow lay under the card's inside too, and the cards came out darker
    /// (Sour Rainbow Strips' sidebar rgb(230, 167, 134), TIDAL's rgb(255,
    /// 193, 151)).
    #[test]
    fn a_floating_cards_shadow_does_not_show_through_it() {
        use crate::luna::dom::{HostOverride, Style};
        let card = |shadow: Option<&str>| {
            let sidebar = Style {
                background_color: Some("rgba(255, 0, 0, 0.25)".into()),
                border_radius: Some("0 19px 19px 0".into()),
                top: Some("2.25em".into()),
                box_shadow: shadow.map(str::to_string),
                ..Style::default()
            };
            let bar = Style {
                background_color: Some("rgba(255, 0, 0, 0.25)".into()),
                border_radius: Some("20px".into()),
                position: Some("fixed".into()),
                bottom: Some("2vh".into()),
                width: Some("98vw".into()),
                box_shadow: shadow.map(str::to_string),
                ..Style::default()
            };
            let host = |style: Style| HostOverride {
                style,
                ..HostOverride::default()
            };
            // Without TIDAL's glass, which is opaque.
            let glassless = HostOverride {
                after: Some(Style {
                    display: Some("none".into()),
                    ..Style::default()
                }),
                ..host(bar)
            };
            colours_with(
                &[(keys::SIDEBAR, host(sidebar)), (keys::FOOTER, glassless)],
                &[[236.0, 420.0], [650.0, 745.0]],
            )
        };
        let plain = card(None);
        let shadowed = card(Some("0px 0px 2em rgba(0, 0, 0, 0.6)"));
        assert_eq!(plain, shadowed, "inside the sidebar card and the bar");
    }

    /// TIDAL 2.46.0 fills the document with the theme's base colour (`body
    /// { background: var(--wave-color-solid-base-fill) }`), and its black
    /// page (`main`) stops at the open queue's column: round the queue
    /// panel Catppuccin Mocha's navy `#1e1e2e` shows in TIDAL (rgb(30, 29,
    /// 43) beside the panel). Tidalfast filled that column with the page's
    /// black.
    #[test]
    fn the_documents_base_colour_shows_round_the_open_queue() {
        let (ctx, mut app) = setup();
        app.show_queue_panel = true;
        let mut o = overlay();
        o.vars
            .insert("--wave-color-solid-base-fill".into(), "#1e1e2e".into());
        crate::ui::plugin_dom::test_overlay(Some(o));
        let mut colours = Vec::new();
        for _ in 0..4 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(2000.0, 820.0))),
                    ..Default::default()
                },
                |ui| crate::ui::show(&mut app, ui),
            );
            output.textures_delta.clear();
            colours = [[1996.5, 400.5], [1653.5, 400.5]]
                .map(|[x, y]| {
                    crate::ui::plugin_dom::test_colour_at(
                        &output.shapes,
                        pos2(x, y),
                        Color32::BLACK,
                    )
                })
                .to_vec();
        }
        crate::ui::plugin_dom::test_overlay(None);
        let navy = Color32::from_rgb(0x1e, 0x1e, 0x2e);
        assert_eq!(colours, vec![navy, navy]);
    }

    /// With no look of a theme's own for the bar, TIDAL's glass lies over
    /// the page a theme colours: Tidalify's grey 18 page shows a grey 34
    /// bar in TIDAL 2.46.0. Tidalfast filled the bar with the themed
    /// palette's panel colour (grey 24 there).
    #[test]
    fn an_unstyled_bar_is_tidals_glass_over_a_themed_page() {
        let window = Color32::from_gray(18);
        let themed = crate::theme::Palette {
            themed: true,
            own_surfaces: false,
            window,
            panel: Color32::from_gray(24),
            ..crate::theme::Palette::dark()
        };
        let got = bar_colour(None, Some(themed));
        assert!(near(got, [34, 34, 34]), "{got:?}");
    }

    /// Themes that override `--wave-color-solid-contrast-fill` without
    /// styling `[data-test="progress-indicator"]` directly (Synthwave '77's
    /// `#e100ff`) colour the progress fill with that token, while an explicit
    /// `#progressBar` colour (Tidal Tags) still takes precedence over it.
    #[test]
    fn progress_fill_falls_back_to_contrast_fill_token_under_progress_bar_color() {
        use crate::luna::dom::{HostOverride, Style};
        let mut o = overlay();
        o.vars
            .insert("--wave-color-solid-contrast-fill".into(), "#e100ff".into());
        plugin_dom::test_overlay(Some(o.clone()));
        assert_eq!(progress_fill(), Some(Color32::from_rgb(0xe1, 0x00, 0xff)));

        let gold = Color32::from_rgb(0xff, 0xd4, 0x32);
        o.hosts.insert(
            keys::PROGRESS_BAR.into(),
            HostOverride {
                style: Style {
                    color: Some("#ffd432".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        plugin_dom::test_overlay(Some(o));
        assert_eq!(progress_fill(), Some(gold));
        plugin_dom::test_overlay(None);
    }

    /// Absolutely positioned `<time>` elements using `left: 50%`, an explicit
    /// `width`, and nested `calc(...)` inside `translateX(...)` resolve their
    /// CSS boxes cleanly inside the scrubber row (centering `1:23 / 3:00`
    /// under the transport controls).
    #[test]
    fn positioned_time_anchors_resolve_nested_calc_translate() {
        use crate::luna::dom::{HostOverride, Style};
        let mut o = overlay();
        o.hosts.insert(
            keys::CURRENT_TIME.into(),
            HostOverride {
                style: Style {
                    position: Some("absolute".into()),
                    left: Some("50%".into()),
                    width: Some("175px".into()),
                    transform: Some("translateX(calc(-100% + 70px)) translateY(3px)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::DURATION.into(),
            HostOverride {
                style: Style {
                    position: Some("absolute".into()),
                    left: Some("50%".into()),
                    width: Some("175px".into()),
                    transform: Some("translateX(-60px) translateY(3px)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        plugin_dom::test_overlay(Some(o));
        let row = Rect::from_min_size(pos2(240.0, 740.0), vec2(800.0, 16.0));
        let mid = row.center().x; // 640.0
        let (cur_box, _) = plugin_dom::positioned_box_in(keys::CURRENT_TIME, row, vec2(32.0, 14.0))
            .expect("current-time positioned box");
        let (dur_box, _) = plugin_dom::positioned_box_in(keys::DURATION, row, vec2(32.0, 14.0))
            .expect("duration positioned box");
        // calc(-100% + 70px) of 175px = -105px; box center = mid - 17.5.
        assert!((cur_box.left() - (mid - 105.0)).abs() < 0.5, "{cur_box:?}");
        assert!(
            (cur_box.center().x - (mid - 17.5)).abs() < 0.5,
            "{cur_box:?}"
        );
        assert!((cur_box.center().y - (row.center().y + 3.0)).abs() < 0.5);
        // translateX(-60px); box center = mid + 27.5.
        assert!((dur_box.left() - (mid - 60.0)).abs() < 0.5, "{dur_box:?}");
        assert!(
            (dur_box.center().x - (mid + 27.5)).abs() < 0.5,
            "{dur_box:?}"
        );
        plugin_dom::test_overlay(None);
    }

    /// On a dark palette with an active Luna theme stylesheet and no explicit
    /// progress override, the progress fill falls back to TIDAL's white
    /// contrast fill instead of Tidalfast's native cyan accent, while light
    /// palettes, Luna-off, and Luna-on with no theme keep `None`.
    #[test]
    fn effective_progress_fill_defaults_to_white_when_luna_theme_is_on_dark_palette() {
        let dark = crate::theme::Palette::dark();
        let light = crate::theme::Palette::light();
        plugin_dom::test_overlay(None);
        assert_eq!(effective_progress_fill(&dark), None);

        // Luna on with an empty overlay (no theme CSS) stays identical to Luna off.
        plugin_dom::test_overlay(Some(overlay()));
        assert_eq!(effective_progress_fill(&dark), None);

        // Any active theme stylesheet without a progress override uses TIDAL's white fill.
        let mut themed = overlay();
        themed
            .vars
            .insert("--wave-color-solid-accent-fill".into(), "#22aa88".into());
        plugin_dom::test_overlay(Some(themed));
        assert_eq!(effective_progress_fill(&dark), Some(Color32::WHITE));
        assert_eq!(effective_progress_fill(&light), None);
        plugin_dom::test_overlay(None);
    }

    /// An absolutely positioned `._scrubberBar_` (`width: 100vw; left: 50%;
    /// top: 0px; height: 7px; transform: translateX(-50%)`) with a reordered
    /// `._scrubberRow_` (`order: -1; width: 90px`) paints a full-width,
    /// square-ended 7px bar flush with the top of `#footerPlayer` and places
    /// the 14px times centred above the transport buttons.
    #[test]
    fn positioned_scrubber_bar_and_reordered_progress_row_render_at_bar_top() {
        use crate::luna::dom::{HostOverride, Style};
        let (ctx, mut app) = setup();
        let mut o = overlay();
        o.hosts.insert(
            keys::PROGRESS.into(),
            HostOverride {
                style: Style {
                    position: Some("static".into()),
                    width: Some("90px".into()),
                    order: Some("-1".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::SCRUBBER_BAR.into(),
            HostOverride {
                style: Style {
                    position: Some("absolute".into()),
                    width: Some("100vw".into()),
                    left: Some("50%".into()),
                    top: Some("0px".into()),
                    height: Some("7px".into()),
                    transform: Some("translateX(-50%)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::PROGRESS_RANGE.into(),
            HostOverride {
                style: Style {
                    border_radius: Some("0".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        let mint = Color32::from_rgb(56, 255, 172);
        o.hosts.insert(
            keys::PROGRESS_INDICATOR.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(56, 255, 172)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        for key in [keys::CURRENT_TIME, keys::DURATION] {
            o.hosts.insert(
                key.into(),
                HostOverride {
                    style: Style {
                        font_size: Some("14px".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        plugin_dom::test_overlay(Some(o));
        plugin_dom::test_viewport([1280.0, 820.0]);
        crate::demo::apply_flags(&mut app, Some("home"), None);
        let drawn = shapes(&ctx, &mut app, 1280.0);
        // The footer bar occupies y = 732..820 in the 820px test viewport.
        let indicator = drawn
            .iter()
            .find_map(|s| match s {
                egui::epaint::Shape::Rect(r) if r.fill == mint => Some(r.clone()),
                _ => None,
            })
            .expect("mint progress indicator rect");
        assert!(
            indicator.rect.left().abs() < 0.5,
            "bar starts at window left edge: {:?}",
            indicator.rect
        );
        assert!(
            (indicator.rect.top() - 732.0).abs() < 1.0,
            "bar sits flush at footer top: {:?}",
            indicator.rect
        );
        assert!(
            (indicator.rect.height() - 7.0).abs() < 0.5,
            "bar height is 7px: {:?}",
            indicator.rect
        );
        assert!(
            indicator.rect.width() > 300.0,
            "full-width played span exceeds default centred width: {:?}",
            indicator.rect
        );
        assert_eq!(
            indicator.corner_radius,
            egui::CornerRadius::ZERO,
            "border-radius: 0 keeps square ends"
        );
        // Times sit near y = 754 (above the transport buttons at y = 788) and
        // fit within the 90px centred scrubber row around x = 640.
        let times: Vec<_> = drawn
            .iter()
            .filter_map(|s| match s {
                egui::epaint::Shape::Text(t)
                    if matches!(t.galley.text(), "1:23" | "3:00") && t.pos.y > 732.0 =>
                {
                    Some((t.pos, t.galley.rect.size(), t.galley.text().to_string()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(times.len(), 2, "both scrubber times drawn: {times:?}");
        for (pos, size, label) in &times {
            assert!(
                pos.y < 765.0,
                "time {label:?} should sit above controls: pos={pos:?}"
            );
            assert!(
                pos.x >= 590.0 && pos.x + size.x <= 690.0,
                "time {label:?} should stay inside 90px centred row: pos={pos:?} size={size:?}"
            );
            assert!(
                size.y >= 15.0,
                "14px time font should be taller than 12px default: {label:?} size={size:?}"
            );
        }
        plugin_dom::test_overlay(None);
    }

    #[test]
    fn light_mode_active_shuffle_and_repeat_pills_use_dark_alpha() {
        let root = crate::paths::unique_test_dir("player-bar-light-pills");
        let _ = std::fs::remove_dir_all(&root);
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
        app.backend.set_offline(true);
        app.palette = crate::theme::Palette::light();
        app.local_ready = true;
        app.local.playback = crate::player::Playback::Playing;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:1".into(),
            title: "Track".into(),
            duration_ms: 180_000,
            ..Default::default()
        });
        app.local.shuffle = true;
        app.local.repeat = RepeatMode::Context;

        let ctx = egui::Context::default();
        app.apply(Action::SetShuffle(true), &ctx);
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 820.0))),
                ..Default::default()
            },
            |ui| {
                super::show(&mut app, ui);
            },
        );
        out.textures_delta.clear();
        let dark_alpha_pills = out
            .shapes
            .iter()
            .filter(|s| {
                matches!(
                    &s.shape,
                    egui::Shape::Circle(c)
                        if (c.radius - 16.0).abs() < 0.5 && c.fill == Color32::from_black_alpha(18)
                )
            })
            .count();
        assert!(
            dark_alpha_pills >= 2,
            "expected active Shuffle and Repeat pills in Light mode to use dark alpha, found {dark_alpha_pills}"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn right_order_matches_rank_sorted_indices() {
        let mut expected: Vec<usize> = (0..RIGHT_ITEMS).collect();
        expected.sort_by_key(|&i| (RIGHT_RANK[i], i));
        assert_eq!(RIGHT_ORDER.as_slice(), expected.as_slice());
        assert_eq!(RIGHT_ORDER, [1, 4, 5, 6, 7, 8, 9, 10, 2, 3, 0, 11, 12]);
    }

    #[test]
    fn transport_buttons_ignore_clicks_when_can_control_is_false() {
        let root = crate::paths::unique_test_dir("player-bar-disabled-transport");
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
        app.auth = crate::backend::AuthStatus::Connected {
            username: "tester".into(),
        };
        let now = NowPlaying {
            local: false,
            device_name: Some("Restricted".into()),
            device_kind: Some("Phone".into()),
            uri: "tidal:track:restricted".into(),
            id: Some("restricted".into()),
            title: "Remote Track".into(),
            artists: Vec::new(),
            subtitle: String::new(),
            album_name: String::new(),
            album_id: None,
            art_url: None,
            art_small: None,
            duration_ms: 180_000,
            position_ms: 0,
            playing: true,
            loading: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            volume_percent: 50,
            can_control: false,
            can_set_volume: false,
            resuming: false,
        };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 120.0));
        let click_at = pos2(640.0, 32.0);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(click_at),
                    egui::Event::PointerButton {
                        pos: click_at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: click_at,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                super::transport(
                    &mut app,
                    ui,
                    Some(&now),
                    screen,
                    screen,
                    super::BarRules::at(1280.0),
                );
            },
        );
        out.textures_delta.clear();
        assert!(
            app.actions.is_empty(),
            "disabled transport must not emit actions on click, got {:?}",
            app.actions
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clicking_quality_pill_opens_playback_settings_directly() {
        let root = crate::paths::unique_test_dir("player-bar-quality-pill-click");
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
        app.local_ready = true;
        app.local.playback = crate::player::Playback::Playing;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:1".into(),
            title: "Track".into(),
            duration_ms: 180_000,
            ..Default::default()
        });
        app.local.format = Some(crate::tidal_engine::StreamFormat {
            codec: "flac".into(),
            sample_rate: 44_100,
            bit_depth: Some(16),
            channels: 2,
            quality: Some(crate::tidal_engine::Quality::Lossless),
            ..Default::default()
        });
        app.now_playing_view = true;

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 820.0));

        // Frame 1: lay out the bar and record the quality pill position.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                super::show(&mut app, ui);
            },
        );
        out.textures_delta.clear();
        let pill_center = ctx
            .data(|d| d.get_temp::<Rect>(egui::Id::new("quality-pill-label")))
            .expect("quality pill label rect")
            .center();
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("sound-output-open"), true);
            d.insert_temp(egui::Id::new("settings-filter"), "lastfm".to_string());
        });
        app.actions.clear();

        // Frame 2: click the quality pill.
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(pill_center),
                    egui::Event::PointerButton {
                        pos: pill_center,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: pill_center,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                super::show(&mut app, ui);
            },
        );
        out.textures_delta.clear();

        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::Open(Page::Settings))),
            "clicking quality pill should open Settings, got {:?}",
            app.actions
        );
        assert_eq!(
            ctx.data(
                |d| d.get_temp::<crate::ui::settings::SettingsTab>(egui::Id::new("settings-tab"))
            ),
            Some(crate::ui::settings::SettingsTab::Playback),
            "clicking quality pill should target the Playback settings tab"
        );
        assert_eq!(
            ctx.data(|d| d.get_temp::<String>(egui::Id::new("settings-filter"))),
            None,
            "clicking quality pill should clear any stale Settings filter"
        );
        assert_eq!(
            ctx.data(|d| d.get_temp::<bool>(egui::Id::new("sound-output-open"))),
            Some(false),
            "clicking quality pill should close any open sound output popover"
        );
        assert_eq!(
            ctx.data(|d| d.get_temp::<bool>(egui::Id::new("quality-popover-open"))),
            None,
            "quality popover state must not be opened"
        );
        let popover_text = out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text() == "Playback settings",
            _ => false,
        });
        assert!(
            !popover_text,
            "clicking quality pill must not draw the removed quality popover"
        );

        let actions = std::mem::take(&mut app.actions);
        for action in actions {
            app.apply(action, &ctx);
        }
        assert_eq!(*app.page(), Page::Settings);
        assert!(
            !app.now_playing_view,
            "opening Settings from Now Playing should close the Now Playing overlay"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
