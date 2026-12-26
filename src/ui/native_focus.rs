//! Native egui -> Luna DOM focus bridge (`:focus`, `:focus-within`, `:focus-visible`).
//!
//! Native controls that correspond to a TIDAL anchor register their `egui::Id`
//! each frame via [`note_focus_widget`]. At frame end, [`sync_native_focus`]
//! inspects `ctx.memory(|m| m.focused())`, detects anchor focus transitions,
//! and dispatches real `blur` / `focus` events into `dom.js` (`moveFocus`).
//!
//! For text inputs (`text_input == true`), both pointer clicks and keyboard
//! navigation activate `:focus` / `:focus-within` / `:focus-visible`. For
//! non-text controls (buttons, nav rows, sliders), new focus activations are
//! gated on `keyboard_driven` so mouse clicks do not spuriously light up
//! `:focus-visible` outlines, while an existing keyboard-focused control stays
//! focused across subsequent idle frames until focus leaves it.

use std::cell::RefCell;

use serde_json::json;

use crate::luna::Luna;
use crate::luna::dom::{DomEvent, DomTarget};

#[derive(Default)]
struct FocusRegistry {
    /// Per-frame `(egui_id, host_key, text_input)` registrations.
    widgets: Vec<(egui::Id, String, bool)>,
    /// Last focused anchor sent to `dom.js`: `(host_key, focus_visible)`.
    last_focused: Option<(String, bool)>,
}

thread_local! {
    static FOCUS: RefCell<FocusRegistry> = RefCell::new(FocusRegistry::default());
}

/// Clears per-frame widget registrations at frame start while retaining
/// `last_focused` across frames for change detection.
pub(super) fn begin_frame() {
    FOCUS.with(|f| f.borrow_mut().widgets.clear());
}

/// Resets all tracked focus state when Luna stops or goes dormant.
pub(super) fn reset() {
    FOCUS.with(|f| {
        let mut f = f.borrow_mut();
        f.widgets.clear();
        f.last_focused = None;
    });
}

/// Registers a native egui widget (`id`) as backing TIDAL host anchor
/// `host_key` for this frame's `:focus` / `:focus-within` / `:focus-visible`
/// synchronization. `text_input` should be `true` for `TextEdit` fields
/// (search box, filter inputs, settings text boxes) and `false` for buttons,
/// sliders, and navigation controls.
pub fn note_focus_widget(id: egui::Id, host_key: &str, text_input: bool) {
    if !super::on() || host_key.is_empty() {
        return;
    }
    FOCUS.with(|f| {
        let mut f = f.borrow_mut();
        if let Some(existing) = f.widgets.iter_mut().find(|(wid, _, _)| *wid == id) {
            existing.1.clear();
            existing.1.push_str(host_key);
            existing.2 = text_input;
        } else {
            f.widgets.push((id, host_key.to_string(), text_input));
        }
    });
}

/// Inspects egui's currently focused widget (`ctx.memory(|m| m.focused())`)
/// against this frame's [`note_focus_widget`] registry and dispatches `blur`
/// and `focus` events into `dom.js` (`moveFocus`) whenever the focused host
/// anchor changes.
///
/// For non-text controls, `:focus-visible` activation is gated on
/// `keyboard_driven` so pointer clicks do not trigger keyboard focus rings.
pub fn sync_native_focus(ctx: &egui::Context, luna: &Option<Luna>, keyboard_driven: bool) {
    if !super::on() {
        reset();
        return;
    }
    let focused_id = ctx.memory(|m| m.focused());
    let (blur_key, focus_event) = FOCUS.with(|f| {
        let mut f = f.borrow_mut();
        let matched = focused_id.and_then(|id| {
            f.widgets
                .iter()
                .rev()
                .find(|(wid, _, _)| *wid == id)
                .map(|(_, key, text_input)| (key.clone(), *text_input))
        });
        let desired: Option<(String, bool)> = match matched {
            Some((key, text_input)) => {
                if text_input || keyboard_driven {
                    Some((key, true))
                } else if let Some((last_key, last_vis)) = &f.last_focused
                    && *last_key == key
                {
                    // Preserve active keyboard focus across idle frames while
                    // egui still keeps focus on the same control.
                    Some((key, *last_vis))
                } else {
                    None
                }
            }
            None => None,
        };
        let old_key = f.last_focused.as_ref().map(|(k, _)| k.as_str());
        let new_key = desired.as_ref().map(|(k, _)| k.as_str());
        if old_key == new_key {
            f.last_focused = desired;
            return (None, None);
        }
        let blur = f.last_focused.take().map(|(k, _)| k);
        let focus = desired.clone();
        f.last_focused = desired;
        (blur, focus)
    });

    if let Some(old_key) = blur_key {
        super::emit(
            luna,
            DomEvent {
                target: DomTarget::Host(old_key),
                kind: "blur".into(),
                data: serde_json::Value::Null,
            },
        );
    }
    if let Some((new_key, focus_visible)) = focus_event {
        super::emit(
            luna,
            DomEvent {
                target: DomTarget::Host(new_key),
                kind: "focus".into(),
                data: json!({ "focusVisible": focus_visible }),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luna::dom::DomOverlay;

    #[test]
    fn text_input_focus_and_blur_dispatch_even_without_keyboard_driven() {
        super::super::test_overlay(Some(DomOverlay::default()));
        reset();
        let _ = super::super::take_test_events();

        let ctx = egui::Context::default();
        let search_id = egui::Id::new("search-input");
        let box_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 24.0));
        ctx.memory_mut(|m| m.request_focus(search_id));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.interact(box_rect, search_id, egui::Sense::click());
        })
        .textures_delta
        .clear();

        begin_frame();
        note_focus_widget(search_id, "search-input", true);
        sync_native_focus(&ctx, &None, false);
        let evs = super::super::take_test_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, "focus");
        assert_eq!(evs[0].target, DomTarget::Host("search-input".into()));
        assert_eq!(evs[0].data["focusVisible"], json!(true));

        // Same widget stays focused on next frame -> no duplicate event.
        begin_frame();
        note_focus_widget(search_id, "search-input", true);
        sync_native_focus(&ctx, &None, false);
        assert!(super::super::take_test_events().is_empty());

        // Surrender focus -> emits blur.
        ctx.memory_mut(|m| m.surrender_focus(search_id));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.interact(box_rect, search_id, egui::Sense::click());
        })
        .textures_delta
        .clear();
        begin_frame();
        note_focus_widget(search_id, "search-input", true);
        sync_native_focus(&ctx, &None, false);
        let evs = super::super::take_test_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, "blur");
        assert_eq!(evs[0].target, DomTarget::Host("search-input".into()));

        reset();
        super::super::test_overlay(None);
    }

    #[test]
    fn non_text_control_gates_focus_visible_on_keyboard_driven_and_persists_idle() {
        super::super::test_overlay(Some(DomOverlay::default()));
        reset();
        let _ = super::super::take_test_events();

        let ctx = egui::Context::default();
        let btn_a = egui::Id::new("nav-home");
        let btn_b = egui::Id::new("nav-explore");
        let rect_a = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 24.0));
        let rect_b = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(100.0, 24.0));

        // Mouse click focus on non-text control does not emit focus.
        ctx.memory_mut(|m| m.request_focus(btn_a));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.interact(rect_a, btn_a, egui::Sense::click());
            ui.interact(rect_b, btn_b, egui::Sense::click());
        })
        .textures_delta
        .clear();
        begin_frame();
        note_focus_widget(btn_a, "sidebar:home", false);
        sync_native_focus(&ctx, &None, false);
        assert!(super::super::take_test_events().is_empty());

        // Keyboard focus activates it.
        begin_frame();
        note_focus_widget(btn_a, "sidebar:home", false);
        sync_native_focus(&ctx, &None, true);
        let evs = super::super::take_test_events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].kind, "focus");
        assert_eq!(evs[0].target, DomTarget::Host("sidebar:home".into()));

        // Subsequent idle frame (keyboard_driven = false) keeps focus without blurring.
        begin_frame();
        note_focus_widget(btn_a, "sidebar:home", false);
        sync_native_focus(&ctx, &None, false);
        assert!(super::super::take_test_events().is_empty());

        // Tabbing to button B emits blur(A) then focus(B).
        ctx.memory_mut(|m| m.request_focus(btn_b));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.interact(rect_a, btn_a, egui::Sense::click());
            ui.interact(rect_b, btn_b, egui::Sense::click());
        })
        .textures_delta
        .clear();
        begin_frame();
        note_focus_widget(btn_a, "sidebar:home", false);
        note_focus_widget(btn_b, "sidebar:explore", false);
        sync_native_focus(&ctx, &None, true);
        let evs = super::super::take_test_events();
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].kind, "blur");
        assert_eq!(evs[0].target, DomTarget::Host("sidebar:home".into()));
        assert_eq!(evs[1].kind, "focus");
        assert_eq!(evs[1].target, DomTarget::Host("sidebar:explore".into()));

        reset();
        super::super::test_overlay(None);
    }
}
