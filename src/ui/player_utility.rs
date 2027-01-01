//! The player bar's utility buttons that open something over the bar:
//! the volume (TIDAL shows its slider in a small popup above the speaker
//! while the pointer is over it) and the sound output picker.

use egui::{Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};

use crate::app::App;
use crate::i18n::gettext;
use crate::model::Action;
use crate::theme::{self, Icon};

use super::widgets::{SliderEvent, wheel_notches};

/// TIDAL hides the volume popup half a second after the pointer leaves.
const VOLUME_LINGER: f64 = 0.5;
/// TIDAL's `._nativeRange`: 32 x 98, radius 8, `#242429`, shadow 0 5 16
/// black 50 %, its top 112 above the button's.
const VOLUME_POPUP: Vec2 = vec2(32.0, 98.0);
const VOLUME_POPUP_RISE: f32 = 112.0;
const VOLUME_POPUP_FILL: Color32 = Color32::from_rgb(0x24, 0x24, 0x29);
/// The range inside: 75 long, a 4-point track of white 10 %, a white fill
/// and a 12 x 4 white thumb.
const VOLUME_TRACK: f32 = 75.0;

/// The speaker for `percent`, as TIDAL picks it: muted at 0, the quieter
/// speaker under half.
pub(super) fn volume_icon(percent: u8) -> Icon {
    match percent {
        0 => Icon::PlayerVolumeMute,
        1..=49 => Icon::PlayerVolumeMid,
        _ => Icon::PlayerVolume,
    }
}

/// Demo shots: `TIDALFAST_DEMO_POPUP=volume`, `sound-output` or
/// `compact-chrome` shows that popup (or compact mode's chrome) without a
/// pointer.
pub(super) fn demo_popup(name: &str) -> bool {
    #[cfg(feature = "demo")]
    return std::env::var("TIDALFAST_DEMO_POPUP").is_ok_and(|value| value == name);
    #[cfg(not(feature = "demo"))]
    {
        let _ = name;
        false
    }
}

/// What the volume control did this frame.
pub(super) struct VolumeOutcome {
    /// The speaker button, for Luna anchors and tooltips.
    pub button: egui::Response,
    /// The popup's rect while it shows.
    pub popup: Option<Rect>,
    pub event: SliderEvent,
}

/// The speaker button (mute) with the volume popup above it while the
/// pointer is over either, or either has keyboard focus. `shown` is the
/// volume to draw, 0 to 100; `wheel` lets the wheel over the button and
/// popup change it by 5.
pub(super) fn volume(
    app: &App,
    ui: &mut egui::Ui,
    shown: u8,
    adjustable: bool,
    popup_allowed: bool,
    wheel: bool,
) -> VolumeOutcome {
    let palette = super::player_bar::bar_palette(app, ui.ctx());
    let glyph = super::player_bar::utility_glyph(crate::luna::dom_anchors::keys::MUTE);
    let name = if shown == 0 {
        gettext(app.locale, "Unmute")
    } else {
        gettext(app.locale, "Mute")
    };
    let button = ui
        .add_enabled_ui(adjustable, |ui| {
            theme::player_icon(
                ui,
                volume_icon(shown),
                16.0,
                glyph.unwrap_or(super::player_bar::rest_ink(&palette)),
                glyph.unwrap_or(palette.text),
                &name,
            )
        })
        .inner;
    super::plugin_dom::note_focus_widget(button.id, crate::luna::dom_anchors::keys::MUTE, false);
    let ctx = ui.ctx().clone();
    let state_id = Id::new("volume-popup");
    let slider_id = Id::new("volume-slider");
    let now = ctx.input(|input| input.time);
    let popup_rect = Rect::from_min_size(
        pos2(
            button.rect.center().x - VOLUME_POPUP.x / 2.0,
            button.rect.center().y - 16.0 - VOLUME_POPUP_RISE,
        ),
        VOLUME_POPUP,
    );
    // When the pointer was last over the button or the popup.
    let last_over = ctx.data(|data| data.get_temp::<f64>(state_id));
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let dragging = ctx.data(|data| data.get_temp::<f32>(slider_id)).is_some();
    let over = button.hovered()
        || dragging
        || (last_over.is_some() && pointer.is_some_and(|pos| popup_rect.contains(pos)));
    let focused = button.has_focus() || ctx.memory(|memory| memory.has_focus(slider_id));
    if over {
        ctx.data_mut(|data| data.insert_temp(state_id, now));
    }
    let lingering = last_over.is_some_and(|at| now - at < VOLUME_LINGER);
    if !over && lingering {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
            (VOLUME_LINGER - (now - last_over.unwrap_or(now))).max(0.0) + 0.01,
        ));
    }
    if !over && !lingering {
        ctx.data_mut(|data| data.remove::<f64>(state_id));
    }
    let open = popup_allowed && (over || lingering || focused || demo_popup("volume"));
    // With no room under the button the tooltip goes above the popup too.
    let mut about = button.clone();
    if open {
        about.interact_rect = about.interact_rect.union(popup_rect);
    }
    about.on_hover_text(name);
    let mut event = SliderEvent::None;
    if wheel && adjustable {
        let notches = wheel_notches(ui, &button);
        if notches != 0 {
            event = SliderEvent::Committed(
                (f32::from(shown) / 100.0 + 0.05 * notches as f32).clamp(0.0, 1.0),
            );
        }
    }
    if !open {
        return VolumeOutcome {
            button,
            popup: None,
            event,
        };
    }
    let label = gettext(app.locale, "Volume (%)");
    egui::Area::new(Id::new("volume-popup-area"))
        .order(egui::Order::Foreground)
        .fixed_pos(popup_rect.min)
        .constrain(false)
        .interactable(true)
        .show(&ctx, |ui| {
            let (fill, ink) = volume_popup_colors(&palette);
            paint_volume_popup(ui, popup_rect, fill);
            let slider = vertical_slider(
                ui,
                slider_id,
                &label,
                f32::from(shown) / 100.0,
                popup_rect,
                adjustable,
                wheel,
                ink,
            );
            if !matches!(slider, SliderEvent::None) {
                event = slider;
            }
        });
    VolumeOutcome {
        button,
        popup: Some(popup_rect),
        event,
    }
}

/// The volume popup's fill and the colour of its range: TIDAL's own dark
/// box and white range, or under a theme its raised surface and words
/// (Tidal Light's pale box with a dark range, as TIDAL draws it there).
/// A theme's `--wave-color-solid-base-brighter` is the box's fill, as in
/// TIDAL (Rose Pine's `#26233a` over its otherwise TIDAL-dark window).
pub(crate) fn volume_popup_colors(palette: &theme::Palette) -> (Color32, Color32) {
    let (base_fill, preferred_ink) = if palette.themed && !palette.own_surfaces {
        (palette.overlay, palette.text)
    } else {
        (VOLUME_POPUP_FILL, Color32::WHITE)
    };
    let fill = super::plugin_dom::token_popup_fill().unwrap_or(base_fill);
    let ink = super::plugin_dom::readable_text(preferred_ink, Color32::TRANSPARENT, fill)
        .unwrap_or_else(|| {
            if super::plugin_dom::contrast(fill, Color32::WHITE)
                >= super::plugin_dom::contrast(fill, Color32::BLACK)
            {
                Color32::WHITE
            } else {
                theme::Palette::light().text
            }
        });
    (fill, ink)
}

/// The popup's body and the tail under it pointing at the speaker.
fn paint_volume_popup(ui: &egui::Ui, rect: Rect, fill: Color32) {
    let painter = ui.painter();
    painter.add(
        egui::epaint::Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(128),
        }
        .as_shape(rect, CornerRadius::same(8)),
    );
    painter.rect_filled(rect, 8.0, fill);
    // TIDAL: a 20-point square turned 45 degrees and cut to its lower half,
    // 4 under the popup: a 7-point point under its middle.
    let tip = pos2(rect.center().x, rect.bottom() + 6.0);
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(rect.center().x - 7.0, rect.bottom() - 1.0),
            pos2(rect.center().x + 7.0, rect.bottom() - 1.0),
            tip,
        ],
        fill,
        Stroke::NONE,
    ));
}

/// TIDAL's range turned upright: drag or click along it, the wheel, the
/// arrow keys, and screen readers' set-value all change it.
#[expect(clippy::too_many_arguments)]
fn vertical_slider(
    ui: &mut egui::Ui,
    id: Id,
    label: &str,
    value: f32,
    popup: Rect,
    enabled: bool,
    wheel: bool,
    ink: Color32,
) -> SliderEvent {
    let track = Rect::from_center_size(popup.center(), vec2(4.0, VOLUME_TRACK));
    // The whole popup takes the pointer, so the thin track is easy to hit.
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let response = ui.interact(popup, id, sense);
    let dragging_value = ui.data(|data| data.get_temp::<f32>(id));
    let pointer_value = response
        .interact_pointer_pos()
        .map(|pos| ((track.bottom() - pos.y) / track.height()).clamp(0.0, 1.0));
    let mut event = SliderEvent::None;
    if enabled {
        if (response.is_pointer_button_down_on() || response.dragged())
            && let Some(v) = pointer_value
        {
            ui.data_mut(|data| data.insert_temp(id, v));
            event = SliderEvent::Dragging(v);
        }
        if response.drag_stopped() || response.clicked() {
            let v = dragging_value.or(pointer_value).unwrap_or(value);
            ui.data_mut(|data| data.remove::<f32>(id));
            event = SliderEvent::Committed(v);
        }
        if wheel {
            let notches = wheel_notches(ui, &response);
            if notches != 0 {
                event = SliderEvent::Committed((value + 0.05 * notches as f32).clamp(0.0, 1.0));
            }
        }
        let focused = response.has_focus();
        if focused {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
        }
        ui.input(|input| {
            use egui::accesskit::{Action as Access, ActionData};
            let mut change = input.num_accesskit_action_requests(response.id, Access::Increment)
                as i32
                - input.num_accesskit_action_requests(response.id, Access::Decrement) as i32;
            if focused {
                change += (input.num_presses(egui::Key::ArrowUp)
                    + input.num_presses(egui::Key::ArrowRight)) as i32
                    - (input.num_presses(egui::Key::ArrowDown)
                        + input.num_presses(egui::Key::ArrowLeft)) as i32;
            }
            if change != 0 {
                event = SliderEvent::Committed((value + change as f32 * 0.05).clamp(0.0, 1.0));
            }
            for request in input.accesskit_action_requests(response.id, Access::SetValue) {
                if let Some(ActionData::NumericValue(value)) = request.data
                    && value.is_finite()
                {
                    event = SliderEvent::Committed((value / 100.0).clamp(0.0, 1.0) as f32);
                }
            }
        });
    }
    let shown = match &event {
        SliderEvent::Dragging(v) | SliderEvent::Committed(v) => *v,
        SliderEvent::None => dragging_value.unwrap_or(value),
    };
    response.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(shown) * 100.0, label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action as Access;
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value_step(5.0);
        node.add_action(Access::SetValue);
        if shown > 0.0 {
            node.add_action(Access::Decrement);
        }
        if shown < 1.0 {
            node.add_action(Access::Increment);
        }
    });
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, ink.gamma_multiply(26.0 / 255.0));
    let fill_top = track.bottom() - track.height() * shown;
    // TIDAL's fill starts 2 px in, so even 0 shows a dot.
    let filled = Rect::from_min_max(
        pos2(track.left(), (fill_top).min(track.bottom() - 2.0)),
        track.max,
    );
    let base = if enabled {
        ink
    } else {
        ink.gamma_multiply(90.0 / 255.0)
    };
    painter.rect_filled(filled, 2.0, base);
    if enabled {
        let thumb = Rect::from_center_size(pos2(track.center().x, fill_top), vec2(12.0, 4.0));
        painter.add(
            egui::epaint::Shadow {
                offset: [1, 1],
                blur: 3,
                spread: 1,
                color: Color32::from_black_alpha(102),
            }
            .as_shape(thumb, CornerRadius::same(2)),
        );
        painter.rect_filled(thumb, 2.0, ink);
    }
    if response.has_focus() {
        theme::focus_ring(ui, &response);
    }
    event
}

/// The output device popover's look, TIDAL's flyout menus: `#2d2d2d`, a
/// white 8 % line, radius 12, padding 4, rows 40 high with radius 12.
const MENU_WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 44.0;
const POPOVER_CHROME: f32 = 8.0 + 36.0 + 9.0 + 56.0 + 4.0;
const MAX_DEVICE_LIST_HEIGHT: f32 = ROW_HEIGHT * 8.0;

fn unplugged_selection<'a>(names: &[String], current: Option<&'a str>) -> Option<&'a str> {
    let selected = current?;
    (!names.iter().any(|name| name == selected)).then_some(selected)
}

/// Computes `(popover_height, list_height)` bounded to `max_height` so the
/// device list scrolls instead of overflowing the window and has no empty void.
fn sound_output_heights(
    device_names: Option<&[String]>,
    current: Option<&str>,
    max_height: f32,
) -> (f32, f32) {
    let rows = match device_names {
        Some(names) => 1 + names.len() + usize::from(unplugged_selection(names, current).is_some()),
        None => 2,
    };
    let ideal_list = rows as f32 * ROW_HEIGHT;
    let available_list = (max_height - POPOVER_CHROME).max(ROW_HEIGHT);
    let list_height = ideal_list.min(available_list).min(MAX_DEVICE_LIST_HEIGHT);
    (POPOVER_CHROME + list_height, list_height)
}

/// Formats an exclusive output's sample bit depth and rate, noting float output.
fn format_device_format(
    locale: crate::i18n::Locale,
    format: crate::tidal_engine::DeviceFormat,
) -> String {
    let bits = if format.valid_bits > 0 {
        format.valid_bits
    } else {
        format.container_bits
    };
    let depth = if format.float {
        format!("{bits}-bit float")
    } else {
        format!("{bits}-bit")
    };
    format!(
        "{} · {} {:.1}kHz",
        gettext(locale, "Exclusive"),
        depth,
        f64::from(format.sample_rate) / 1000.0
    )
}

/// The sound output button. Its popover lists this computer's output
/// devices, the playing one checked, and the bit-perfect (exclusive)
/// switch; choosing a device restarts local playback on it. The list is
/// read on another thread when the popover opens.
pub(super) fn sound_output(app: &mut App, ui: &mut egui::Ui) -> egui::Response {
    let palette = super::player_bar::bar_palette(app, ui.ctx());
    let open_id = Id::new("sound-output-open");
    let open = ui
        .data(|data| data.get_temp::<bool>(open_id))
        .unwrap_or_else(|| demo_popup("sound-output"));
    // Luna: TIDAL's `button[data-test=select-device]` is pressed while its
    // list is open.
    super::plugin_dom::note(|f| {
        if let Some(bar) = f.player.as_mut() {
            bar.sound_output_open = open;
        }
    });
    let glyph = super::player_bar::utility_glyph(crate::luna::dom_anchors::keys::SOUND_OUTPUT);
    let button = theme::player_icon_button(
        ui,
        Icon::PlayerOutput,
        16.0,
        glyph.unwrap_or(if open {
            palette.text
        } else {
            super::player_bar::rest_ink(&palette)
        }),
        glyph.unwrap_or(palette.text),
        &gettext(app.locale, "Sound output"),
    );
    super::plugin_dom::note_focus_widget(
        button.id,
        crate::luna::dom_anchors::keys::SOUND_OUTPUT,
        false,
    );
    let devices = super::settings::DeviceList::current(ui.ctx());
    if button.clicked() {
        if !open {
            devices.look_again(ui.ctx());
        }
        ui.data_mut(|data| data.insert_temp(open_id, !open));
    }
    if !open {
        return button;
    }
    let ctx = ui.ctx().clone();
    let names = devices.names();
    let max_height = (button.rect.top() - 12.0 - ctx.content_rect().top() - 8.0)
        .max(POPOVER_CHROME + ROW_HEIGHT);
    let (height, _) = sound_output_heights(
        names.as_deref(),
        app.settings.audio_device.as_deref(),
        max_height,
    );
    let right = (button.rect.right() + 40.0).min(ctx.content_rect().right() - 8.0);
    let rect = Rect::from_min_size(
        pos2(right - MENU_WIDTH, button.rect.top() - 12.0 - height),
        vec2(MENU_WIDTH, height),
    );
    let area = egui::Area::new(Id::new("sound-output-popover"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(true)
        .show(&ctx, |ui| {
            popover_with_devices(app, ui, rect, names.as_deref());
        });
    // A click elsewhere, or Escape, closes it.
    let clicked_away = ctx.input(|input| input.pointer.any_pressed())
        && ctx
            .input(|input| input.pointer.interact_pos())
            .is_some_and(|pos| !area.response.rect.contains(pos) && !button.rect.contains(pos));
    if clicked_away || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        ctx.data_mut(|data| data.insert_temp(open_id, false));
    }
    button
}

#[cfg(test)]
fn popover(app: &mut App, ui: &mut egui::Ui, rect: Rect, devices: &super::settings::DeviceList) {
    let names = devices.names();
    popover_with_devices(app, ui, rect, names.as_deref());
}

fn popover_with_devices(
    app: &mut App,
    ui: &mut egui::Ui,
    rect: Rect,
    device_names: Option<&[String]>,
) {
    let _ = ui.allocate_rect(rect, Sense::hover());
    let palette = super::widgets::menu_palette(&app.palette);
    let unstyled_dark = palette.unstyled_dark_menu();
    let primary_ink = if unstyled_dark {
        Color32::WHITE
    } else {
        super::widgets::menu_text_color(&palette)
    };
    let secondary_ink = if unstyled_dark {
        Color32::from_white_alpha(140)
    } else {
        super::widgets::menu_secondary_color(&palette)
    };
    let divider_ink = if unstyled_dark {
        Color32::from_white_alpha(20)
    } else {
        palette.menu_separator()
    };
    let skeleton_fill = if unstyled_dark {
        Color32::from_white_alpha(20)
    } else {
        palette.surface
    };
    let painter = ui.painter().clone();
    let boxed = super::theme_boxes::menu(super::widgets::menu_box(&palette));
    painter.add(boxed.shadow.as_shape(rect, boxed.corner_radius));
    painter.rect(
        rect,
        boxed.corner_radius,
        boxed.fill,
        boxed.stroke,
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(4.0);
    let mut y = inner.top() + 4.0;
    painter.text(
        pos2(inner.left() + 12.0, y + 18.0),
        egui::Align2::LEFT_CENTER,
        gettext(app.locale, "Sound output"),
        theme::semibold(14.0),
        secondary_ink,
    );
    y += 36.0;
    let current = app.settings.audio_device.clone();
    let output = app.local.output.clone();
    let mut choice: Option<Option<String>> = None;
    let system = gettext(app.locale, "System default").to_string();
    let mut entries: Vec<(Option<String>, String, bool)> = vec![(None, system, false)];
    let loading = match device_names {
        Some(names) => {
            if let Some(missing) = unplugged_selection(names, current.as_deref()) {
                entries.push((Some(missing.to_owned()), missing.to_owned(), true));
            }
            entries.extend(
                names
                    .iter()
                    .map(|name| (Some(name.clone()), name.clone(), false)),
            );
            false
        }
        None => true,
    };
    let list_height = (rect.height() - POPOVER_CHROME).max(ROW_HEIGHT);
    let list_rect = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), list_height));
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    egui::ScrollArea::vertical()
        .id_salt("sound-output-devices")
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(&mut list_ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, (value, name, unavailable)) in entries.iter().enumerate() {
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
                let selected = *value == current;
                // The exclusive output names the device it holds.
                let held = selected && !*unavailable && output.exclusive;
                if device_row(
                    ui,
                    row,
                    Id::new(("sound-output-row", index)),
                    name,
                    selected,
                    held,
                    *unavailable,
                    &output,
                    &palette,
                    app.locale,
                ) && !selected
                {
                    choice = Some(value.clone());
                }
            }
            if loading {
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), ROW_HEIGHT));
                let bar = Rect::from_min_size(
                    pos2(row.left() + 12.0, row.top() + 14.0),
                    vec2(140.0, 14.0),
                );
                ui.painter().rect_filled(bar, 4.0, skeleton_fill);
            }
        });
    y += list_height;
    // The bit-perfect switch, as in Settings → Playback.
    y += 4.0;
    ui.painter().hline(
        inner.x_range().shrink(8.0),
        y,
        Stroke::new(1.0, divider_ink),
    );
    y += 5.0;
    let row = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), 56.0));
    let label = gettext(app.locale, "Bit-perfect (exclusive mode)");
    let mut on = app.settings.bit_perfect;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row.shrink2(vec2(12.0, 8.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    if super::widgets::switch(&mut child, &palette, &label, &mut on).changed() {
        app.settings.bit_perfect = on;
        app.actions.push(Action::SettingsChanged);
        app.actions.push(Action::RestartEngine);
    }
    let text_rect = Rect::from_min_max(
        row.min + vec2(12.0, 0.0),
        pos2(row.right() - 64.0, row.bottom()),
    );
    let status = if output.bit_perfect {
        Some(gettext(app.locale, "Bit-perfect").to_string())
    } else if output.bit_perfect_requested {
        output.fallback_reason.clone()
    } else {
        None
    };
    let label_y = if status.is_some() {
        row.center().y - 9.0
    } else {
        row.center().y
    };
    let galley = ui.painter().layout(
        label.to_string(),
        theme::semibold(14.0),
        primary_ink,
        text_rect.width(),
    );
    ui.painter().galley(
        pos2(text_rect.left(), label_y - galley.size().y / 2.0),
        galley,
        primary_ink,
    );
    if let Some(status) = status {
        let status_color = if output.bit_perfect {
            if unstyled_dark {
                super::quality_pill::TEAL
            } else {
                palette.accent
            }
        } else {
            secondary_ink
        };
        let mut job = egui::text::LayoutJob::simple_singleline(
            status.clone(),
            theme::regular(12.0),
            status_color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width());
        let galley = ui.painter().layout_job(job);
        let elided = galley.elided;
        let status_pos = pos2(text_rect.left(), row.center().y + 3.0);
        let status_rect = Rect::from_min_size(status_pos, galley.size());
        let clip = ui.painter().with_clip_rect(text_rect);
        clip.galley(status_pos, galley, status_color);
        if elided {
            ui.interact(
                status_rect.intersect(text_rect),
                Id::new("sound-output-status-tooltip"),
                Sense::hover(),
            )
            .on_hover_text(status);
        }
    }
    if let Some(device) = choice {
        app.actions.push(Action::SetOutputDevice(device));
    }
}

/// One device: its name, a check when it plays there, and under it the
/// format the exclusive output holds it at.
#[allow(clippy::too_many_arguments)]
fn device_row(
    ui: &mut egui::Ui,
    row: Rect,
    id: Id,
    name: &str,
    selected: bool,
    held: bool,
    unavailable: bool,
    output: &crate::tidal_engine::OutputStatus,
    palette: &theme::Palette,
    locale: crate::i18n::Locale,
) -> bool {
    let unstyled_dark = palette.unstyled_dark_menu();
    let primary_ink = if unstyled_dark {
        Color32::WHITE
    } else {
        super::widgets::menu_text_color(palette)
    };
    let secondary_ink = if unstyled_dark {
        Color32::from_white_alpha(140)
    } else {
        super::widgets::menu_secondary_color(palette)
    };
    let response = ui.interact(row, id, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, name)
    });
    let hover = crate::motion::progress(
        ui.ctx(),
        id.with("hover"),
        response.hovered(),
        crate::motion::tidal::HOVER,
    );
    if hover > 0.0 {
        let hover_fill = if unstyled_dark {
            Color32::from_white_alpha((20.0 * hover) as u8)
        } else {
            super::widgets::action_hover(palette).gamma_multiply(hover)
        };
        ui.painter().rect_filled(row, 12.0, hover_fill);
    }
    let text_color = if selected || response.hovered() {
        primary_ink
    } else {
        secondary_ink
    };
    let text_rect = Rect::from_min_max(
        row.min + vec2(12.0, 0.0),
        pos2(row.right() - 40.0, row.bottom()),
    );
    let detail = if unavailable {
        Some(gettext(locale, "(Unavailable)").to_string())
    } else if held {
        Some(
            output
                .device_format
                .map(|format| format_device_format(locale, format))
                .unwrap_or_else(|| gettext(locale, "Exclusive").to_string()),
        )
    } else {
        None
    };
    let painter = ui.painter().with_clip_rect(text_rect);
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        theme::semibold(14.0),
        text_color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width());
    let galley = painter.layout_job(job);
    let name_y = if detail.is_some() {
        row.center().y - 8.0
    } else {
        row.center().y
    };
    painter.galley(
        Pos2::new(text_rect.left(), name_y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    if let Some(detail) = detail {
        painter.text(
            pos2(text_rect.left(), row.center().y + 10.0),
            egui::Align2::LEFT_CENTER,
            detail,
            theme::regular(12.0),
            secondary_ink,
        );
    }
    if selected {
        theme::paint_icon(
            ui,
            Icon::Check,
            Rect::from_center_size(pos2(row.right() - 22.0, row.center().y), Vec2::splat(16.0)),
            16.0,
            primary_ink,
        );
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speaker_follows_tidals_steps() {
        assert_eq!(volume_icon(0), Icon::PlayerVolumeMute);
        assert_eq!(volume_icon(49), Icon::PlayerVolumeMid);
        assert_eq!(volume_icon(50), Icon::PlayerVolume);
        assert_eq!(volume_icon(100), Icon::PlayerVolume);
    }

    /// An app and the folder it keeps its files in.
    fn test_app(palette: theme::Palette) -> (App, std::path::PathBuf) {
        let root = crate::paths::unique_test_dir("player-utility-test");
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
        app.palette = palette;
        (app, root)
    }

    /// In a bar at the window's foot there is no room for a tooltip under
    /// the button: the speaker's lay on the foot of the volume popup.
    #[test]
    fn the_speakers_tooltip_keeps_off_the_volume_popup() {
        let palette = theme::Palette::dark();
        let (app, root) = test_app(palette);
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &palette);
        let (mut button, mut popup) = (Rect::NOTHING, None);
        let mut tooltip = None;
        for frame in 0..30 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                time: Some(f64::from(frame) * 0.1),
                ..Default::default()
            };
            if (1..3).contains(&frame) {
                let over = button.center() + vec2(frame as f32, 0.0);
                input.events.push(egui::Event::PointerMoved(over));
            }
            let mut out = ctx.run_ui(input, |ui| {
                let at = Rect::from_center_size(pos2(200.0, 256.0), Vec2::splat(28.0));
                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(at));
                let volume = volume(&app, &mut bar, 60, true, true, false);
                (button, popup) = (volume.button.rect, volume.popup);
            });
            out.textures_delta.clear();
            tooltip = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Mute" => Some(t.visual_bounding_rect()),
                _ => None,
            });
        }
        drop(app);
        let _ = std::fs::remove_dir_all(&root);
        let (tooltip, popup) = (tooltip.expect("a tooltip"), popup.expect("a popup"));
        assert!(!tooltip.intersects(popup), "{tooltip:?} on {popup:?}");
    }

    fn collect_text_colors(shape: &egui::Shape, out: &mut Vec<(String, Color32)>) {
        match shape {
            egui::Shape::Text(text) => {
                let color = text
                    .galley
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.color)
                    .filter(|&c| c != Color32::PLACEHOLDER)
                    .unwrap_or(text.fallback_color);
                out.push((text.galley.text().to_string(), color));
            }
            egui::Shape::Vec(shapes) => shapes
                .iter()
                .for_each(|inner| collect_text_colors(inner, out)),
            _ => {}
        }
    }

    fn render_popover_texts(palette: theme::Palette) -> Vec<(String, Color32)> {
        let (mut app, root) = test_app(palette);
        app.local.output.bit_perfect = true;
        let devices = super::super::settings::DeviceList::default();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &palette);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(MENU_WIDTH, 220.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                popover(&mut app, ui, rect, &devices);
            },
        );
        out.textures_delta.clear();
        let _ = std::fs::remove_dir_all(&root);
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_text_colors(&clipped.shape, &mut texts);
        }
        texts
    }

    #[test]
    fn sound_output_popover_contrasts_in_light_mode_and_preserves_unstyled_dark_menus() {
        // Light mode: labels must have >= 4.5:1 contrast against white menu_bg,
        // and Bit-perfect status must use palette.accent rather than TEAL.
        let light = theme::Palette::light();
        let light_bg = light.menu_bg();
        let light_texts = render_popover_texts(light);
        let color_of = |texts: &[(String, Color32)], needle: &str| {
            texts
                .iter()
                .find(|(text, _)| text == needle)
                .map(|(_, c)| *c)
                .unwrap_or_else(|| panic!("{needle:?} not painted in {texts:?}"))
        };
        for label in [
            "Sound output",
            "System default",
            "Bit-perfect (exclusive mode)",
        ] {
            let color = color_of(&light_texts, label);
            let ratio = super::super::plugin_dom::contrast(
                super::super::plugin_dom::opaque_over(color, light_bg),
                light_bg,
            );
            assert!(
                ratio >= 4.5,
                "{label:?} color {color:?} has low contrast ({ratio:.2}) on light menu_bg {light_bg:?}"
            );
        }
        assert_eq!(
            color_of(&light_texts, "Bit-perfect"),
            light.accent,
            "Bit-perfect status in light mode must use palette.accent"
        );

        // Dark mode and light-page themes with unstyled #2d2d2d menus keep
        // TIDAL's white / white_alpha(140) / TEAL colors.
        let unstyled_light = theme::Palette {
            themed: true,
            own_menu: false,
            overlay: theme::Palette::TIDAL_MENU,
            ..theme::Palette::light()
        };
        assert!(unstyled_light.unstyled_dark_menu());
        for palette in [theme::Palette::dark(), unstyled_light] {
            let texts = render_popover_texts(palette);
            assert_eq!(
                color_of(&texts, "Sound output"),
                Color32::from_white_alpha(140)
            );
            assert_eq!(color_of(&texts, "System default"), Color32::WHITE);
            assert_eq!(
                color_of(&texts, "Bit-perfect (exclusive mode)"),
                Color32::WHITE
            );
            assert_eq!(
                color_of(&texts, "Bit-perfect"),
                crate::ui::quality_pill::TEAL
            );
        }
    }

    #[test]
    fn volume_popup_colors_recomputes_ink_when_token_popup_fill_is_dark() {
        use crate::luna::dom::DomOverlay;
        let mut sugarcoat = theme::Palette::light();
        sugarcoat.themed = true;
        sugarcoat.own_surfaces = false;
        sugarcoat.overlay = Color32::from_rgb(0xff, 0xe8, 0xf2);
        sugarcoat.text = Color32::BLACK;

        let vars = [("--wave-color-solid-base-brighter", "#2d2d2d")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        super::super::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            vars,
            ..DomOverlay::default()
        }));
        let (fill, ink) = volume_popup_colors(&sugarcoat);
        super::super::plugin_dom::test_overlay(None);

        assert_eq!(fill, crate::theme::Palette::TIDAL_MENU);
        assert_eq!(
            ink,
            Color32::WHITE,
            "dark token_popup_fill with dark palette text must flip range ink to white"
        );
        assert!(super::super::plugin_dom::contrast(ink, fill) >= 4.5);
    }

    #[test]
    fn sound_output_popover_heights_unplugged_device_and_float_format() {
        // Exact height for 2 devices has no extra 44px blank row at the bottom.
        let two = vec!["Speakers".to_string(), "Headphones".to_string()];
        let (height, list_height) = sound_output_heights(Some(&two), None, 600.0);
        assert_eq!(list_height, 3.0 * ROW_HEIGHT);
        assert_eq!(height, POPOVER_CHROME + 3.0 * ROW_HEIGHT);

        // Many devices stay bounded within max_height and MAX_DEVICE_LIST_HEIGHT.
        let many: Vec<String> = (1..=15).map(|i| format!("Device {i}")).collect();
        let (bounded_h, bounded_list) = sound_output_heights(Some(&many), None, 400.0);
        assert!(bounded_h <= 400.0, "height {bounded_h} exceeded viewport");
        assert!(bounded_list <= MAX_DEVICE_LIST_HEIGHT);

        // Unplugged selected device adds an (Unavailable) checked row.
        assert_eq!(unplugged_selection(&two, Some("USB DAC")), Some("USB DAC"));
        assert_eq!(unplugged_selection(&two, Some("Speakers")), None);

        let root = crate::paths::unique_test_dir("sound-output-unplugged");
        let mut app = App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            crate::settings::Settings {
                audio_device: Some("USB DAC".into()),
                ..Default::default()
            },
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let (h, _) = sound_output_heights(Some(&two), app.settings.audio_device.as_deref(), 600.0);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(MENU_WIDTH, h));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                popover_with_devices(&mut app, ui, rect, Some(&two));
            },
        );
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_text_colors(&clipped.shape, &mut texts);
        }
        assert!(
            texts.iter().any(|(t, _)| t == "USB DAC"),
            "expected unplugged device row in {texts:?}"
        );
        assert!(
            texts.iter().any(|(t, _)| t == "(Unavailable)"),
            "expected (Unavailable) label in {texts:?}"
        );

        // 32-bit float format reports "32-bit float".
        let float_fmt = crate::tidal_engine::DeviceFormat {
            sample_rate: 48_000,
            channels: 2,
            container_bits: 32,
            valid_bits: 32,
            float: true,
        };
        assert_eq!(
            format_device_format(crate::i18n::Locale::English, float_fmt),
            "Exclusive · 32-bit float 48.0kHz"
        );
        let int_fmt = crate::tidal_engine::DeviceFormat {
            sample_rate: 96_000,
            channels: 2,
            container_bits: 24,
            valid_bits: 24,
            float: false,
        };
        assert_eq!(
            format_device_format(crate::i18n::Locale::English, int_fmt),
            "Exclusive · 24-bit 96.0kHz"
        );

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
