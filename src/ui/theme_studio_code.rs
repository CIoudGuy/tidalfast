//! Code editor tab (`CSS` + `JSON`) and quick starter palettes for Theme Studio.

use egui::{
    Align, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, Sense, Stroke,
    Ui, pos2, vec2,
};

use crate::native_theme::importer::NO_RULES;
use crate::native_theme::{
    DRAFT_ID, NativeTheme, NativeThemeStore, PaletteSpec, ThemeMode, ThemeVariant,
};
use crate::theme::{self, Palette};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum CodeMode {
    #[default]
    Css,
    Json,
}

#[derive(Default)]
pub(super) struct CodeEditorState {
    pub mode: CodeMode,
    pub css_buf: String,
    pub css_seeded: bool,
    pub json_buf: String,
    pub json_synced_rev: u64,
    pub status: Option<(bool, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CodeAction {
    None,
    CopyJson,
    ImportFile,
    ExportFile,
}

struct StarterPalette {
    name: &'static str,
    dark: bool,
    window: Color32,
    panel: Color32,
    surface: Color32,
    overlay: Color32,
    accent: Color32,
    text: Color32,
    secondary: Color32,
    dim: Color32,
    hairline: Color32,
}

const STARTERS: &[StarterPalette] = &[
    StarterPalette {
        name: "Midnight",
        dark: true,
        window: Color32::from_rgb(0x0B, 0x0B, 0x0D),
        panel: Color32::from_rgb(0x11, 0x11, 0x14),
        surface: Color32::from_rgb(0x1A, 0x1A, 0x1E),
        overlay: Color32::from_rgb(0x16, 0x16, 0x1A),
        accent: Color32::from_rgb(0x8A, 0xB0, 0xF5),
        text: Color32::from_rgb(0xF4, 0xF4, 0xF6),
        secondary: Color32::from_rgb(0xA4, 0xA4, 0xAE),
        dim: Color32::from_rgb(0x6E, 0x6E, 0x78),
        hairline: Color32::from_rgb(0x28, 0x28, 0x2E),
    },
    StarterPalette {
        name: "Slate",
        dark: true,
        window: Color32::from_rgb(0x0F, 0x14, 0x1C),
        panel: Color32::from_rgb(0x14, 0x1B, 0x26),
        surface: Color32::from_rgb(0x1D, 0x26, 0x35),
        overlay: Color32::from_rgb(0x19, 0x21, 0x2E),
        accent: Color32::from_rgb(0x60, 0xA5, 0xFA),
        text: Color32::from_rgb(0xF1, 0xF5, 0xF9),
        secondary: Color32::from_rgb(0x94, 0xA3, 0xB8),
        dim: Color32::from_rgb(0x64, 0x74, 0x8B),
        hairline: Color32::from_rgb(0x2A, 0x36, 0x49),
    },
    StarterPalette {
        name: "Nord",
        dark: true,
        window: Color32::from_rgb(0x24, 0x29, 0x33),
        panel: Color32::from_rgb(0x2E, 0x34, 0x40),
        surface: Color32::from_rgb(0x3B, 0x42, 0x52),
        overlay: Color32::from_rgb(0x35, 0x3C, 0x4A),
        accent: Color32::from_rgb(0x88, 0xC0, 0xD0),
        text: Color32::from_rgb(0xEC, 0xEF, 0xF4),
        secondary: Color32::from_rgb(0xD8, 0xDE, 0xE9),
        dim: Color32::from_rgb(0x8A, 0x96, 0xAA),
        hairline: Color32::from_rgb(0x43, 0x4C, 0x5E),
    },
    StarterPalette {
        name: "Mocha",
        dark: true,
        window: Color32::from_rgb(0x1E, 0x1E, 0x2E),
        panel: Color32::from_rgb(0x18, 0x18, 0x25),
        surface: Color32::from_rgb(0x31, 0x32, 0x44),
        overlay: Color32::from_rgb(0x26, 0x26, 0x37),
        accent: Color32::from_rgb(0xCB, 0xA6, 0xF7),
        text: Color32::from_rgb(0xCD, 0xD6, 0xF4),
        secondary: Color32::from_rgb(0xA6, 0xAD, 0xC8),
        dim: Color32::from_rgb(0x6C, 0x70, 0x86),
        hairline: Color32::from_rgb(0x45, 0x47, 0x5A),
    },
    StarterPalette {
        name: "Rose",
        dark: true,
        window: Color32::from_rgb(0x19, 0x17, 0x24),
        panel: Color32::from_rgb(0x1F, 0x1D, 0x2E),
        surface: Color32::from_rgb(0x26, 0x23, 0x3A),
        overlay: Color32::from_rgb(0x23, 0x20, 0x35),
        accent: Color32::from_rgb(0xEB, 0xBC, 0xBA),
        text: Color32::from_rgb(0xE0, 0xDE, 0xF4),
        secondary: Color32::from_rgb(0x90, 0x8C, 0xAA),
        dim: Color32::from_rgb(0x6E, 0x6A, 0x86),
        hairline: Color32::from_rgb(0x39, 0x35, 0x52),
    },
    StarterPalette {
        name: "Paper",
        dark: false,
        window: Color32::from_rgb(0xF6, 0xF6, 0xF7),
        panel: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        surface: Color32::from_rgb(0xEB, 0xEB, 0xEE),
        overlay: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        accent: Color32::from_rgb(0x3D, 0x6F, 0xD9),
        text: Color32::from_rgb(0x14, 0x14, 0x17),
        secondary: Color32::from_rgb(0x52, 0x52, 0x5B),
        dim: Color32::from_rgb(0x88, 0x88, 0x94),
        hairline: Color32::from_rgb(0xDC, 0xDC, 0xE1),
    },
];

fn apply_starter(v: &mut ThemeVariant, sp: &StarterPalette) {
    v.repaint(PaletteSpec {
        window: Some(sp.window),
        panel: Some(sp.panel),
        surface: Some(sp.surface),
        overlay: Some(sp.overlay),
        accent: Some(sp.accent),
        text: Some(sp.text),
        secondary: Some(sp.secondary),
        dim: Some(sp.dim),
        hairline: Some(sp.hairline),
        ..PaletteSpec::default()
    });
}

/// Compact 1-click starter palettes strip shown in the Colors tab.
pub(super) fn draw_quick_palettes(
    ui: &mut Ui,
    p: &Palette,
    v: &mut ThemeVariant,
    edit_dark: bool,
) -> bool {
    let mut changed = false;
    theme::text(ui, "Quick palettes", theme::medium(12.0), p.secondary);
    let cols = 3usize;
    let gap = 6.0;
    let avail = ui.available_width();
    let tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(80.0);
    let tile_h = 30.0;
    for chunk in STARTERS.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for sp in chunk {
                let (rect, resp) = ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                let active = v.palette.window == Some(sp.window)
                    && v.palette.accent == Some(sp.accent)
                    && sp.dark == edit_dark;
                let fill = if active {
                    p.surface_active
                } else if resp.hovered() {
                    p.surface_hover
                } else {
                    p.surface
                };
                ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
                let dot_y = rect.center().y;
                let dot_x = rect.left() + 11.0;
                ui.painter()
                    .circle_filled(pos2(dot_x, dot_y), 5.0, sp.window);
                ui.painter()
                    .circle_stroke(pos2(dot_x, dot_y), 5.0, Stroke::new(1.0, p.hairline()));
                ui.painter()
                    .circle_filled(pos2(dot_x + 7.5, dot_y), 4.5, sp.accent);
                let label = ui.painter().layout_no_wrap(
                    sp.name.to_owned(),
                    theme::medium(11.5),
                    if active || resp.hovered() {
                        p.text
                    } else {
                        p.secondary
                    },
                );
                ui.painter().galley(
                    pos2(dot_x + 17.0, rect.center().y - label.size().y * 0.5),
                    label,
                    p.text,
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    apply_starter(v, sp);
                    changed = true;
                }
            }
        });
    }
    changed
}

/// Compiles CSS via the Smart CSS Importer straight into `draft`, keeping its
/// identity and metadata intact.
pub(super) fn apply_css_into_draft(draft: &mut NativeTheme, css: &str) -> Result<String, String> {
    let trimmed = css.trim();
    if trimmed.is_empty() {
        return Err("Paste or write CSS first.".into());
    }
    let id = draft.id.clone();
    let name = draft.name.clone();
    let author = draft.author.clone();
    let source_url = draft.source_url.clone();
    let (mut imported, report) =
        crate::native_theme::importer::import_css(id, name.clone(), author, source_url, trimmed);
    if !name.trim().is_empty() {
        imported.name = name;
    }
    imported.builtin = false;
    // Text that styles nothing (an address, a note) would blank the theme.
    if report.warnings.iter().any(|w| w == NO_RULES) {
        return Err(NO_RULES.into());
    }
    let sanitized = imported.sanitized();
    *draft = sanitized;
    if report.warnings.is_empty() {
        Ok("CSS applied".into())
    } else {
        Ok(format!(
            "CSS applied ({} note{})",
            report.warnings.len(),
            if report.warnings.len() == 1 { "" } else { "s" }
        ))
    }
}

/// `raw` with the draft's id and name where it leaves them out, or `None` when
/// it has both or is not a JSON object.
fn with_identity(raw: &str, draft: &NativeTheme) -> Option<String> {
    let mut value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let map = value.as_object_mut()?;
    let mut filled = false;
    for (key, own) in [("id", &draft.id), ("name", &draft.name)] {
        let left_out = map
            .get(key)
            .is_none_or(|v| v.as_str().is_some_and(|s| s.trim().is_empty()));
        if left_out {
            map.insert(key.into(), own.as_str().into());
            filled = true;
        }
    }
    filled.then(|| value.to_string())
}

/// Parses `.tidalfast-theme.json` straight into `draft`, preserving its id when
/// omitted and validating safely before mutating `draft`. The draft also keeps
/// its id when the pasted one belongs to another theme, which saving would
/// otherwise write over.
pub(super) fn apply_json_into_draft(
    draft: &mut NativeTheme,
    raw: &str,
    store: &NativeThemeStore,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("JSON is empty.".into());
    }
    let filled = with_identity(trimmed, draft);
    let mut parsed = NativeTheme::from_local_json_str(filled.as_deref().unwrap_or(trimmed))?;
    let canon = crate::native_theme::store::canonicalize_id(&parsed.id);
    if canon.as_deref() == Some(DRAFT_ID)
        || canon.is_none()
        || store
            .stored_under(&parsed.id)
            .is_some_and(|other| other.id != draft.id)
    {
        parsed.id = draft.id.clone();
    }
    parsed.builtin = false;
    *draft = parsed.sanitized();
    Ok("JSON applied".into())
}

/// What an Apply button does: puts the text into the draft and keeps the
/// Editing side on a side the draft has.
pub(super) fn apply_code(
    mode: CodeMode,
    draft: &mut NativeTheme,
    edit_dark: &mut bool,
    raw: &str,
    store: &NativeThemeStore,
) -> Result<String, String> {
    let msg = match mode {
        CodeMode::Css => apply_css_into_draft(draft, raw)?,
        CodeMode::Json => apply_json_into_draft(draft, raw, store)?,
    };
    *edit_dark = match (draft.mode, &draft.dark, &draft.light) {
        (ThemeMode::Dark, ..) | (ThemeMode::Adaptive, Some(_), None) => true,
        (ThemeMode::Light, ..) | (ThemeMode::Adaptive, None, Some(_)) => false,
        _ => *edit_dark,
    };
    Ok(msg)
}

fn mode_pills(ui: &mut Ui, p: &Palette, mode: &mut CodeMode) -> bool {
    const MODES: &[(CodeMode, &str)] = &[(CodeMode::Css, "CSS"), (CodeMode::Json, "JSON")];
    let mut changed = false;
    Frame::new()
        .fill(p.surface)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            let w = ui.available_width();
            let gap = 3.0;
            let each = ((w - gap) * 0.5).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &(val, label) in MODES {
                    let selected = *mode == val;
                    let (rect, resp) = ui.allocate_exact_size(vec2(each, 26.0), Sense::click());
                    let fill = if selected {
                        p.surface_active
                    } else if resp.hovered() {
                        p.surface_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
                    let ink = if selected { p.text } else { p.secondary };
                    let font = if selected {
                        theme::semibold(12.0)
                    } else {
                        theme::medium(12.0)
                    };
                    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, ink);
                    ui.painter().galley(
                        pos2(
                            rect.center().x - galley.size().x * 0.5,
                            rect.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        ink,
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() && !selected {
                        *mode = val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Draws the `Code` tab (live CSS importer + live JSON theme editor).
pub(super) fn draw_code_tab(
    ui: &mut Ui,
    p: &Palette,
    draft: &mut NativeTheme,
    edit_dark: &mut bool,
    revision: u64,
    state: &mut CodeEditorState,
    store: &NativeThemeStore,
) -> (bool, CodeAction) {
    let mut changed = false;
    let mut action = CodeAction::None;

    if !state.css_seeded {
        state.css_seeded = true;
        if let Some(url) = draft.source_url.as_deref()
            && let Some(css) = crate::luna::themes::cached_applied_css(url)
        {
            state.css_buf = css;
        }
    }

    if mode_pills(ui, p, &mut state.mode) {
        state.status = None;
        if state.mode == CodeMode::Json
            && let Ok(pretty) = draft.to_json_pretty()
        {
            state.json_buf = pretty;
            state.json_synced_rev = revision;
        }
    }

    match state.mode {
        CodeMode::Css => {
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.hairline()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("theme-studio-css-code")
                        .min_scrolled_height(240.0)
                        .max_height(320.0)
                        .show(ui, |ui| {
                            let ed = egui::TextEdit::multiline(&mut state.css_buf)
                                .code_editor()
                                .font(FontId::monospace(11.5))
                                .hint_text(":root { --wave-color-solid-accent-fill: #8ab0f5; }")
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width())
                                .desired_rows(14);
                            if ui.add(ed).changed() {
                                state.status = None;
                            }
                        });
                });

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let apply_btn = Button::new(
                    RichText::new("Apply CSS")
                        .font(theme::semibold(12.5))
                        .color(p.on_primary()),
                )
                .fill(p.primary_fill(false))
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(104.0, 30.0));
                if ui
                    .add(apply_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    match apply_code(CodeMode::Css, draft, edit_dark, &state.css_buf, store) {
                        Ok(msg) => {
                            if let Ok(pretty) = draft.to_json_pretty() {
                                state.json_buf = pretty;
                            }
                            state.status = Some((false, msg));
                            changed = true;
                        }
                        Err(err) => {
                            state.status = Some((true, err));
                        }
                    }
                }

                let clear_btn = Button::new(
                    RichText::new("Clear")
                        .font(theme::medium(12.0))
                        .color(p.secondary),
                )
                .fill(p.surface)
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(62.0, 30.0));
                if ui
                    .add_enabled(!state.css_buf.is_empty(), clear_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    state.css_buf.clear();
                    state.status = None;
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let imp_btn = Button::new(
                        RichText::new("Import file")
                            .font(theme::medium(12.0))
                            .color(p.text),
                    )
                    .fill(p.surface)
                    .stroke(Stroke::NONE)
                    .corner_radius(7.0)
                    .min_size(vec2(84.0, 30.0));
                    if ui
                        .add(imp_btn)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = CodeAction::ImportFile;
                    }
                });
            });
        }
        CodeMode::Json => {
            let json_id = ui.make_persistent_id("theme-studio-json-edit");
            let is_editing = ui.memory(|m| m.has_focus(json_id));
            if !is_editing
                && state.json_synced_rev != revision
                && let Ok(pretty) = draft.to_json_pretty()
            {
                state.json_buf = pretty;
                state.json_synced_rev = revision;
            }

            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.hairline()))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("theme-studio-json-code")
                        .min_scrolled_height(240.0)
                        .max_height(320.0)
                        .show(ui, |ui| {
                            let ed = egui::TextEdit::multiline(&mut state.json_buf)
                                .id(json_id)
                                .code_editor()
                                .font(FontId::monospace(11.5))
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width())
                                .desired_rows(14);
                            if ui.add(ed).changed() {
                                state.status = None;
                            }
                        });
                });

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let apply_btn = Button::new(
                    RichText::new("Apply JSON")
                        .font(theme::semibold(12.5))
                        .color(p.on_primary()),
                )
                .fill(p.primary_fill(false))
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(102.0, 30.0));
                if ui
                    .add(apply_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    match apply_code(CodeMode::Json, draft, edit_dark, &state.json_buf, store) {
                        Ok(msg) => {
                            state.status = Some((false, msg));
                            changed = true;
                        }
                        Err(err) => {
                            state.status = Some((true, err));
                        }
                    }
                }

                let copy_btn = Button::new(
                    RichText::new("Copy")
                        .font(theme::medium(12.0))
                        .color(p.text),
                )
                .fill(p.surface)
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(58.0, 30.0));
                if ui
                    .add(copy_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    action = CodeAction::CopyJson;
                }

                let exp_btn = Button::new(
                    RichText::new("Export")
                        .font(theme::medium(12.0))
                        .color(p.text),
                )
                .fill(p.surface)
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(64.0, 30.0));
                if ui
                    .add(exp_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    action = CodeAction::ExportFile;
                }

                let imp_btn = Button::new(
                    RichText::new("Import")
                        .font(theme::medium(12.0))
                        .color(p.text),
                )
                .fill(p.surface)
                .stroke(Stroke::NONE)
                .corner_radius(7.0)
                .min_size(vec2(64.0, 30.0));
                if ui
                    .add(imp_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    action = CodeAction::ImportFile;
                }
            });
        }
    }

    if let Some((is_err, msg)) = &state.status {
        let col = if *is_err { p.danger } else { p.secondary };
        ui.add(egui::Label::new(RichText::new(msg).font(theme::regular(11.5)).color(col)).wrap());
    }

    (changed, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::BackgroundSpec;

    #[test]
    fn css_and_json_code_apply_validate_and_preserve_identity() {
        let mut draft = NativeTheme {
            id: "user:my-theme".into(),
            name: "My Theme".into(),
            mode: ThemeMode::Dark,
            dark: Some(ThemeVariant::default()),
            ..NativeTheme::default()
        };

        assert!(apply_css_into_draft(&mut draft, "   ").is_err());

        let css = ":root { --wave-color-solid-accent-fill: #8ab0f5; } body { background-color: #101218; color: #f0f2f8; }";
        let ok = apply_css_into_draft(&mut draft, css).expect("valid css");
        assert!(ok.contains("CSS applied"));
        assert_eq!(draft.id, "user:my-theme");
        assert_eq!(draft.name, "My Theme");
        assert!(!draft.builtin);
        assert_eq!(
            draft.dark.as_ref().and_then(|v| v.palette.accent),
            Some(Color32::from_rgb(0x8a, 0xb0, 0xf5))
        );

        let snap = draft.clone();
        let store = NativeThemeStore::default();
        assert!(apply_json_into_draft(&mut draft, "{ bad json", &store).is_err());
        assert_eq!(draft, snap, "invalid JSON must not mutate draft");

        let json = draft
            .to_json_pretty()
            .unwrap()
            .replace("#8AB0F5", "#FF66AA");
        apply_json_into_draft(&mut draft, &json, &store).expect("valid json");
        assert_eq!(
            draft.dark.as_ref().and_then(|v| v.palette.accent),
            Some(Color32::from_rgb(0xff, 0x66, 0xaa))
        );
    }

    #[test]
    fn quick_starter_palette_sets_cohesive_tokens() {
        let mut v = ThemeVariant::default();
        apply_starter(&mut v, &STARTERS[3]); // Mocha
        assert_eq!(v.palette.window, Some(Color32::from_rgb(0x1E, 0x1E, 0x2E)));
        assert_eq!(v.palette.accent, Some(Color32::from_rgb(0xCB, 0xA6, 0xF7)));
        assert_eq!(
            v.background,
            BackgroundSpec::Solid(Color32::from_rgb(0x1E, 0x1E, 0x2E))
        );

        // Parts with a fill of their own take the palette's as well.
        let own = Some(Color32::from_rgb(0xF8, 0x8D, 0xF6));
        v.regions.menu.fill = own;
        v.regions.cards.fill = own;
        v.regions.titlebar.fill = own;
        v.regions.dialog = Some(v.regions.menu);
        v.palette.surface_hover = own;
        apply_starter(&mut v, &STARTERS[3]);
        assert_eq!(v.regions.menu.fill, v.palette.overlay);
        assert_eq!(v.regions.cards.fill, v.palette.surface);
        assert_eq!(v.regions.titlebar.fill, v.palette.window);
        assert_eq!((v.regions.dialog, v.palette.surface_hover), (None, None));
    }

    fn dark_draft(id: &str) -> NativeTheme {
        NativeTheme {
            id: id.into(),
            name: "Draft".into(),
            dark: Some(ThemeVariant::default()),
            ..NativeTheme::default()
        }
    }

    #[test]
    fn pasted_json_never_takes_over_another_themes_id() {
        let mut store = NativeThemeStore::default();
        store.save(dark_draft("user:other")).unwrap();
        store.save(dark_draft("user:mine")).unwrap();
        for pasted in [
            "user:other",
            "user:Other",
            "user:theme-studio-draft",
            "user:Theme Studio Draft",
            "theme-studio-draft",
            "user:theme_studio_draft",
            "builtin:nord",
        ] {
            let mut draft = dark_draft("user:mine");
            let json = dark_draft(pasted).to_json_pretty().unwrap();
            apply_json_into_draft(&mut draft, &json, &store).unwrap();
            assert_eq!(draft.id, "user:mine", "{pasted}");
        }
        let mut draft = dark_draft("user:mine");
        let json = dark_draft("user:new-one").to_json_pretty().unwrap();
        apply_json_into_draft(&mut draft, &json, &store).unwrap();
        assert_eq!(draft.id, "user:new-one");
    }

    #[test]
    fn pasted_json_without_an_id_or_name_keeps_the_drafts() {
        let store = NativeThemeStore::default();
        let mut draft = dark_draft("user:mine");
        apply_json_into_draft(&mut draft, r#"{ "mode": "light" }"#, &store).unwrap();
        assert_eq!(draft.id, "user:mine");
        assert_eq!(draft.name, "Draft");
        assert_eq!(draft.mode, ThemeMode::Light);
    }

    #[test]
    fn applied_code_moves_the_editing_side_to_one_the_theme_has() {
        let store = NativeThemeStore::default();
        let mut light = dark_draft("user:mine");
        light.mode = ThemeMode::Light;
        light.light = light.dark.take();
        let json = light.to_json_pretty().unwrap();
        let mut draft = dark_draft("user:mine");
        let mut edit_dark = true;
        apply_code(CodeMode::Json, &mut draft, &mut edit_dark, &json, &store).unwrap();
        assert!(!edit_dark, "light theme pasted as JSON");

        let css = "@media (prefers-color-scheme: light) { \
                   :root { --wave-color-solid-accent-fill: #c02030; } }";
        let mut draft = dark_draft("user:mine");
        let mut edit_dark = true;
        apply_code(CodeMode::Css, &mut draft, &mut edit_dark, css, &store).unwrap();
        assert_eq!(draft.mode, ThemeMode::Adaptive);
        assert!(draft.dark.is_none());
        assert!(!edit_dark, "stylesheet for the light scheme only");
    }

    #[test]
    fn css_that_styles_nothing_is_an_error_and_changes_nothing() {
        for text in [
            "https://example.com/theme.css",
            "just some words",
            "/* a note */",
        ] {
            let mut draft = dark_draft("user:mine");
            draft.dark.as_mut().unwrap().palette.accent = Some(Color32::RED);
            let before = draft.clone();
            let err = apply_css_into_draft(&mut draft, text).expect_err(text);
            assert_eq!(err, "Stylesheet contained no active CSS rules");
            assert_eq!(draft, before);
        }
    }
}
