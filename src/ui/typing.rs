//! What a plugin's text field shows while the user is in it. The plugin hears
//! of each edit a moment later, and may make something else of the text: a
//! code in capitals, a field emptied by Enter. Until it has heard of the last
//! edit the field shows what the user typed, from then on what the plugin has.

use std::sync::atomic::{AtomicU64, Ordering};

use egui::text::{CCursor, CCursorRange};

use crate::luna::FieldInput;

/// Edits are numbered, all fields' together: an `input` event says which one
/// it is, and the field's element says which it heard last.
static EDITS: AtomicU64 = AtomicU64::new(0);

/// How long a field the user left keeps text its plugin has not heard of.
const UNHEARD: f64 = 1.0;

#[derive(Clone, Default)]
struct Typed {
    text: String,
    edit: u64,
    /// When the field was last seen with the user in it.
    at: f64,
}

fn key(field: egui::Id) -> egui::Id {
    field.with("typed")
}

/// The text `field` shows, its plugin having `value` there and `heard` the
/// last edit it heard of.
pub fn shown(ui: &egui::Ui, field: egui::Id, value: &str, heard: u64) -> String {
    let Some(was) = ui.data(|d| d.get_temp::<Typed>(key(field))) else {
        return value.to_owned();
    };
    let focused = ui.memory(|m| m.has_focus(field));
    if !focused && ui.input(|i| i.time) - was.at > UNHEARD {
        forget(ui, field);
    } else if was.edit > heard {
        return was.text;
    } else if focused && was.text != value {
        // A text a script puts in a field has the caret at its end.
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field) {
            let end = CCursor::new(value.chars().count());
            state.cursor.set_char_range(Some(CCursorRange::one(end)));
            state.store(ui.ctx(), field);
        }
    }
    value.to_owned()
}

/// `field` was drawn with `text`, which the user `edited` just now; answers
/// the number of the last edit, for the event that tells the plugin.
pub fn drawn(ui: &egui::Ui, field: egui::Id, text: &str, edited: bool) -> u64 {
    let mut typed = ui
        .data(|d| d.get_temp::<Typed>(key(field)))
        .unwrap_or_default();
    if edited {
        typed.edit = EDITS.fetch_add(1, Ordering::Relaxed) + 1;
    }
    let edit = typed.edit;
    if edited || ui.memory(|m| m.has_focus(field)) {
        text.clone_into(&mut typed.text);
        typed.at = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(key(field), typed));
    }
    edit
}

/// What the user did this frame in a field of a plugin's settings, drawn as
/// `response` with `text`: each edit, Enter and Escape, and leaving it.
pub fn inputs(
    ui: &egui::Ui,
    response: &egui::Response,
    text: &str,
    multiline: bool,
) -> Vec<FieldInput> {
    let mut did = Vec::new();
    let edited = response.changed();
    let edit = drawn(ui, response.id, text, edited);
    if edited {
        let text = text.to_owned();
        did.push(FieldInput::Typed { text, edit });
    }
    // Told once: egui's `lost_focus` holds for the frame after, too.
    let inside = response.id.with("inside");
    let within = response.has_focus();
    let was = ui.data_mut(|d| {
        let was = d.remove_temp::<bool>(inside).is_some();
        if within {
            d.insert_temp(inside, true);
        }
        was
    });
    let left = was && !within;
    if left || (within && was) {
        for (key, name) in [(egui::Key::Enter, "Enter"), (egui::Key::Escape, "Escape")] {
            // In a text area Enter is an edit.
            if ui.input(|i| i.key_pressed(key)) && !(multiline && key == egui::Key::Enter) {
                did.push(FieldInput::Key(name.to_owned()));
            }
        }
    }
    if left {
        did.push(FieldInput::Left);
    }
    did
}

/// `field` is nobody's to type in.
pub fn forget(ui: &egui::Ui, field: egui::Id) {
    ui.data_mut(|d| d.remove::<Typed>(key(field)));
}

/// What `field` keeps of its text (tests).
#[cfg(test)]
pub fn kept(ctx: &egui::Context, field: egui::Id) -> Option<String> {
    let typed = ctx.data(|d| d.get_temp::<Typed>(key(field)));
    typed.map(|t| t.text)
}
