//! The playback queue, as a page or as a side panel.

use std::sync::Arc;

use egui::{Align, Frame, Layout, Margin};

use crate::api::models::PlayableItem;
use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, DragTrack, Loadable, QueueTab, RowContext};
use crate::theme::{self, Icon};

use super::skeleton;
use super::widgets::{self, TrackRow};

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    ui.add_space(8.0);
    // The queue refreshes on track changes, additions, and while visible.
    let offer_save = offers_save(app);
    ui.horizontal(|ui| {
        let color = super::plugin_dom::headline_color(palette.text);
        let galley = super::plugin_dom::headline_galley(
            ui,
            gettext(app.locale, "Queue").into_owned(),
            super::plugin_dom::headline_font(28.0),
            color,
        );
        ui.add(egui::Label::new(galley).selectable(false));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if save_button(ui, &palette, offer_save, app.locale) {
                app.actions.push(Action::SaveQueueAsPlaylist);
            }
        });
    });
    ui.add_space(8.0);
    // The floating panel has History; the page keeps the full list of
    // recent plays a tab away.
    let picked = widgets::chips(
        ui,
        &palette,
        &[
            (QueueTab::Queue, &gettext(app.locale, "Queue")),
            (QueueTab::Recents, &gettext(app.locale, "Recent")),
        ],
        app.queue_tab,
    );
    if let Some(tab) = picked {
        app.actions.push(Action::SetQueueTab(tab));
    }
    ui.add_space(12.0);
    match app.queue_tab {
        QueueTab::Queue => contents(app, ui, false),
        QueueTab::Recents => {
            if !app.recents.loading
                && !app.recents.complete
                && app.recents.items.is_empty()
                && app.recents.error.is_none()
            {
                app.actions.push(Action::LoadMoreRecents);
            }
            recents_contents(app, ui);
        }
    }
}

/// Whether there is anything to save. Asked on every frame, so it does not
/// build the list that saving does.
fn offers_save(app: &App) -> bool {
    app.now_playing_shared().is_some()
        || app.queue.get().is_some_and(|queue| !queue.queue.is_empty())
}

/// Saves the current and upcoming queue as a playlist.
fn save_button(
    ui: &mut egui::Ui,
    palette: &crate::theme::Palette,
    offer: bool,
    locale: Locale,
) -> bool {
    save_button_response(ui, palette, offer, locale).is_some_and(|r| r.clicked())
}

/// [`save_button`]'s response, where it is offered.
fn save_button_response(
    ui: &mut egui::Ui,
    palette: &crate::theme::Palette,
    offer: bool,
    locale: Locale,
) -> Option<egui::Response> {
    offer.then(|| {
        queue_header_icon_button(
            ui,
            crate::luna::dom_anchors::keys::QUEUE_SAVE,
            Icon::ListPlus,
            18.0,
            palette.secondary,
            palette.text,
            &gettext(locale, "Save as a playlist"),
        )
    })
}

/// Queue header icon button (`QUEUE_SAVE` / `QUEUE_CLOSE`): paints a theme's
/// circular button fill/border on top of the queue panel's own background and
/// tints the icon with the button's themed text colour when set.
fn queue_header_icon_button(
    ui: &mut egui::Ui,
    key: &str,
    icon: Icon,
    size: f32,
    default_color: egui::Color32,
    default_hover: egui::Color32,
    tooltip: &str,
) -> egui::Response {
    if !super::plugin_dom::on() {
        return theme::icon_button(ui, icon, size, default_color, default_hover, tooltip);
    }
    let look = super::plugin_dom::anchor_look(key);
    let themed_box = look.as_ref().is_some_and(|l| l.paints_box());
    let edge = if themed_box {
        (size + theme::ICON_BUTTON_PAD).max(32.0)
    } else {
        size + theme::ICON_BUTTON_PAD
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(edge), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    if ui.is_rect_visible(rect) {
        if themed_box {
            super::plugin_dom::paint_themed_box(ui, key, rect, egui::CornerRadius::same(127));
        }
        let btn_ink = look
            .as_ref()
            .map(|l| super::plugin_dom::look_text(key, Some(l), default_color))
            .unwrap_or(default_color);
        let icon_key = format!("{key}:icon");
        let ink = super::plugin_dom::anchor_look(&icon_key)
            .as_ref()
            .map(|l| super::plugin_dom::look_text(&icon_key, Some(l), btn_ink))
            .unwrap_or(btn_ink);
        let hover = if ink != default_color {
            ink
        } else {
            default_hover
        };
        let tint = crate::motion::color(
            ui.ctx(),
            response.id.with("tint"),
            response.hovered() || response.has_focus(),
            ink,
            hover,
            crate::motion::tidal::ICON,
        );
        let scale =
            crate::motion::press_scale(ui.ctx(), &response, 1.0, crate::motion::tidal::PRESS_SCALE);
        theme::paint_icon(ui, icon, rect, size * scale, tint);
    }
    theme::focus_ring(ui, &response);
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Clears manual rows from the active local queue.
fn clear_button(app: &mut App, ui: &mut egui::Ui) {
    if !app.can_clear_queue() {
        return;
    }
    let palette = app.palette;
    if theme::icon_button(
        ui,
        Icon::Trash,
        18.0,
        palette.secondary,
        palette.text,
        &gettext(app.locale, "Clear queue"),
    )
    .clicked()
    {
        app.actions.push(Action::ClearQueue);
    }
}

/// A song was dropped on the queue this frame: the primary button was
/// released while a drag was over the given rect.
fn queue_drop(ui: &egui::Ui, rect: egui::Rect) -> Option<Arc<DragTrack>> {
    if ui.rect_contains_pointer(rect)
        && ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
    {
        egui::DragAndDrop::take_payload::<DragTrack>(ui.ctx())
    } else {
        None
    }
}

/// An album, playlist or mix was dropped on the queue this frame. Artists
/// have no fixed songs to queue, so the panel does not take them.
pub(crate) fn context_drop(
    ui: &egui::Ui,
    rect: egui::Rect,
) -> Option<Arc<crate::model::DragContext>> {
    let queueable = egui::DragAndDrop::payload::<crate::model::DragContext>(ui.ctx())
        .is_some_and(|context| crate::util::uri_kind(&context.uri) != Some("artist"));
    if queueable
        && ui.rect_contains_pointer(rect)
        && ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
    {
        egui::DragAndDrop::take_payload::<crate::model::DragContext>(ui.ctx())
    } else {
        None
    }
}

/// Space below the now-playing row and below Playing next, before the next
/// section's heading.
const SECTION_GAP: f32 = 14.0;

fn contents(app: &mut App, ui: &mut egui::Ui, compact: bool) {
    let palette = app.palette;
    // Neither the Web API nor the engine can reorder or insert into a live
    // remote queue, so without local playback active every drop just
    // appends, same as the "Add to queue" menu item.
    let reorderable = app.queue_locally_reorderable();
    // An album, playlist or mix dropped on the panel goes to Playing next.
    if let Some(context) = context_drop(ui, ui.clip_rect()) {
        app.actions.push(Action::PlayNextContext {
            uri: context.uri.clone(),
            label: context.title.clone(),
        });
    }
    if !reorderable && let Some(track) = queue_drop(ui, ui.clip_rect()) {
        app.actions.push(Action::QueueMany {
            songs: track
                .items
                .iter()
                .map(|item| (item.uri().to_string(), item.name().to_string()))
                .collect(),
        });
    }
    match &app.queue {
        Loadable::Loaded(_) => {}
        Loadable::Loading | Loadable::NotLoaded
            if !app.network_reachable && !app.local.is_active() && app.manual_queue.is_empty() =>
        {
            super::downloads::offline_blank(app, ui);
            return;
        }
        Loadable::Loading | Loadable::NotLoaded if !app.network_reachable => {}
        Loadable::Loading | Loadable::NotLoaded => {
            skeleton::list_rows(ui, &palette, 6, 56.0, 40.0, false);
            return;
        }
        Loadable::Failed(error) => {
            let error = error.clone();
            widgets::error_row(ui, app, &error, Some(crate::model::Page::Queue));
            return;
        }
    };
    let now = app.now_playing();
    // Prefer the player's current track because the Web API can lag after a
    // skip.
    let current: Option<PlayableItem> = match &now {
        Some(now) => app
            .queue
            .get()
            .and_then(|queue| queue.currently_playing.clone())
            .filter(|item| item.uri() == now.uri)
            .or_else(|| app.now_playing_item()),
        None => app
            .queue
            .get()
            .and_then(|queue| queue.currently_playing.clone()),
    };
    // Where the songs come from, above the song itself. A radio has no
    // page, so its name is plain text.
    if compact && let Some(current) = current.as_ref() {
        let from = app.playing_from();
        if from_heading(
            app,
            ui,
            &gettext(app.locale, "Playing from"),
            from,
            app.can_clear_queue(),
        ) {
            app.actions.push(Action::ClearQueue);
        }
        floating_row(app, ui, current, FloatingRow::Current);
        ui.add_space(SECTION_GAP * 2.0);
    }
    if !compact && let Some(from) = app.playing_from().filter(|_| current.is_some()) {
        ui.horizontal(|ui| {
            theme::text(
                ui,
                gettext(app.locale, "Playing from"),
                theme::regular(13.0),
                palette.secondary,
            );
            match from.page {
                Some(page) => {
                    if theme::link(ui, from.name, theme::semibold(13.0), palette.text).clicked() {
                        app.actions.push(Action::Open(page));
                    }
                }
                None => {
                    theme::text(ui, from.name, theme::semibold(13.0), palette.text);
                }
            }
        });
        ui.add_space(10.0);
    }
    if !compact && let Some(current) = current.as_ref() {
        theme::text(
            ui,
            gettext(app.locale, "Now playing"),
            theme::semibold(14.0),
            palette.text,
        );
        ui.add_space(4.0);
        let context = RowContext::Uris(Arc::from([current.uri().to_string()]));
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index: 0,
                number: Some(1),
                item: current,
                context: &context,
                show_cover: true,
                numbered: true,
                show_album: !compact,
                added_at: None,
                show_added: false,
                added_by: None,
                show_added_by: false,
                compact,
                shift: 0.0,
                picked: false,
                picked_songs: &[],
            },
        );
        ui.add_space(SECTION_GAP);
    }
    if queue_is_empty(app) {
        // Nothing queued at all yet: the only slot a drop could land on is
        // the first one.
        if reorderable && let Some(track) = queue_drop(ui, ui.clip_rect()) {
            app.actions.push(Action::InsertInQueue {
                items: track.items.clone(),
                position: 0,
            });
        }
        widgets::empty_state(
            ui,
            &palette,
            Icon::ListVideo,
            &gettext(app.locale, "Nothing queued"),
            &gettext(app.locale, "Queued tracks appear here."),
        );
        return;
    }
    // The floating panel's rows are TIDAL's 56-point rows.
    let row_height = if compact { ROW } else { theme::ROW_HEIGHT };
    let queue_len = app.queue.get().map(|queue| queue.queue.len()).unwrap_or(0);
    // The user's own songs get their own section on top; the playing
    // context's rows follow under the usual heading. One numbering runs
    // through both, because that is the order things play.
    let queued_len = app.queued_rows_len().min(queue_len);
    if queued_len > 0 {
        // The trash sits with the songs it removes: only this section is
        // the user's to clear, the context below plays itself.
        ui.horizontal(|ui| {
            theme::text(
                ui,
                gettext(
                    app.locale,
                    // Translators: Songs added manually, before the current playlist or album continues.
                    "Playing next",
                ),
                theme::semibold(14.0),
                palette.text,
            );
            // Compact floating queue already shows Clear in "Playing from" when
            // a current track is rendered, so avoid showing a second Clear button.
            if !(compact && current.is_some()) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    clear_button(app, ui);
                });
            }
        });
        ui.add_space(4.0);
        if reorderable && egui::DragAndDrop::has_payload_of_type::<DragTrack>(ui.ctx()) {
            widgets::scroll_during_drag(ui);
        }
        let gap = ui.spacing().item_spacing.y;
        // Calculate the nearest drop slot from fixed row height because
        // virtualized rows are not all available during drawing.
        let list_top = ui.cursor().top();
        // Bound the hit test to Playing next's own rows and the space below
        // them, where the append-at-the-end slot sits. The scroll area's
        // clip rect also covers Next up below, which is never a drop target.
        let section_rect = egui::Rect::from_min_max(
            egui::pos2(ui.clip_rect().left(), list_top),
            egui::pos2(
                ui.clip_rect().right(),
                list_top + queued_len as f32 * (row_height + gap) + SECTION_GAP,
            ),
        );
        let move_slot = reorderable
            .then(|| {
                egui::DragAndDrop::payload::<DragTrack>(ui.ctx())?;
                if !ui.rect_contains_pointer(section_rect) {
                    return None;
                }
                let pos = ui
                    .ctx()
                    .pointer_latest_pos()
                    .filter(|pos| section_rect.contains(*pos))?;
                let row = (pos.y - list_top) / (row_height + gap);
                (row >= 0.0).then(|| (row.round() as usize).min(queued_len))
            })
            .flatten();
        widgets::virtual_rows(ui, queued_len, row_height + gap, |ui, index| {
            let width = ui.available_width();
            let shift = ui.ctx().animate_value_with_time(
                ui.id().with(("queue-move-shift", index)),
                match move_slot {
                    Some(slot) if index < slot => -4.0,
                    Some(_) => 4.0,
                    None => 0.0,
                },
                crate::motion::seconds(ui.ctx(), 0.12),
            );
            queue_row(app, ui, index, compact, shift);
            ui.allocate_space(egui::vec2(width, gap));
        });
        if let Some(slot) = move_slot {
            let y = list_top + slot as f32 * (row_height + gap);
            ui.painter().hline(
                ui.max_rect().x_range().shrink(8.0),
                y,
                egui::Stroke::new(2.0, palette.accent),
            );
            if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary))
                && let Some(track) = egui::DragAndDrop::take_payload::<DragTrack>(ui.ctx())
            {
                match track.from.as_ref() {
                    Some((origin, from)) if origin == "queue" => {
                        let from = *from as usize;
                        let uri = track.items[0].uri();
                        // Playback can advance mid-drag and shift queue
                        // indices; trust the recorded one only if it still
                        // names the dragged song, otherwise find where that
                        // song actually sits now. Not there at all means it
                        // left the queue, so there is nothing left to move.
                        let from = if app.manual_queue.get(from).map(String::as_str) == Some(uri) {
                            Some(from)
                        } else {
                            app.manual_queue.iter().position(|queued| queued == uri)
                        };
                        // A row dropped back on its own edges moves nothing.
                        if let Some(from) = from
                            && slot != from
                            && slot != from + 1
                        {
                            app.actions.push(Action::MoveInQueue { from, to: slot });
                        }
                    }
                    _ => {
                        app.actions.push(Action::InsertInQueue {
                            items: track.items.clone(),
                            position: slot,
                        });
                    }
                }
            }
        }
        ui.add_space(SECTION_GAP);
    }
    if queue_len > queued_len {
        if compact {
            // A list of songs has no name to follow "from": the heading
            // is plain "Next up" then, as in the wide panel.
            let from = app.playing_from();
            let label = match from {
                Some(_) => gettext(app.locale, "Next up from"),
                None => gettext(app.locale, "Next up"),
            };
            from_heading(app, ui, &label, from, false);
        } else {
            theme::text(
                ui,
                gettext(
                    app.locale,
                    // Translators: Upcoming songs from the current playlist or album, after manually queued songs.
                    "Next up",
                ),
                theme::semibold(14.0),
                palette.text,
            );
            ui.add_space(4.0);
        }
        widgets::virtual_rows(ui, queue_len - queued_len, row_height, |ui, index| {
            queue_row(app, ui, queued_len + index, compact, 0.0);
        });
    }
}

fn queue_is_empty(app: &App) -> bool {
    app.queue.get().is_none_or(|queue| queue.queue.is_empty())
}

fn recents_contents(app: &mut App, ui: &mut egui::Ui) {
    // Temporarily move the merged list out so we can borrow it alongside
    // `&mut App` without cloning every history row each frame.
    let items = std::mem::take(&mut app.recents_view);
    recents_contents_body(app, ui, &items);
    app.recents_view = items;
}

fn recents_contents_body(
    app: &mut App,
    ui: &mut egui::Ui,
    items: &[crate::api::models::PlayHistory],
) {
    let palette = app.palette;
    let loading = app.recents.loading;
    let error = app.recents.error.clone();
    let complete = app.recents.complete;
    let loaded_once = app.recents.loaded_once;

    if items.is_empty() {
        if !app.network_reachable && !loaded_once {
            super::downloads::offline_blank(app, ui);
            return;
        }
        if loading {
            skeleton::list_rows(ui, &palette, 8, 56.0, 40.0, false);
            return;
        }
        if let Some(err) = error {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                theme::icon(ui, Icon::CircleAlert, 16.0, palette.danger);
                theme::text(ui, &err, theme::regular(13.0), palette.secondary);
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Refresh),
                    &gettext(app.locale, "Retry"),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::ReloadRecents);
                }
            });
            return;
        }
        if loaded_once {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Clock,
                &gettext(app.locale, "No recent plays"),
                &gettext(app.locale, "Played tracks appear here."),
            );
        } else {
            skeleton::list_rows(ui, &palette, 8, 56.0, 40.0, false);
        }
        return;
    }

    // Show error inline if we have items but also an error on next page.
    if let Some(err) = error {
        ui.horizontal(|ui| {
            theme::icon(ui, Icon::CircleAlert, 14.0, palette.danger);
            theme::text(ui, &err, theme::regular(12.0), palette.secondary);
            if theme::soft_button(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(app.locale, "Retry"),
                false,
            )
            .clicked()
            {
                app.actions.push(Action::LoadMoreRecents);
            }
        });
        ui.add_space(6.0);
    }

    let row_height = theme::COMPACT_ROW_HEIGHT;
    // Build PlayableItems on the fly; virtual_rows needs stable index.
    widgets::virtual_rows(ui, items.len(), row_height, |ui, index| {
        let entry = &items[index];
        // Need owned PlayableItem for track_row; clone track.
        let item = PlayableItem::Track(entry.track.clone().into());
        let context = RowContext::Uris(Arc::from([entry.track.uri.clone()]));
        widgets::track_row(
            ui,
            app,
            TrackRow {
                index,
                number: None,
                item: &item,
                context: &context,
                show_cover: true,
                numbered: true,
                show_album: false,
                added_at: entry.played_at.as_deref(),
                show_added: entry.played_at.is_some(),
                added_by: None,
                show_added_by: false,
                compact: true,
                shift: 0.0,
                picked: false,
                picked_songs: &[],
            },
        );
    });

    // Footer: loading more or load more trigger
    if loading {
        ui.add_space(8.0);
        skeleton::list_rows(ui, &palette, 2, 56.0, 40.0, false);
    } else if !complete {
        ui.add_space(8.0);
        // Auto-load when near end, plus manual button as fallback.
        let can_load = app.recents.can_load_more();
        // Check if scroll is near end (same heuristic as widgets::load_more_when_near_end)
        let clip = ui.clip_rect();
        let cursor = ui.cursor().top();
        // After a failed page only the Retry and Load more buttons ask again.
        if can_load && app.recents.error.is_none() && cursor - clip.bottom() < 900.0 {
            app.actions.push(Action::LoadMoreRecents);
        }
        if theme::soft_button(
            ui,
            &palette,
            Some(Icon::Refresh),
            &gettext(app.locale, "Load more"),
            false,
        )
        .clicked()
        {
            app.actions.push(Action::LoadMoreRecents);
        }
    }
}

/// One row of the queue, numbered and indexed by its place in the whole
/// queue, whichever section it sits in. `shift` parts rows around the slot
/// a dragged row would land in, in the "Playing next" section only.
fn queue_row(app: &mut App, ui: &mut egui::Ui, index: usize, compact: bool, shift: f32) {
    let Some(item) = app
        .queue
        .get()
        .and_then(|queue| queue.queue.get(index))
        .cloned()
    else {
        return;
    };
    if compact {
        floating_row(app, ui, &item, FloatingRow::Queue { index, shift });
        return;
    }
    widgets::track_row(
        ui,
        app,
        TrackRow {
            index,
            number: Some(index + 1),
            item: &item,
            context: &RowContext::Queue,
            show_cover: true,
            numbered: true,
            show_album: !compact,
            added_at: None,
            show_added: false,
            added_by: None,
            show_added_by: false,
            compact,
            shift,
            picked: false,
            picked_songs: &[],
        },
    );
}

/// TIDAL desktop's floating play queue: 334 wide (its border included) and
/// 8 from the window's right edge, radius 12, from 4 under the top bar to
/// 20 above the player bar.
pub const FLOATING_WIDTH: f32 = 334.0;
const FLOATING_MARGIN: f32 = 8.0;
/// The room above the panel's title.
const FLOATING_TOP_PAD: f32 = 22.0;
/// The floating panel's drop shadow.
const FLOATING_SHADOW: egui::epaint::Shadow = egui::epaint::Shadow {
    offset: [0, 10],
    blur: 24,
    spread: 0,
    color: egui::Color32::from_black_alpha(60),
};

/// The floating panel's rect in a window of `screen`.
pub fn floating_rect(ctx: &egui::Context, screen: egui::Rect) -> egui::Rect {
    let native = crate::native_theme::is_active();
    // TIDAL's panel sits 60 under its content row's top: it moves with a
    // row a theme moves ([`super::row_shift`]) and as the theme moves its
    // wrapper (the cotton candy family's `translateY(2.6em)`); its foot
    // stays above the player bar.
    let top = screen.top()
        + theme::titlebar_inset(ctx)
        + super::titlebar::height(ctx)
        + theme::top_bar_height()
        + 4.0
        + super::row_shift(ctx)
        + if native {
            0.0
        } else {
            super::plugin_dom::theme_layout(ctx).map_or(0.0, |l| l.flow.queue)
        };
    let foot = screen.bottom() - super::player_bar::reserved_height(ctx) - 20.0;
    // A theme's margins, width and height for the panel in TIDAL's 350-point
    // wrapper (Sunken Tidal's full-bleed panel: `margin: 0; width: 100%;
    // height: 100%`, its foot under the player bar).
    if !native && let Some(q) = super::plugin_dom::theme_layout(ctx).and_then(|l| l.queue) {
        let left = wrapper_left(screen) + q.left;
        return egui::Rect::from_min_max(
            egui::pos2(left, top),
            egui::pos2(left + q.width, q.height.map_or(foot, |h| top + h)),
        );
    }
    egui::Rect::from_min_max(
        egui::pos2(screen.right() - FLOATING_MARGIN - FLOATING_WIDTH, top),
        egui::pos2(screen.right() - FLOATING_MARGIN, foot),
    )
}

/// TIDAL's play queue wrapper's left edge in a window of `screen`: the
/// page ends there while the queue is open.
pub(crate) fn wrapper_left(screen: egui::Rect) -> f32 {
    screen.right() - super::theme_layout::QUEUE_WRAPPER_WIDTH
}

/// The gap between the page and the open play queue.
const PAGE_GAP: f32 = 8.0;

/// How much of the page's right side the open play queue takes from it, as
/// in TIDAL, where the page lies beside the panel and nothing is covered:
/// from the page's right edge in to `panel_left` less a gap, at any window
/// width. In a narrow window TIDAL narrows the page that far too and cuts
/// what no longer fits at its edge (its 1000-point captures: the album's
/// title and the songs table end at the panel); the panel never lies over
/// the page.
pub fn page_reserve(open: bool, page: egui::Rect, panel_left: f32) -> f32 {
    if !open {
        return 0.0;
    }
    (page.right() - (panel_left - PAGE_GAP)).clamp(0.0, page.width().max(0.0))
}

/// The room the page gives the play queue this frame (see [`page_reserve`]).
pub fn reserve_for(app: &App, ctx: &egui::Context, page: egui::Rect) -> f32 {
    reserve_in(ctx, app.show_queue_panel, page)
}

/// [`reserve_for`] with the panel `open` or not. A theme that keeps `#main`
/// as wide as the window (Lunallena's `left: calc(var(--sidebarWidth) * -1);
/// min-width: 100vw`) lays the page under the floating panel as well: TIDAL
/// centres its album 333 in from a 2137 window with the queue open, the
/// middle of the whole window, not of what the panel leaves.
pub fn reserve_in(ctx: &egui::Context, open: bool, page: egui::Rect) -> f32 {
    if !crate::native_theme::is_active()
        && super::plugin_dom::theme_layout(ctx).is_some_and(|l| l.main_reach > 0.0)
    {
        return 0.0;
    }
    // The page ends at the wrapper's edge, whatever the panel's margins in
    // it (TIDAL's 8 and the gap make the same 350).
    page_reserve(open, page, wrapper_left(ctx.content_rect()) + PAGE_GAP)
}

/// TIDAL's play queue, floating over the page: the title with save and
/// close; History; the context it plays from with Clear and the song
/// playing; then what plays next.
///
/// TIDAL's side panels fade in from 40 points to the right and back out
/// (`opacity, transform .5s var(--panel-transition-easing) 50ms`); the
/// panel is drawn while that runs, taking clicks only while open.
/// The layer the floating play queue is drawn on.
pub fn floating_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::new("floating-queue"))
}

pub fn floating_panel(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    // TIDAL's side panel is in its page open or not.
    let open = app.show_queue_panel;
    super::plugin_dom::note(|f| f.queue_sidebar = Some(open));
    let shown = crate::motion::progress(
        &ctx,
        egui::Id::new("floating-queue-shown"),
        app.show_queue_panel,
        crate::motion::tidal::PANEL,
    );
    if shown <= 0.0 {
        // The next opening starts at "Playing from" again.
        ctx.data_mut(|data| {
            data.remove_temp::<QueueFollow>(egui::Id::new("floating-queue-follow"))
        });
        return;
    }
    let rect = floating_rect(&ctx, ctx.content_rect());
    let shift = (1.0 - shown) * crate::motion::tidal::PANEL_SHIFT;
    let palette = app.palette;
    egui::Area::new(floating_layer().id)
        .order(floating_layer().order)
        .fixed_pos(rect.min + egui::vec2(shift, 0.0))
        .constrain(false)
        .fade_in(false)
        .interactable(app.show_queue_panel)
        .show(&ctx, |ui| {
            if shown < 1.0 {
                ui.multiply_opacity(shown);
            }
            let over_now_playing = super::now_playing::open(app);
            let panel = egui::Rect::from_min_size(ui.max_rect().min, rect.size());
            // A panel a theme runs on under the player bar (Sunken Tidal's)
            // lies under it, as in TIDAL.
            let bar_top = ctx.content_rect().bottom() - super::player_bar::reserved_height(&ctx);
            if panel.bottom() > bar_top {
                let clip = ui.clip_rect();
                ui.set_clip_rect(egui::Rect::from_min_max(
                    clip.min,
                    egui::pos2(clip.max.x, clip.max.y.min(bar_top)),
                ));
            }
            let native = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Queue);
            let (fill, stroke, corners, use_shadow) = if let Some(nt) = &native {
                let key = crate::luna::dom_anchors::keys::QUEUE_PANEL;
                let corners = super::plugin_dom::corners(key).unwrap_or_else(native_corners);
                let mut reg = nt.region.clone();
                if reg.has_fill {
                    reg.fill = over_view(app, &ctx, reg.fill);
                }
                let reg = &reg;
                // A region painted here lies under the frame, so its shadow
                // goes down first: the frame's would be drawn over the fill.
                if !over_now_playing && reg.has_fill && reg.fill.a() == 255 {
                    ui.painter().add(FLOATING_SHADOW.as_shape(panel, corners));
                }
                let painted = crate::native_theme::paint::paint_region(
                    ui,
                    panel,
                    corners,
                    crate::native_theme::RegionKind::Queue,
                    reg,
                    nt.edge,
                );
                let mut stroke = if painted && nt.edge.is_said() {
                    egui::Stroke::NONE
                } else {
                    let own = floating_border(&palette, over_now_playing);
                    nt.edge.stroke(egui::Stroke::new(1.0, own))
                };
                let mut fill = if painted {
                    egui::Color32::TRANSPARENT
                } else if reg.has_fill {
                    reg.fill
                } else {
                    floating_fill(&palette, over_now_playing)
                };
                let mut use_shadow = !over_now_playing && !painted;
                // What a plugin lays on the panel goes over its shadow, fill
                // and line, which the frame would paint over it.
                if !painted && super::plugin_dom::paints_box(key) {
                    if use_shadow {
                        ui.painter().add(FLOATING_SHADOW.as_shape(panel, corners));
                    }
                    let inside = egui::StrokeKind::Inside;
                    ui.painter().rect(panel, corners, fill, stroke, inside);
                    fill = egui::Color32::TRANSPARENT;
                    stroke.color = egui::Color32::TRANSPARENT;
                    use_shadow = false;
                }
                super::plugin_dom::queue_panel(ui, panel, over_now_playing);
                (fill, stroke, corners, use_shadow)
            } else {
                let key = crate::luna::dom_anchors::keys::QUEUE_PANEL;
                let boxed = super::plugin_dom::paints_box(key);
                // A theme that shapes the panel (its corners, border, shadow)
                // but gives it no fill of its own leaves TIDAL's (Minimalist
                // Black, Giorgeous): the panel stays a card, not a hole. One that
                // also takes away its backdrop blur (`backdrop-filter: none`,
                // Sunken Tidal) leaves TIDAL's glass alone over what is behind
                // (TIDAL 2.46.0: the page at 65 %).
                if boxed
                    && super::plugin_dom::fill(key).is_none()
                    && !super::plugin_dom::backdrop_cleared(key)
                {
                    super::plugin_dom::claim_fill_of(key);
                    ui.painter().rect_filled(
                        panel,
                        12.0,
                        floating_fill(&palette, over_now_playing),
                    );
                }
                // A theme's box for TIDAL's side panel replaces the native one.
                // A theme that styles the panel without painting a box (a font,
                // `filter: none`, a text colour: Giorgeous, Minimalist Black,
                // Meteor Night) leaves TIDAL's panel as it is (TIDAL 2.46.0,
                // captured), not a hole onto the window.
                let styled = super::plugin_dom::queue_panel(ui, panel, over_now_playing);
                let themed = styled
                    && (boxed
                        || super::plugin_dom::fill(crate::luna::dom_anchors::keys::QUEUE_PANEL)
                            .is_some());
                if !themed {
                    super::plugin_dom::claim_fill_of(key);
                    super::plugin_dom::claim_border_of(key);
                }
                // TIDAL's grey glass stays over a theme's fill unless the theme
                // replaced the panel's background (TIDAL 2.46.0, captured: Blur's
                // 25 % grey and Abyss Neptune's 80 % black give TIDAL's grey 27
                // and 21, not near black).
                if themed && super::plugin_dom::queue_glass() {
                    let corners =
                        super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::QUEUE_PANEL)
                            .and_then(|look| look.corners)
                            .unwrap_or(egui::CornerRadius::same(12));
                    ui.painter().rect_filled(panel, corners, QUEUE_GLASS);
                }
                let stroke = if themed {
                    egui::Stroke::NONE
                } else {
                    egui::Stroke::new(1.0, floating_border(&palette, over_now_playing))
                };
                let fill = if themed {
                    egui::Color32::TRANSPARENT
                } else {
                    floating_fill(&palette, over_now_playing)
                };
                (
                    fill,
                    stroke,
                    egui::CornerRadius::same(12),
                    !over_now_playing && !themed,
                )
            };
            let frame = Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(corners)
                // Over the now-playing view the panel is see-through, and a
                // shadow would show through it.
                .shadow(if use_shadow {
                    FLOATING_SHADOW
                } else {
                    egui::epaint::Shadow::NONE
                })
                // TIDAL's title sits lower than its sides' 16 points.
                .inner_margin(Margin {
                    left: 16,
                    right: 16,
                    top: FLOATING_TOP_PAD as i8,
                    bottom: 16,
                });
            frame.show(ui, |ui| {
                // The frame's stroke lies inside the panel's box, as TIDAL's
                // `border-box` 1-point border does: the panel ends at its
                // 334 by 985, not a point further each way.
                let inner = rect.size()
                    - egui::vec2(32.0, FLOATING_TOP_PAD + 16.0)
                    - egui::Vec2::splat(2.0 * stroke.width);
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                if native.is_some() {
                    let queue = crate::native_theme::RegionKind::Queue;
                    super::on_region::show(app, ui, queue, floating_contents);
                } else {
                    // Under a theme the panel's words are TIDAL's own colours.
                    let page_palette = app.palette;
                    app.palette = super::plugin_dom::tidal_panel_text(
                        page_palette,
                        super::plugin_dom::SidePanel::Queue,
                    );
                    floating_contents(app, ui);
                    app.palette = page_palette;
                }
            });
        });
}

/// The panel's glass over the now-playing view, whose dark cover a light
/// theme's would let through under the panel's dark words.
fn over_view(app: &App, ctx: &egui::Context, fill: egui::Color32) -> egui::Color32 {
    let over = super::now_playing::slide(ctx, super::now_playing::open(app));
    let queue = crate::native_theme::RegionKind::Queue;
    let words = super::on_region::palette(&app.palette, queue);
    if over <= 0.0 || words.dark == super::now_playing::palette(app, ctx).dark {
        return fill;
    }
    crate::motion::blend(fill, crate::native_theme::over_view(fill, &words), over)
}

/// The panel's corners under the active native theme.
pub(super) fn native_corners() -> egui::CornerRadius {
    let panel = crate::native_theme::active().map_or(12.0, |nt| nt.corners.panel);
    egui::CornerRadius::same(panel.clamp(0.0, 255.0).round() as u8)
}

/// TIDAL's queue glass, `linear-gradient(rgba(60, 60, 60, .35),
/// rgba(70, 70, 70, .35))`, at its middle.
const QUEUE_GLASS: egui::Color32 = egui::Color32::from_rgba_premultiplied(23, 23, 23, 89);

/// The panel is fully opaque, so page text behind it never shows through:
/// TIDAL desktop's #171717. Over the now-playing view, where only the
/// view's backdrop lies behind it, TIDAL darkens what is behind by 30 %
/// instead.
fn floating_fill(palette: &theme::Palette, over_now_playing: bool) -> egui::Color32 {
    if over_now_playing && palette.tidal_dark() {
        egui::Color32::from_black_alpha(77)
    } else if palette.tidal_dark() {
        // A theme's root base colour tints TIDAL's own panel.
        super::plugin_dom::token_queue_fill().unwrap_or(egui::Color32::from_gray(23))
    } else if palette.dark && !over_now_playing {
        // A dark theme's own surfaces leave TIDAL's panel as it is: its
        // grey glass (`linear-gradient(rgba(60,60,60,.35),
        // rgba(70,70,70,.35))` with a backdrop blur) over the theme's page,
        // or over its root base colour (TIDAL 2.46.0, captured: Tidalify's
        // grey 18 page gives 33, Tidal Amoled's black 21, Meteor Night's
        // blue page a blue grey). The page is `main`'s fill as the theme
        // paints it.
        super::plugin_dom::token_queue_fill().unwrap_or_else(|| {
            // What lies under the panel is the page's own fill; a native
            // theme's panel keeps to the theme's.
            if crate::native_theme::is_active() {
                return dark_fill(palette);
            }
            let main = crate::luna::dom_anchors::keys::MAIN;
            glass_over(super::plugin_dom::surface(main, palette.window))
        })
    } else {
        palette.panel.to_opaque()
    }
}

/// TIDAL's grey glass over the page of a dark `palette`.
pub(crate) fn dark_fill(palette: &theme::Palette) -> egui::Color32 {
    if palette.tidal_dark() {
        egui::Color32::from_gray(23)
    } else {
        glass_over(palette.window)
    }
}

fn glass_over(page: egui::Color32) -> egui::Color32 {
    if page.to_opaque() == egui::Color32::BLACK {
        egui::Color32::from_gray(23)
    } else {
        super::plugin_dom::queue_fill_from(page)
    }
}

/// The panel's 1-point border: #2e2e2e on TIDAL's black, palette outline in
/// Light mode / light themes, and translucent white over Now Playing or dark themes.
fn floating_border(palette: &theme::Palette, over_now_playing: bool) -> egui::Color32 {
    if over_now_playing {
        egui::Color32::from_white_alpha(26)
    } else if !palette.dark {
        palette.outline
    } else if !palette.tidal_dark() {
        egui::Color32::from_white_alpha(26)
    } else {
        egui::Color32::from_gray(46)
    }
}

fn floating_contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let offer_save = offers_save(app);
    let mut close = false;
    let mut save = false;
    let luna = super::plugin_dom::on();
    if luna {
        super::plugin_slots::inline(
            ui,
            crate::luna::dom_anchors::keys::QUEUE_HEADER,
            crate::luna::dom::Position::Prepend,
        );
    }
    egui::Sides::new().show(
        ui,
        |ui| {
            // A plugin may rewrite the heading (a translation).
            let native = gettext(locale, "Play queue");
            let color = super::plugin_dom::queue_title_color().unwrap_or(palette.text);
            let galley = super::plugin_dom::queue_title_galley(
                ui,
                super::plugin_dom::text(crate::luna::dom_anchors::keys::QUEUE_TITLE, &native)
                    .into_owned(),
                super::plugin_dom::themed_font(
                    crate::luna::dom_anchors::keys::QUEUE_TITLE,
                    theme::bold(19.0),
                    700,
                ),
                color,
            );
            let title = ui.add(egui::Label::new(galley).selectable(false));
            if luna {
                super::plugin_slots::inline(
                    ui,
                    crate::luna::dom_anchors::keys::QUEUE_TITLE,
                    crate::luna::dom::Position::Append,
                );
                let text = gettext(locale, "Play queue").to_string();
                let rect = super::plugin_dom::rect(title.rect);
                super::plugin_dom::note(|f| f.queue_title = Some((text, rect)));
            }
        },
        |ui| {
            let close_button = queue_header_icon_button(
                ui,
                crate::luna::dom_anchors::keys::QUEUE_CLOSE,
                Icon::X,
                16.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Close"),
            );
            close = close_button.clicked();
            let save_button = save_button_response(ui, &palette, offer_save, locale);
            save = save_button.as_ref().is_some_and(egui::Response::clicked);
            if luna {
                super::plugin_slots::inline(
                    ui,
                    crate::luna::dom_anchors::keys::QUEUE_HEADER,
                    crate::luna::dom::Position::Append,
                );
                // The header's buttons, as TIDAL's `playqueue-header` holds them.
                let rect = |r: &egui::Response| super::plugin_dom::rect(r.rect);
                let buttons = [save_button.as_ref().and_then(rect), rect(&close_button)];
                super::plugin_dom::note(|f| f.queue_header_buttons = buttons);
            }
        },
    );
    if luna {
        // Plugins put things under the title (total-play-time's fork).
        super::plugin_slots::inline(
            ui,
            crate::luna::dom_anchors::keys::QUEUE_TITLE,
            crate::luna::dom::Position::After,
        );
    }
    if close {
        app.actions.push(Action::ToggleQueuePanel);
    }
    if save {
        app.actions.push(Action::SaveQueueAsPlaylist);
    }
    ui.add_space(14.0);
    if !app.recents.loading
        && !app.recents.complete
        && app.recents.items.is_empty()
        && app.recents.error.is_none()
    {
        app.actions.push(Action::LoadMoreRecents);
    }
    // One list, like TIDAL's: History, then the song playing, then what
    // plays next, all in this single scroll area. The wheel anywhere on the
    // panel scrolls the whole list.
    let ctx = ui.ctx().clone();
    let follow_id = egui::Id::new("floating-queue-follow");
    let mut follow: QueueFollow = ctx
        .data(|data| data.get_temp(follow_id))
        .unwrap_or_default();
    let mut area = egui::ScrollArea::vertical()
        .id_salt(FLOATING_SCROLL)
        .auto_shrink([false, false]);
    // Until the user scrolls, "Playing from" is kept at the top, so History
    // sits above it, reachable by scrolling up. A song change moves it.
    let put_at = follow.top.filter(|_| follow.active);
    if let Some(top) = put_at {
        area = area.vertical_scroll_offset(top);
    }
    let prev_scroll_style = super::apply_scrollbar_theme(ui);
    let output = area.show(ui, |ui| {
        if let Some(prev) = &prev_scroll_style {
            *ui.style_mut() = (**prev).clone();
        }
        // A heading whose row was not drawn last frame is no row's.
        take_heading(ui);
        floating_history(app, ui);
        let top = ui.cursor().top() - ui.min_rect().top();
        // The queue's own rows keep their drag and drop.
        contents(app, ui, true);
        top
    });
    if let Some(prev) = prev_scroll_style {
        *ui.style_mut() = (*prev).clone();
    }
    if let Some(put_at) = put_at {
        // The area ended up somewhere else than where it was put: the user
        // scrolled (wheel, scrollbar, or a drag at the edge), so stop.
        let max = (output.content_size.y - output.inner_rect.height()).max(0.0);
        if (output.state.offset.y - put_at.min(max)).abs() > 1.0 {
            follow.active = false;
        }
    }
    follow.top = Some(output.inner);
    ctx.data_mut(|data| data.insert_temp(follow_id, follow));
}

const FLOATING_SCROLL: &str = "floating-queue-scroll";

/// Whether the panel still keeps "Playing from" at its top (the user has
/// not scrolled since it opened) and where that is in the list.
#[derive(Clone, Copy)]
struct QueueFollow {
    active: bool,
    top: Option<f32>,
}

impl Default for QueueFollow {
    fn default() -> Self {
        Self {
            active: true,
            top: None,
        }
    }
}

/// A row is 60 apart: a 44-point cover with two lines beside it (TIDAL
/// desktop's play queue).
const ROW: f32 = 60.0;
/// The cover at the left of a row.
const ROW_COVER: f32 = 44.0;

fn floating_history(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    // History: the songs played before this one in this context, newest
    // last. Hidden while empty. Part of the panel's one list.
    if !app.queue_history.is_empty() {
        let label = gettext(locale, "History");
        let words = theme::text(ui, label.as_ref(), theme::bold(14.0), palette.text).rect;
        let line = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), words.y_range());
        pend_heading(ui, true, &label, line, words, None, None, None);
        ui.add_space(10.0);
        let gap = ui.spacing().item_spacing.y;
        let count = app.queue_history.len();
        widgets::virtual_rows(ui, count, ROW + gap, |ui, index| {
            let width = ui.available_width();
            let item = PlayableItem::Track(app.queue_history[index].clone().into());
            ui.scope(|ui| {
                ui.multiply_opacity(0.55);
                floating_row(app, ui, &item, FloatingRow::History(index));
            });
            ui.allocate_space(egui::vec2(width, gap));
        });
        ui.add_space(30.0);
    }
}

/// "Playing from: <context>" (the context an accent link) with Clear at
/// the right when `clear`. True when Clear was clicked.
fn from_heading(
    app: &mut App,
    ui: &mut egui::Ui,
    label: &str,
    from: Option<crate::model::PlayingFrom>,
    clear: bool,
) -> bool {
    let palette = app.palette;
    let mut cleared = false;
    // Without a context there is nothing to name, as before.
    if from.is_none() && !clear && label == gettext(app.locale, "Playing from") {
        return false;
    }
    // Luna: the words' box, the prefix's, the link's and Clear's.
    let mut words = egui::Rect::NOTHING;
    let mut prefix_box = None;
    let mut link_box = None;
    let mut clear_box = None;
    egui::Sides::new().shrink_left().show(
        ui,
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            match from {
                Some(from) => {
                    let prefix =
                        theme::text(ui, format!("{label}: "), theme::bold(14.0), palette.text).rect;
                    prefix_box = Some(prefix);
                    let link = egui::RichText::new(&from.name)
                        .font(theme::bold(14.0))
                        .color(source_link_ink(&palette))
                        .underline();
                    let response = ui.add(
                        egui::Label::new(link)
                            .truncate()
                            .sense(egui::Sense::click()),
                    );
                    words = prefix.union(response.rect);
                    link_box = Some((from.name.clone(), response.rect));
                    if let Some(page) = from.page
                        && response.clicked()
                    {
                        app.actions.push(Action::Open(page));
                    }
                }
                None => {
                    words = theme::text(ui, label, theme::bold(14.0), palette.text).rect;
                }
            }
        },
        |ui| {
            if clear {
                let response = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(gettext(app.locale, "Clear"))
                                .font(theme::semibold(14.0))
                                .color(palette.secondary),
                        )
                        .selectable(false)
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let label = gettext(app.locale, "Clear queue");
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_ref())
                });
                clear_box = Some(response.rect);
                cleared = response.clicked();
            }
        },
    );
    let line = egui::Rect::from_x_y_ranges(
        ui.max_rect().x_range(),
        clear_box.map_or(words, |c| words.union(c)).y_range(),
    );
    pend_heading(
        ui, false, label, line, words, prefix_box, link_box, clear_box,
    );
    ui.add_space(10.0);
    cleared
}

/// The colour of the "Playing from" link: under a theme TIDAL draws it in
/// the heading's colour, underlined (the cotton candy family's white, Tidal
/// Light's black); without one it stays the accent.
fn source_link_ink(palette: &crate::theme::Palette) -> egui::Color32 {
    if palette.themed {
        palette.text
    } else {
        palette.accent
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FloatingRow {
    History(usize),
    Current,
    /// A song after the playing one, by its queue position, drawn `shift`
    /// points off its place while rows part around a drag.
    Queue {
        index: usize,
        shift: f32,
    },
}

/// One song in the floating queue. The playing one sits on a light fill
/// with its title in the accent and a speaker over the cover; songs the
/// rest a "…" on hover.
fn floating_row(app: &mut App, ui: &mut egui::Ui, item: &PlayableItem, kind: FloatingRow) {
    let palette = app.palette;
    let width = ui.available_width();
    let queue_index = match kind {
        FloatingRow::Queue { index, .. } => Some(index),
        _ => None,
    };
    let sense = if queue_index.is_some() {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, ROW), sense);
    let rect = match kind {
        FloatingRow::Queue { shift, .. } => rect.translate(egui::vec2(0.0, shift)),
        _ => rect,
    };
    let current = kind == FloatingRow::Current;
    // Luna: TIDAL 2.46.0's `div[data-test=playqueue-item]`, its cover, title
    // and artist links, which plugins read, rewrite, hide and give other
    // pictures.
    let key = super::plugin_dom::on().then(|| {
        crate::luna::dom_anchors::keys::queue_item(&match kind {
            FloatingRow::History(index) => format!("history:{index}"),
            FloatingRow::Current => "current".to_string(),
            FloatingRow::Queue { index, .. } => format!("next:{index}"),
        })
    });
    let part = |name: &str| key.as_ref().map(|key| format!("{key}:{name}"));
    let drawn = |name: Option<String>| {
        name.is_none_or(|k| super::plugin_dom::shown(&k) == super::plugin_dom::Shown::Drawn)
    };
    // A row a plugin hid is an empty slot, as in TIDAL's virtual list, and
    // takes no input; it is still described, so the rule that hides it
    // keeps matching it.
    if !drawn(key.clone()) {
        let heading = take_heading(ui);
        note_queue_row(app, item, kind, key.as_deref(), rect, [None; 4], heading);
        return;
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            gettext(app.locale, "Play {title}, {subtitle}")
                .replace("{title}", item.name())
                .replace("{subtitle}", &item.subtitle()),
        )
    });
    // Songs the user queued move by drag and drop, as the queue page's.
    if let Some(index) = queue_index
        && response.drag_started_by(egui::PointerButton::Primary)
    {
        let from = (index < app.queued_rows_len() && app.queue_locally_reorderable())
            .then(|| ("queue".to_string(), index as u32));
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            crate::model::DragTrack {
                title: item.name().to_string(),
                image: item.image(64).map(str::to_string),
                items: vec![item.clone()],
                from,
                source_playlist: None,
            },
        );
    }
    let hovered = ui.rect_contains_pointer(rect);
    // TIDAL's row as a theme has it in this state, else the native fill.
    super::plugin_dom::paint_queue_row(
        ui,
        rect,
        current,
        hovered,
        egui::CornerRadius::same(6),
        if current || hovered {
            if palette.dark {
                egui::Color32::from_white_alpha(if current { 22 } else { 12 })
            } else {
                egui::Color32::from_black_alpha(if current { 20 } else { 12 })
            }
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    let cover = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 2.0, rect.center().y - ROW_COVER / 2.0),
        egui::vec2(ROW_COVER, ROW_COVER),
    );
    let picture = key
        .as_deref()
        .and_then(|key| super::plugin_dom::picture(|| format!("{key}:img")));
    let cover_shown = drawn(part("cover-box")) && drawn(part("img"));
    if cover_shown {
        widgets::paint_cover(
            ui,
            &palette,
            picture.as_deref().or(item.image(80)),
            cover,
            2.0,
            Icon::Music,
            Some(app.backend.art()),
        );
    }
    let ink = super::player_bar::title_ink(app, current);
    if current {
        ui.painter().rect_filled(
            cover,
            egui::CornerRadius::same(2),
            egui::Color32::from_black_alpha(110),
        );
        Icon::Volume2.image(palette.on_cover(ink), 16.0).paint_at(
            ui,
            egui::Rect::from_center_size(cover.center(), egui::vec2(16.0, 16.0)),
        );
    }
    let button = 28.0;
    let text = egui::Rect::from_min_max(
        egui::pos2(cover.right() + 12.0, rect.top()),
        egui::pos2(rect.right() - button - 4.0, rect.bottom()),
    );
    let line = |top: f32| {
        egui::Rect::from_min_max(
            egui::pos2(text.left(), rect.top() + top),
            egui::pos2(text.right(), rect.top() + top + 20.0),
        )
    };
    let words = match part("title") {
        Some(title) => super::plugin_dom::text(&title, app.row_title(item)),
        None => std::borrow::Cow::Borrowed(app.row_title(item)),
    };
    // The size and weight a theme's rules give TIDAL's row title and artist
    // line (`p._titleText_6563d98`, `span._artistText_73966a1` and its
    // links), else the queue's own.
    let title_font = match part("title") {
        Some(title) => super::plugin_dom::themed_font(&title, theme::semibold(14.0), 600),
        None => theme::semibold(14.0),
    };
    let artist_font = match part("artists") {
        Some(line) => {
            let link = part("artist:0").unwrap_or_default();
            let size =
                super::plugin_dom::font_size(&link).or_else(|| super::plugin_dom::font_size(&line));
            let weight = super::plugin_dom::font_weight(&link)
                .or_else(|| super::plugin_dom::font_weight(&line));
            if size.is_none() && weight.is_none() {
                theme::medium(13.0)
            } else {
                super::plugin_dom::font_at(size.unwrap_or(13.0), weight.unwrap_or(500))
            }
        }
        None => theme::medium(13.0),
    };
    let (themed_title, themed_artist) = key
        .as_deref()
        .map(|k| super::plugin_dom::queue_row_colors(k, current))
        .unwrap_or((None, None));
    let title_color = themed_title.unwrap_or(ink);
    let title = widgets::ellipsized(ui, &words, title_font, title_color, text.width(), 1);
    let mut title_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(line(10.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    if drawn(part("title-link")) && drawn(part("title")) {
        title_ui.add(egui::Label::new(title).selectable(false));
    }
    // The title's words, TIDAL's link and `p` (the line is its box's).
    let title_words = title_ui.min_rect();
    let PlayableItem::Track(track) = item;
    let artists = match &key {
        Some(key) => {
            super::plugin_dom::artist_names(&track.artists, |i| format!("{key}:artist:{i}"))
                .into_owned()
        }
        None => track.artists.clone(),
    };
    let mut artists_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(line(30.0))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let mut artist_links = Vec::new();
    if drawn(part("artists")) {
        let (rest, hover) = super::now_playing::queue_name_colors(&app.palette);
        let colors = match themed_artist {
            Some(c) => (c, c),
            None => (rest, hover),
        };
        artist_links =
            super::now_playing::names_in(app, &mut artists_ui, &artists, artist_font, colors);
    }
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(rect.right() - button, rect.top()),
                rect.max,
            ))
            .layout(Layout::right_to_left(Align::Center)),
    );
    // TIDAL: a cross removes any song after the playing one; the history
    // and the playing song have a "..." menu, always shown.
    let action_rect;
    if let Some(index) = queue_index
        && app.can_remove_from_queue(index)
    {
        let remove = theme::icon_button(
            &mut right,
            Icon::X,
            14.0,
            palette.secondary,
            palette.text,
            &gettext(app.locale, "Remove"),
        );
        action_rect = remove.rect;
        if remove.clicked() {
            app.actions.push(Action::RemoveFromQueue {
                rows: vec![(index, item.uri().to_string())],
            });
        }
    } else {
        let more = theme::icon_button(
            &mut right,
            Icon::Ellipsis,
            14.0,
            palette.secondary,
            palette.text,
            &gettext(app.locale, "More"),
        );
        action_rect = more.rect;
        widgets::show_menu_popup(&more, None, palette, |ui| {
            widgets::item_menu(ui, app, item, None, None);
        });
    }
    if let Some(row_key) = key.as_deref() {
        super::plugin_slots::inline(&mut right, row_key, crate::luna::dom::Position::Append);
    }
    let heading = take_heading(ui);
    note_queue_row(
        app,
        item,
        kind,
        key.as_deref(),
        rect,
        [
            Some(cover),
            Some(line(10.0)),
            Some(line(30.0)),
            Some(action_rect),
        ],
        heading,
    );
    if let Some(row_key) = key.as_deref() {
        super::plugin_slots::column(ui, row_key, crate::luna::dom::Position::After);
    }
    if key.is_some() {
        let words = title_words
            .is_positive()
            .then(|| super::plugin_dom::rect(title_words))
            .flatten();
        let links: Vec<_> = artist_links
            .iter()
            .map(|r| super::plugin_dom::rect(*r))
            .collect();
        super::plugin_dom::note(|f| {
            if let Some(row) = f.queue_rows.last_mut() {
                row.title_words = words;
                row.artist_links = links;
            }
        });
    }
    let menu_key = match kind {
        FloatingRow::History(index) => ("history", index),
        FloatingRow::Current => ("current", 0),
        FloatingRow::Queue { index, .. } => ("queue", index),
    };
    let (menu_context, menu_index) = match queue_index {
        Some(index) => (Some(RowContext::Queue), Some(index)),
        None => (None, None),
    };
    widgets::show_context_menu(
        &response,
        Some(ui.make_persistent_id(("floating-queue-menu", menu_key))),
        palette,
        |ui| widgets::item_menu(ui, app, item, menu_context.as_ref(), menu_index),
    );
    // A History row goes back to its song with one click, like TIDAL.
    if matches!(kind, FloatingRow::History(_)) {
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            app.actions
                .push(Action::PlayHistory(item.uri().to_string()));
        }
    }
    // A Next up row skips to its song with one click, like TIDAL's play
    // queue. The second click of a double-click is left alone: the played
    // row has gone, so it would land on the next one and skip again.
    if let FloatingRow::Queue { index, .. } = kind {
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() && !response.double_clicked() {
            app.actions.push(Action::PlayFromRow {
                context: RowContext::Queue,
                uri: item.uri().to_string(),
                index: index as u32,
            });
        }
    }
}

/// One drawn row of the open queue for Luna's document, `rects` being its
/// cover, title, artist line and button.
fn note_queue_row(
    app: &App,
    item: &PlayableItem,
    kind: FloatingRow,
    key: Option<&str>,
    rect: egui::Rect,
    rects: [Option<egui::Rect>; 4],
    heading: Option<crate::luna::dom_anchors::QueueHeading>,
) {
    let Some(key) = key else {
        return;
    };
    let PlayableItem::Track(track) = item;
    let [cover, title, artists, action] = rects.map(|r| r.and_then(super::plugin_dom::rect));
    let row = crate::luna::dom_anchors::QueueRow {
        id: key.strip_prefix("queue-item:").unwrap_or(key).to_string(),
        priority: match kind {
            FloatingRow::History(_) => "priority_history",
            FloatingRow::Queue { index, .. } if index < app.queued_rows_len() => "priority_keep",
            _ => "priority_none",
        },
        now_playing: kind == FloatingRow::Current,
        track_id: super::plugin_dom::uri_id(item.uri()),
        title: app.row_title(item).to_string(),
        artists: super::plugin_dom::artist_links(&track.artists),
        cover_url: item.image(80).map(str::to_string),
        removable: matches!(kind, FloatingRow::Queue { index, .. } if app.can_remove_from_queue(index)),
        rect: super::plugin_dom::rect(rect),
        cover_rect: cover,
        title_rect: title,
        title_words: None,
        artist_rect: artists,
        artist_links: Vec::new(),
        action_rect: action,
        heading,
    };
    super::plugin_dom::note(|f| f.queue_rows.push(row));
}

/// Where a heading of the open queue waits for the row drawn under it.
const PENDING_HEADING: &str = "floating-queue-heading";

/// Notes for Luna's document that the heading `label` was drawn on the
/// line `line`: its words in `words`, the context's link and Clear in
/// their boxes. The next row drawn carries it.
#[allow(clippy::too_many_arguments)]
fn pend_heading(
    ui: &egui::Ui,
    sticky: bool,
    label: &str,
    line: egui::Rect,
    words: egui::Rect,
    prefix: Option<egui::Rect>,
    link: Option<(String, egui::Rect)>,
    clear: Option<egui::Rect>,
) {
    if !super::plugin_dom::on() {
        return;
    }
    let rect = super::plugin_dom::rect;
    let heading = crate::luna::dom_anchors::QueueHeading {
        sticky,
        rect: rect(line),
        words: rect(words),
        prefix: prefix.and_then(rect),
        label: label.to_string(),
        link: link.map(|(name, r)| (name, rect(r))),
        clear: clear.and_then(rect),
    };
    ui.data_mut(|d| d.insert_temp(egui::Id::new(PENDING_HEADING), heading));
}

/// The heading drawn just above the row being drawn, if any.
fn take_heading(ui: &egui::Ui) -> Option<crate::luna::dom_anchors::QueueHeading> {
    ui.data_mut(|d| d.remove_temp(egui::Id::new(PENDING_HEADING)))
}

#[cfg(test)]
mod history_click_tests {
    use super::*;

    fn app() -> App {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-history-click-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        App::new(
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
        )
    }

    /// Under a theme the "Playing from" link is the heading's colour, as
    /// in TIDAL (it was the accent: cyan under the cotton candy family,
    /// whose links are white); without one it keeps the accent.
    #[test]
    fn the_source_link_takes_the_headings_colour_under_a_theme() {
        let plain = crate::theme::Palette::dark();
        assert_eq!(super::source_link_ink(&plain), plain.accent);
        let themed = crate::theme::Palette {
            themed: true,
            text: egui::Color32::from_rgb(250, 240, 245),
            accent: egui::Color32::from_rgb(0, 200, 210),
            ..plain
        };
        assert_eq!(super::source_link_ink(&themed), themed.text);
    }

    /// A single click on a History row inside its scroll area plays it.
    #[test]
    fn clicking_a_history_row_emits_play_history() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = app();
        app.queue_history = (0..5)
            .map(|n| crate::api::models::Track {
                uri: format!("tidal:track:{n}"),
                name: format!("Song {n}"),
                ..Default::default()
            })
            .collect();
        let run = |app: &mut App, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(500.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| floating_history(app, ui),
            );
            output.textures_delta.clear();
        };
        run(&mut app, vec![]);
        // Scrolled to the newest, the last rows are in view; the row near
        // the bottom of the History area is "Song 4" or just above it.
        let pos = egui::pos2(100.0, 150.0);
        for pressed in [false, true, false] {
            run(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(
            matches!(app.actions.as_slice(), [Action::PlayHistory(uri)] if uri.starts_with("tidal:track:")),
            "{:?}",
            app.actions
        );
    }

    /// A later page of the Recent tab that failed waits for Retry: the
    /// list's end staying on screen must not ask again on every pass.
    #[test]
    fn a_failed_page_of_recents_is_not_asked_for_again_by_itself() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = app();
        app.network_reachable = true;
        app.recents_view = vec![crate::api::models::PlayHistory {
            track: crate::api::models::Track {
                uri: "tidal:track:1".into(),
                name: "Song".into(),
                ..Default::default()
            },
            played_at: None,
            context: None,
        }];
        app.recents.loaded_once = true;
        app.recents.error = Some("no".into());
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::recents_contents(&mut app, ui);
            });
            output.textures_delta.clear();
        }
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::LoadMoreRecents)),
            "{:?}",
            app.actions
        );
    }

    /// Clicks on a Next up row in the panel: each press and release at the
    /// row's middle, starting at each of the given times (seconds).
    fn click_next_up(app: &mut App, presses: &[f64]) {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let item = PlayableItem::Track(
            crate::api::models::Track {
                uri: "tidal:track:7".into(),
                name: "Song 7".into(),
                ..Default::default()
            }
            .into(),
        );
        let pos = egui::pos2(100.0, 20.0);
        let run = |app: &mut App, time: f64, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(400.0, 200.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    floating_row(
                        app,
                        ui,
                        &item,
                        FloatingRow::Queue {
                            index: 0,
                            shift: 0.0,
                        },
                    )
                },
            );
            output.textures_delta.clear();
        };
        run(app, 0.0, vec![egui::Event::PointerMoved(pos)]);
        for &at in presses {
            for (dt, pressed) in [(0.0, true), (0.05, false)] {
                run(
                    app,
                    at + dt,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        }
    }

    fn plays(app: &App) -> usize {
        app.actions
            .iter()
            .filter(|a| {
                matches!(a, Action::PlayFromRow { context: RowContext::Queue, uri, index: 0 }
                    if uri == "tidal:track:7")
            })
            .count()
    }

    /// One click on a Next up row skips to it, as on a History row and in
    /// TIDAL's play queue.
    #[test]
    fn one_click_on_a_next_up_row_skips_to_it() {
        let mut app = app();
        click_next_up(&mut app, &[1.0]);
        assert_eq!(plays(&app), 1, "{:?}", app.actions);
    }

    /// A double-click skips once: its second click would otherwise land on
    /// the row that moved up into the played one's place and skip again.
    #[test]
    fn a_double_click_on_a_next_up_row_skips_once() {
        let mut app = app();
        click_next_up(&mut app, &[1.0, 1.15]);
        assert_eq!(plays(&app), 1, "{:?}", app.actions);
    }
}

#[cfg(test)]
mod opaque_tests {
    use super::*;

    #[test]
    fn the_floating_panel_is_opaque_in_both_themes() {
        for palette in [theme::Palette::dark(), theme::Palette::light()] {
            assert_eq!(floating_fill(&palette, false).a(), 255);
        }
        // TIDAL desktop's #171717 over the page.
        assert_eq!(
            floating_fill(&theme::Palette::dark(), false),
            egui::Color32::from_gray(23)
        );
    }

    /// A dark theme with its own surfaces (no TIDAL base token) leaves
    /// TIDAL's queue panel its grey glass over the theme's page (TIDAL
    /// 2.46.0, captured: Tidal Amoled's black page under the panel gives 21,
    /// Meteor Night's blue page a blue grey). Tidalfast used the theme's
    /// panel colour, near black (8 under Tidal Amoled, where TIDAL's is 21).
    #[test]
    fn a_dark_themes_page_shows_through_tidals_queue_glass() {
        let mut palette = theme::Palette::dark();
        palette.themed = true;
        palette.own_surfaces = false;
        palette.window = egui::Color32::from_rgb(6, 11, 28);
        palette.panel = egui::Color32::from_rgb(4, 8, 20);
        assert_eq!(
            floating_fill(&palette, false),
            super::super::plugin_dom::queue_fill_from(egui::Color32::from_rgb(6, 11, 28))
        );
        palette.window = egui::Color32::BLACK;
        assert_eq!(floating_fill(&palette, false), egui::Color32::from_gray(23));
    }

    #[test]
    fn over_the_now_playing_view_the_panel_darkens_what_is_behind_as_tidal_does() {
        let dark = floating_fill(&theme::Palette::dark(), true);
        assert_eq!(dark, egui::Color32::from_black_alpha(77));
        // Light keeps its opaque panel.
        assert_eq!(floating_fill(&theme::Palette::light(), true).a(), 255);
    }
}

#[cfg(test)]
mod one_scroll_tests {
    use super::*;
    use crate::api::models::{Queue, Track};

    fn track(n: usize) -> Track {
        Track {
            uri: format!("tidal:track:{n}"),
            name: format!("Song {n}"),
            ..Default::default()
        }
    }

    fn app() -> App {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-one-scroll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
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
        app.queue_history = (0..30).map(track).collect();
        app.queue = Loadable::Loaded(Queue {
            currently_playing: Some(PlayableItem::Track(track(100).into())),
            queue: (101..160)
                .map(|n| PlayableItem::Track(track(n).into()))
                .collect(),
        });
        app
    }

    struct Frames {
        ctx: egui::Context,
        time: f64,
        ui_id: egui::Id,
    }

    impl Frames {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            Self {
                ctx,
                time: 0.0,
                ui_id: egui::Id::NULL,
            }
        }

        fn run(&mut self, app: &mut App, events: Vec<egui::Event>) {
            self.time += 0.05;
            let ui_id = &mut self.ui_id;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(400.0, 600.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    *ui_id = ui.id();
                    ui.set_max_size(egui::vec2(368.0, 568.0));
                    floating_contents(app, ui);
                },
            );
            output.textures_delta.clear();
        }

        fn offset(&self, salt: &str) -> Option<f32> {
            let id = self.ui_id.with(egui::IdSalt::new(salt));
            egui::containers::scroll_area::State::load(&self.ctx, id).map(|state| state.offset.y)
        }

        fn panel_offset(&self) -> f32 {
            self.offset(FLOATING_SCROLL).expect("the panel scrolls")
        }

        fn open(&mut self, app: &mut App) {
            for _ in 0..4 {
                self.run(app, vec![]);
            }
        }

        fn wheel(&mut self, app: &mut App, y: f32) {
            let pos = egui::pos2(100.0, 120.0);
            for step in 0..12 {
                let mut events = vec![egui::Event::PointerMoved(pos)];
                if step == 0 {
                    events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, y),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                self.run(app, events);
            }
        }
    }

    /// The labels of the accessibility nodes of one frame of the panel, with
    /// the pointer parked outside it.
    fn labels(frames: &mut Frames, app: &mut App) -> Vec<String> {
        frames.time += 0.05;
        let ui_id = &mut frames.ui_id;
        let mut output = frames.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(400.0, 600.0),
                )),
                time: Some(frames.time),
                ..Default::default()
            },
            |ui| {
                *ui_id = ui.id();
                ui.set_max_size(egui::vec2(368.0, 568.0));
                floating_contents(app, ui);
            },
        );
        output.textures_delta.clear();
        output
            .platform_output
            .accesskit_update
            .map(|update| {
                update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The words painted in one frame of the panel (headings are text,
    /// not widgets).
    fn painted(frames: &mut Frames, app: &mut App) -> Vec<String> {
        frames.time += 0.05;
        let mut output = frames.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(400.0, 600.0),
                )),
                time: Some(frames.time),
                ..Default::default()
            },
            |ui| {
                ui.set_max_size(egui::vec2(368.0, 568.0));
                floating_contents(app, ui);
            },
        );
        output.textures_delta.clear();
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_string()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &output.shapes {
            texts(&clipped.shape, &mut found);
        }
        found
    }

    fn local_app() -> App {
        let mut app = app();
        app.auth = crate::backend::AuthStatus::Connected {
            username: "alice".into(),
        };
        app.local_ready = true;
        app.local.track = Some(crate::player::LocalTrack {
            uri: "tidal:track:100".into(),
            ..Default::default()
        });
        app.local.playback = crate::player::Playback::Playing;
        app
    }

    /// TIDAL: every History row and the playing song have their "..." menu
    /// without hovering, and every row after the playing one a cross, Next up
    /// rows included.
    #[test]
    fn history_and_playing_rows_show_more_and_every_upcoming_row_a_cross() {
        let mut app = local_app();
        let mut frames = Frames::new();
        frames.ctx.enable_accesskit();
        frames.open(&mut app);
        frames.wheel(&mut app, 200.0);
        let shown = labels(&mut frames, &mut app);
        let count = |name: &str| shown.iter().filter(|label| *label == name).count();
        assert!(count("More") >= 3, "History rows show \"...\": {shown:?}");
        frames.open(&mut app);
        let mut app = local_app();
        app.queue_history.clear();
        let mut frames = Frames::new();
        frames.ctx.enable_accesskit();
        frames.open(&mut app);
        let shown = labels(&mut frames, &mut app);
        let count = |name: &str| shown.iter().filter(|label| *label == name).count();
        assert_eq!(count("More"), 1, "the playing song has its menu: {shown:?}");
        assert!(
            count("Remove") >= 8,
            "every visible upcoming row has a cross: {shown:?}"
        );
    }

    /// TIDAL 2.46.0's queue rows are `div[data-test=playqueue-item]` with
    /// their cover's `img`, title and artist links, which plugins rewrite
    /// (uwu-ifier, translators), hide and give other pictures. Tidalfast's
    /// rows were not in the document: a plugin's words never showed and a
    /// hidden row stayed. A hidden row is an empty slot, still described.
    #[test]
    fn plugins_rewrite_and_hide_the_queue_rows() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        use crate::luna::dom_anchors::keys;
        let mut app = local_app();
        let mut frames = Frames::new();
        super::super::plugin_dom::test_overlay(Some(DomOverlay::default()));
        frames.open(&mut app);
        let rows = super::super::plugin_dom::test_take_queue_rows();
        let current = rows
            .iter()
            .find(|r| r.now_playing)
            .expect("the playing song's row is described")
            .clone();
        assert_eq!(current.id, "current");
        let next = rows
            .iter()
            .find(|r| r.id == "next:0")
            .expect("the first song to come is described")
            .clone();
        assert!(next.removable && next.title_rect.is_some(), "{next:?}");
        let mut o = DomOverlay {
            version: 2,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            format!("{}:title", keys::queue_item("current")),
            HostOverride {
                text: Some("Wewwitten by a pwugin".into()),
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            keys::queue_item("next:0"),
            HostOverride {
                style: Style {
                    display: Some("none".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let shown = painted(&mut frames, &mut app);
        let rows = super::super::plugin_dom::test_take_queue_rows();
        super::super::plugin_dom::test_overlay(None);
        assert!(
            shown.iter().any(|t| t == "Wewwitten by a pwugin"),
            "{shown:?}"
        );
        assert!(!shown.contains(&current.title), "{shown:?}");
        assert!(!shown.contains(&next.title), "the hidden row: {shown:?}");
        assert!(
            rows.iter().any(|r| r.id == "next:0"),
            "the hidden row is still described"
        );
    }

    /// The size and weight a theme's rules give a queue row's title and
    /// artist line are the ones its words are painted in (TIDAL 2.46.0 under
    /// the cotton candy family: 94 % of 14 at weight 600); the queue's own
    /// fonts otherwise.
    #[test]
    fn a_queue_rows_words_take_the_themes_size() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        use crate::luna::dom_anchors::keys;
        let mut app = local_app();
        if let Loadable::Loaded(queue) = &mut app.queue
            && let Some(PlayableItem::Track(track)) = &mut queue.currently_playing
        {
            std::sync::Arc::make_mut(track).artists = vec![crate::api::models::ArtistRef {
                id: Some("5".into()),
                name: "Artist Five".into(),
                ..Default::default()
            }];
        }
        let mut frames = Frames::new();
        super::super::plugin_dom::test_overlay(Some(DomOverlay::default()));
        frames.open(&mut app);
        let rows = super::super::plugin_dom::test_take_queue_rows();
        let current = rows
            .iter()
            .find(|r| r.now_playing)
            .expect("the playing song's row is described")
            .clone();
        let mut o = DomOverlay {
            version: 2,
            ..DomOverlay::default()
        };
        let sized = |size: &str, weight: Option<&str>| HostOverride {
            style: Style {
                font_size: Some(size.into()),
                font_weight: weight.map(Into::into),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let row = keys::queue_item("current");
        o.hosts
            .insert(format!("{row}:title"), sized("9px", Some("700")));
        o.hosts
            .insert(format!("{row}:artists"), sized("8px", Some("700")));
        o.hosts
            .insert(format!("{row}:artist:0"), sized("7px", None));
        super::super::plugin_dom::test_overlay(Some(o));
        frames.time += 0.05;
        let mut output = frames.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(400.0, 600.0),
                )),
                time: Some(frames.time),
                ..Default::default()
            },
            |ui| {
                ui.set_max_size(egui::vec2(368.0, 568.0));
                floating_contents(&mut app, ui);
            },
        );
        super::super::plugin_dom::test_overlay(None);
        output.textures_delta.clear();
        fn sizes(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::Shape::Text(text) => {
                    if let Some(s) = text.galley.job.sections.first() {
                        out.push((text.galley.text().to_string(), s.format.font_id.size));
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| sizes(shape, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &output.shapes {
            sizes(&clipped.shape, &mut found);
        }
        let size_of = |words: &str| {
            found
                .iter()
                .find(|(t, _)| t == words)
                .map(|(_, s)| *s)
                .unwrap_or_else(|| panic!("{words:?} not painted: {found:?}"))
        };
        assert_eq!(size_of(&current.title), 9.0);
        assert_eq!(size_of("Artist Five"), 7.0);
    }

    /// A list of songs (a search's, a shelf's) has no name: its rows sit
    /// under "Next up", never under a "Next up from" with nothing after it.
    #[test]
    fn next_up_of_a_list_of_songs_names_nothing() {
        let mut app = app();
        assert_eq!(app.playing_from(), None);
        let mut frames = Frames::new();
        frames.open(&mut app);
        let shown = painted(&mut frames, &mut app);
        assert!(
            !shown.iter().any(|label| label.starts_with("Next up from")),
            "{shown:?}"
        );
        assert!(shown.iter().any(|label| label == "Next up"), "{shown:?}");
    }

    /// A theme's rules that reach TIDAL's queue panel without painting a
    /// box (a font, `filter: none`: Giorgeous, Minimalist Black) leave the
    /// panel's own fill (TIDAL 2.46.0, captured: its grey glass, 21 over the
    /// black page). Tidalfast took any rule as the theme's box and drew the
    /// panel see-through, a hole onto the window.
    #[test]
    fn a_themes_rules_without_a_box_keep_the_queue_panels_fill() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let mut app = app();
        app.show_queue_panel = true;
        let mut o = DomOverlay::default();
        o.hosts.insert(
            crate::luna::dom_anchors::keys::QUEUE_PANEL.to_string(),
            HostOverride {
                style: Style {
                    font_family: Some("Doto, sans-serif".into()),
                    filter: Some("none".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut fills = Vec::new();
        for frame in 0..40 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(1280.0, 800.0),
                    )),
                    time: Some(f64::from(frame) * 0.1),
                    ..Default::default()
                },
                |ui| floating_panel(&mut app, ui),
            );
            output.textures_delta.clear();
            fills.clear();
            let mut stack: Vec<&egui::Shape> = output.shapes.iter().map(|c| &c.shape).collect();
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Vec(v) => stack.extend(v.iter()),
                    egui::Shape::Rect(r) if r.rect.width() > 320.0 => fills.push(r.fill),
                    _ => {}
                }
            }
        }
        super::super::plugin_dom::test_overlay(None);
        assert!(
            fills.contains(&egui::Color32::from_gray(23)),
            "the panel keeps TIDAL's fill: {fills:?}"
        );
    }

    /// A theme's colour on the queue panel lies under TIDAL's grey glass
    /// when its rules leave the glass in place (TIDAL 2.46.0, captured:
    /// Abyss Neptune's 80 % black panel is TIDAL's grey 21, Blur's 25 %
    /// grey 27). Tidalfast drew the theme's colour alone, near black.
    #[test]
    fn tidals_queue_glass_lies_over_a_themes_panel_colour() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let mut app = app();
        app.show_queue_panel = true;
        let mut o = DomOverlay::default();
        o.hosts.insert(
            crate::luna::dom_anchors::keys::QUEUE_PANEL.to_string(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(0, 0, 0, 0.8)".into()),
                    ..Style::default()
                },
                glass: true,
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut fills = Vec::new();
        for frame in 0..40 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(1280.0, 800.0),
                    )),
                    time: Some(f64::from(frame) * 0.1),
                    ..Default::default()
                },
                |ui| floating_panel(&mut app, ui),
            );
            output.textures_delta.clear();
            fills.clear();
            let mut stack: Vec<&egui::Shape> = output.shapes.iter().map(|c| &c.shape).collect();
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Vec(v) => stack.extend(v.iter()),
                    egui::Shape::Rect(r) if r.rect.width() > 320.0 => fills.push(r.fill),
                    _ => {}
                }
            }
        }
        super::super::plugin_dom::test_overlay(None);
        assert!(fills.contains(&QUEUE_GLASS), "{fills:?}");
    }

    /// A themed panel's fill is painted before the frame, so the frame's
    /// own shadow (a filled, blurred box) lay over it and darkened it.
    #[test]
    fn a_themed_panels_shadow_lies_under_its_fill() {
        let mut app = app();
        app.show_queue_panel = true;
        let fill = egui::Color32::from_rgb(40, 52, 80);
        let mut variant = crate::native_theme::ThemeVariant::default();
        variant.regions.queue.fill = Some(fill);
        let resolved = crate::native_theme::resolve_variant("test:queue".into(), &variant, true, 1);
        let fill = resolved.region(crate::native_theme::RegionKind::Queue).fill;
        assert_eq!(fill.a(), 255);
        app.palette = resolved.palette;
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut boxes = Vec::new();
        for frame in 0..40 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(1280.0, 800.0),
                    )),
                    time: Some(f64::from(frame) * 0.1),
                    ..Default::default()
                },
                |ui| floating_panel(&mut app, ui),
            );
            output.textures_delta.clear();
            // The panel's own boxes, in paint order.
            fn walk(shape: &egui::Shape, out: &mut Vec<(egui::Color32, f32)>) {
                match shape {
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    egui::Shape::Rect(r) if r.rect.width() > 320.0 => {
                        out.push((r.fill, r.blur_width))
                    }
                    _ => {}
                }
            }
            boxes.clear();
            output
                .shapes
                .iter()
                .for_each(|c| walk(&c.shape, &mut boxes));
        }
        crate::native_theme::clear();
        let filled = boxes
            .iter()
            .position(|(c, _)| *c == fill)
            .unwrap_or_else(|| panic!("the theme's fill is painted: {boxes:?}"));
        assert!(
            boxes.iter().any(|(_, blur)| *blur > 0.0),
            "the panel keeps its shadow: {boxes:?}"
        );
        assert!(
            boxes[filled..].iter().all(|(_, blur)| *blur == 0.0),
            "no shadow over the fill: {boxes:?}"
        );
    }

    #[test]
    fn opening_puts_playing_from_at_the_top_with_history_above() {
        let mut app = app();
        let mut frames = Frames::new();
        frames.open(&mut app);
        // 30 History rows of 56 plus their gaps sit above the viewport.
        let offset = frames.panel_offset();
        assert!(offset > 30.0 * 56.0, "{offset}");
    }

    #[test]
    fn the_wheel_over_the_panel_scrolls_the_whole_list_up_into_history() {
        let mut app = app();
        let mut frames = Frames::new();
        frames.open(&mut app);
        let open = frames.panel_offset();
        frames.wheel(&mut app, 200.0);
        let up = frames.panel_offset();
        assert!(up < open - 100.0, "{open} -> {up}");
        // The user's place is kept: nothing pulls it back.
        for _ in 0..5 {
            frames.run(&mut app, vec![]);
        }
        assert_eq!(frames.panel_offset(), up);
    }

    #[test]
    fn a_song_change_moves_the_list_only_while_the_user_has_not_scrolled() {
        let mut app = app();
        let mut frames = Frames::new();
        frames.open(&mut app);
        let open = frames.panel_offset();
        // The song just left joins History.
        app.queue_history.push(track(99));
        for _ in 0..3 {
            frames.run(&mut app, vec![]);
        }
        let followed = frames.panel_offset();
        assert!(followed > open + 40.0, "{open} -> {followed}");
        frames.wheel(&mut app, 200.0);
        let scrolled = frames.panel_offset();
        app.queue_history.push(track(98));
        for _ in 0..3 {
            frames.run(&mut app, vec![]);
        }
        assert_eq!(frames.panel_offset(), scrolled);
    }
}

#[cfg(test)]
mod beside_page_tests {
    use super::page_reserve;
    use egui::{Rect, pos2};

    /// The page gives the open panel its width; closed, it keeps what it has.
    #[test]
    fn the_page_gives_the_open_queue_its_width() {
        let page = Rect::from_min_max(pos2(240.0, 60.0), pos2(1400.0, 800.0));
        // The panel's left edge at 1072: its 318 points and a 10 point margin.
        assert_eq!(page_reserve(true, page, 1072.0), 336.0);
        assert_eq!(page_reserve(false, page, 1072.0), 0.0);
        // A panel past the page's far edge takes nothing from it.
        assert_eq!(page_reserve(true, page, 1500.0), 0.0);
    }

    /// TIDAL at 1000 points (its `_base` captures n01, n10): the page lies
    /// beside the open panel there too, narrowed to end 8 before it, and the
    /// panel covers none of it. Tidalfast kept the page 585 wide and laid
    /// the panel over its right side (a see-through panel showed the page
    /// through it).
    #[test]
    fn a_narrow_window_narrows_the_page_beside_the_open_queue() {
        // 1000 wide: sidebar 240, the panel's left edge at 1000 - 8 - 334.
        let page = Rect::from_min_max(pos2(240.0, 60.0), pos2(1000.0, 1100.0));
        let panel_left = 1000.0 - 8.0 - 334.0;
        let reserve = page_reserve(true, page, panel_left);
        assert_eq!(page.right() - reserve, panel_left - 8.0);
        // A window narrower than the sidebar and the panel: no page left,
        // never less.
        let tiny = Rect::from_min_max(pos2(240.0, 60.0), pos2(500.0, 600.0));
        assert_eq!(page_reserve(true, tiny, 158.0), tiny.width());
    }

    #[test]
    fn queue_header_icon_button_paints_circular_themed_fill_on_top() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        use crate::luna::dom_anchors::keys;
        use crate::theme::Icon;
        use egui::{Color32, CornerRadius, Shape};

        let blue = Color32::from_rgb(137, 180, 250);
        let mut o = DomOverlay {
            version: 210,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::QUEUE_CLOSE.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(137, 180, 250)".into()),
                    color: Some("rgb(17, 17, 27)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = super::queue_header_icon_button(
                ui,
                keys::QUEUE_CLOSE,
                Icon::X,
                16.0,
                Color32::LIGHT_GRAY,
                Color32::WHITE,
                "Close",
            );
        });
        out.textures_delta.clear();
        super::super::plugin_dom::test_overlay(None);

        let mut circular_blue = false;
        for clipped in &out.shapes {
            if let Shape::Rect(r) = &clipped.shape
                && r.fill == blue
                && r.corner_radius == CornerRadius::same(127)
            {
                circular_blue = true;
            }
        }
        assert!(
            circular_blue,
            "themed queue header button must paint its circular fill natively on top of the panel"
        );
    }

    #[test]
    fn floating_border_uses_palette_outline_in_light_mode() {
        let light = crate::theme::Palette::light();
        assert_eq!(super::floating_border(&light, false), light.outline);
        assert_eq!(
            super::floating_border(&light, true),
            egui::Color32::from_white_alpha(26)
        );
        let dark = crate::theme::Palette::dark();
        assert_eq!(
            super::floating_border(&dark, false),
            egui::Color32::from_gray(46)
        );
    }

    #[test]
    fn queue_over_fullscreen_lyrics_and_light_floating_row_use_expected_fills() {
        let root = crate::paths::unique_test_dir("queue-lyrics-light");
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
        app.lyrics_fullscreen = Some(true);
        assert!(
            super::super::now_playing::open(&app),
            "fullscreen lyrics must count as now_playing::open for translucent queue styling"
        );

        let item = crate::api::models::PlayableItem::Track(
            crate::api::models::Track {
                id: Some("1".into()),
                uri: "tidal:track:1".into(),
                name: "Current Song".into(),
                ..Default::default()
            }
            .into(),
        );
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(380.0, 120.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::floating_row(&mut app, ui, &item, super::FloatingRow::Current);
            },
        );
        out.textures_delta.clear();
        let current_fill = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.corner_radius == egui::CornerRadius::same(6) => {
                    Some(r.fill)
                }
                _ => None,
            })
            .expect("current Light-mode queue row fill");
        assert_eq!(
            current_fill,
            egui::Color32::from_black_alpha(20),
            "Light-mode current floating_row must use dark-alpha fill"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_queue_renders_items_and_accepts_track_drop_when_playing_next_is_empty() {
        let root = crate::paths::unique_test_dir("queue-offline-and-drop");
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
        app.settings.offline_mode = true;
        app.network_reachable = false;
        let current = crate::api::models::Track {
            id: Some("1".into()),
            uri: "tidal:track:1".into(),
            name: "Local Playing".into(),
            duration_ms: 180_000,
            ..Default::default()
        };
        let upcoming = crate::api::models::Track {
            id: Some("2".into()),
            uri: "tidal:track:2".into(),
            name: "Context Next Up".into(),
            duration_ms: 210_000,
            ..Default::default()
        };
        app.local.track = Some(crate::tidal_engine::LocalTrack {
            uri: current.uri.clone(),
            title: current.name.clone(),
            artists: Vec::new(),
            album: String::new(),
            album_artist: None,
            art_url: None,
            art_small_url: None,
            duration_ms: current.duration_ms,
            album_uri: None,
            isrc: None,
            track_number: None,
            disc_number: None,
        });
        app.local.playback = crate::tidal_engine::Playback::Playing;
        app.queue = crate::model::Loadable::Loaded(crate::api::models::Queue {
            currently_playing: Some(crate::api::models::PlayableItem::Track(current.into())),
            queue: vec![crate::api::models::PlayableItem::Track(upcoming.into())],
        });

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(380.0, 480.0));

        // Offline queue renders the local queue normally rather than "Offline mode is on".
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                super::contents(&mut app, ui, true);
            },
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
            texts.iter().any(|t| t == "Context Next Up"),
            "offline queue must show upcoming local items, got {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("Offline mode")),
            "offline queue with local items must not show Offline mode blank, got {texts:?}"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, feature = "demo"))]
mod frame_cost_tests {
    use super::*;

    /// The queue page built the address of every queued song on each frame,
    /// only to know whether to offer "Save as playlist".
    #[test]
    fn a_queue_frame_does_not_copy_the_songs_out_of_sight() {
        let run = |count: usize| {
            let root = crate::paths::unique_test_dir("queue-frame-cost");
            let ctx = egui::Context::default();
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
            app.attach(&ctx);
            crate::demo::populate(&mut app);
            app.remote = None;
            app.reveal_theme_changes = false;
            let crate::model::Loadable::Loaded(queue) = &mut app.queue else {
                panic!("the sample queue");
            };
            queue.queue = vec![queue.queue[0].clone(); count];
            app.open(crate::model::Page::Queue);
            let mut frame = || {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    app.background_frame(ui.ctx());
                    app.frame_ui(ui);
                });
                out.textures_delta.clear();
            };
            for _ in 0..10 {
                frame();
            }
            let allocations = (0..5)
                .map(|_| {
                    let before = crate::bench::thread_allocations();
                    frame();
                    crate::bench::thread_allocations() - before
                })
                .min()
                .unwrap();
            app.backend.shutdown();
            let _ = std::fs::remove_dir_all(&root);
            allocations
        };
        let (few, many) = (run(60), run(1060));
        assert!(many < few + 500, "{few} allocations, then {many}");
    }
}
