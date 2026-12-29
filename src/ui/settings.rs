//! The Settings page.

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Stroke, Vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::{gettext, pgettext};
use crate::model::{Action, Dialog, Page};
use crate::settings::{LanguageChoice, ProxyMode, ThemeChoice};
use crate::theme::{self, Icon, Palette};

use super::{skeleton, widgets};
use crate::luna::dom_anchors::{SettingsControlKind, SettingsPage, SettingsTab as TabNote};

const PLAYBACK_DIRTY_ID: &str = "playback-settings-dirty";
const SETTINGS_FILTER_ID: &str = "settings-filter";

/// Whether a settings row matches the filter query (case-insensitive).
/// An empty query matches everything, so the page reads exactly as
/// before when the search field is empty.
pub(crate) fn row_matches(needle: &str, title: &str, description: &str) -> bool {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    title.to_lowercase().contains(&needle) || description.to_lowercase().contains(&needle)
}

/// Text shared by section selection and the rendered row. Conditional rows
/// participate only on the platforms and account states where they exist.
struct RowText<'a> {
    title: std::borrow::Cow<'a, str>,
    description: std::borrow::Cow<'a, str>,
    available: bool,
    /// The `data-test` of TIDAL's own same setting's control, if TIDAL has
    /// it.
    test: Option<&'static str>,
}

impl<'a> RowText<'a> {
    fn new(
        title: impl Into<std::borrow::Cow<'a, str>>,
        description: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            available: true,
            test: None,
        }
    }

    /// TIDAL's `data-test` for its own same setting.
    fn test(mut self, test: &'static str) -> Self {
        self.test = Some(test);
        self
    }

    fn when(mut self, available: bool) -> Self {
        self.available = available;
        self
    }

    fn matches(&self, needle: &str, section: &str) -> bool {
        self.available
            && (needle.is_empty()
                || section.to_lowercase().contains(needle)
                || row_matches(needle, &self.title, &self.description))
    }
}

fn section_matches(needle: &str, title: &str, rows: &[RowText<'_>]) -> bool {
    let needle = needle.trim().to_lowercase();
    rows.iter().any(|row| row.matches(&needle, title))
}

fn filtered_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    needle: &str,
    section: &str,
    row: &RowText<'_>,
    control: impl FnOnce(&mut egui::Ui),
) {
    if row.matches(needle, section) {
        let test = row.test;
        note(|s| s.row(test));
        widgets::setting_row(ui, palette, &row.title, &row.description, control);
    }
}

/// `filtered_row` for a control that needs `control_width` points.
fn filtered_row_sized(
    ui: &mut egui::Ui,
    palette: &Palette,
    needle: &str,
    section: &str,
    row: &RowText<'_>,
    control_width: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    if row.matches(needle, section) {
        let test = row.test;
        note(|s| s.row(test));
        widgets::setting_row_sized(
            ui,
            palette,
            &row.title,
            &row.description,
            control_width,
            control,
        );
    }
}

/// Fills a settings slider's rail up to the handle with the accent. The
/// rail keeps the theme's colours and rounding: egui carries that fill past
/// the handle's centre by the widgets' corner radius, so a pill radius here
/// would show the accent beyond the handle.
fn slider_rail_style(style: &mut egui::Style, palette: &Palette) {
    style.visuals.selection.bg_fill = palette.accent;
    style.visuals.slider_trailing_fill = true;
}

/// Shapes a settings slider's value box like the pill-shaped buttons in the
/// other settings rows.
fn slider_value_style(style: &mut egui::Style, palette: &Palette) {
    style.visuals.widgets.inactive.bg_fill = palette.surface;
    style.visuals.widgets.hovered.bg_fill = palette.surface_hover;
    style.visuals.widgets.active.bg_fill = palette.surface_active;
    let pill = CornerRadius::same(14);
    for widget in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = pill;
    }
    style
        .text_styles
        .insert(egui::TextStyle::Button, theme::medium(13.0));
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
}

/// A settings slider with its value box beside it, where egui's own slider
/// would put it. The two are drawn apart so each keeps its own rounding;
/// `slider` and `value` set up each part for `number` over `range`.
/// The crossfade value box text: the word for off at zero, else seconds.
fn crossfade_label(seconds: f32, off: &str) -> String {
    if seconds <= 0.0 {
        off.to_owned()
    } else {
        format!("{seconds:.1} s")
    }
}

fn parse_crossfade(text: &str, off: &str) -> Option<f64> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(off) {
        return Some(0.0);
    }
    text.trim_end_matches('s').trim().parse().ok()
}

fn setting_slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    palette: &Palette,
    number: &mut N,
    range: std::ops::RangeInclusive<N>,
    slider: impl FnOnce(egui::Slider<'_>) -> egui::Slider<'_>,
    value: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>,
) -> egui::Response {
    ui.horizontal(|ui| {
        let moved = ui
            .scope(|ui| {
                slider_rail_style(ui.style_mut(), palette);
                ui.add(slider(egui::Slider::new(number, range.clone())).show_value(false))
            })
            .inner;
        let typed = ui
            .scope(|ui| {
                slider_value_style(ui.style_mut(), palette);
                ui.add(value(egui::DragValue::new(number).range(range)))
            })
            .inner;
        moved | typed
    })
    .inner
}

const PROXY_DIRTY_ID: &str = "proxy-settings-dirty";
const LOW_BITRATE_320_ID: &str = "settings-low-quality-320";

/// Draws a TIDAL settings section heading (16/24 w600, inset 16px from card
/// edge) and notes it for Luna DOM anchors.
fn section_heading(ui: &mut egui::Ui, palette: &Palette, title: &str) {
    let heading = ui
        .horizontal(|ui| {
            ui.add_space(16.0);
            theme::text(ui, title, theme::semibold(16.0), palette.text);
        })
        .response
        .rect;
    // TIDAL's heading is a block 16 in from the card's edge to its right.
    let heading = egui::Rect::from_min_max(
        egui::pos2(heading.left() + 16.0, heading.top()),
        egui::pos2(ui.max_rect().right(), heading.bottom()),
    );
    let noted = super::plugin_dom::rect(heading);
    let words = title.to_string();
    note(|s| s.section(words, noted));
    ui.add_space(17.0);
}

/// A settings section as TIDAL draws it: a 16/24 w600 heading 16 in from
/// the card's edge, then its rows in a card with a 1-point #18181b border
/// and 16-point corners, 40 points before the next heading.
pub(crate) fn section(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    section_heading(ui, palette, title);
    card(ui, palette, add_contents);
}

/// Draws a settings card with explicit surface fill and trailing gap.
fn card_with_gap(
    ui: &mut egui::Ui,
    palette: &Palette,
    fill: Color32,
    gap_after: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    note(SettingsPage::card);
    let native = crate::native_theme::active();
    let card_key = super::plugin_dom::current_settings_card_key();
    let themed_card = if native.is_some() {
        None
    } else {
        card_key
            .as_deref()
            .filter(|k| super::plugin_dom::anchor_look(k).is_some_and(|l| l.paints_box()))
    };
    let stroke = Stroke::new(1.0, widgets::setting_card_line(palette));
    let corners = native.as_deref().map_or(CornerRadius::same(16), |nt| {
        CornerRadius::same(nt.corners.card.clamp(0.0, 255.0).round() as u8)
    });
    let bg_slot =
        (native.is_some() || themed_card.is_some()).then(|| ui.painter().add(egui::Shape::Noop));
    let frame = if bg_slot.is_some() {
        Frame::new().fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
    } else {
        Frame::new().fill(fill).stroke(stroke)
    };
    let card = frame
        .corner_radius(corners)
        .inner_margin(Margin::symmetric(
            widgets::SETTING_CARD_MARGIN_X as i8,
            widgets::SETTING_ROW_PADDING as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::start_setting_card(ui);
            add_contents(ui);
        })
        .response
        .rect;
    if let (Some(slot), Some(nt)) = (bg_slot, native.as_deref()) {
        widgets::paint_native_region_into(
            ui,
            slot,
            card,
            corners,
            crate::native_theme::RegionKind::Cards,
            nt,
            fill,
            stroke,
            egui::epaint::Shadow::NONE,
        );
    } else if let (Some(slot), Some(key)) = (bg_slot, themed_card) {
        super::plugin_dom::paint_card_into(
            ui,
            slot,
            key,
            card,
            corners,
            fill,
            stroke,
            egui::epaint::Shadow::NONE,
        );
    }
    let noted = super::plugin_dom::rect(card);
    note(|s| s.card_rect(noted));
    ui.add_space(gap_after);
}

/// [`section`]'s card, for rows that sit under a heading drawn elsewhere.
fn card(ui: &mut egui::Ui, palette: &Palette, add_contents: impl FnOnce(&mut egui::Ui)) {
    card_gap(ui, palette, 40.0, add_contents);
}

/// A settings card with an explicit trailing gap (16pt between sibling
/// sub-cards under one heading, 40pt after the last card of a section).
fn card_gap(
    ui: &mut egui::Ui,
    palette: &Palette,
    gap_after: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    card_with_gap(
        ui,
        palette,
        widgets::setting_card_fill(palette),
        gap_after,
        add_contents,
    );
}

/// TIDAL 2.49.0's outlined pure-black card (#000000 fill, 1px #18181b border,
/// 16px corners) used for the Account profile banner and About license box.
fn outlined_card(
    ui: &mut egui::Ui,
    palette: &Palette,
    gap_after: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let fill = if palette.tidal_dark() {
        Color32::BLACK
    } else {
        widgets::setting_card_fill(palette)
    };
    card_with_gap(ui, palette, fill, gap_after, add_contents);
}

/// TIDAL 2.49.0's secondary settings action button: #242429 fill (#2e2e35
/// hover), 8-point corners, semibold 13.5 label, optional leading or trailing
/// icon.
fn settings_icon_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Option<Icon>,
    icon_right: bool,
    label: &str,
    active: bool,
) -> egui::Response {
    let font = theme::semibold(13.5);
    let color = if active { palette.window } else { palette.text };
    let galley = crate::bidi::layout_line(ui.painter(), label, font, color);
    let icon_size = 14.0;
    let icon_gap = 6.0;
    let icon_width = if icon.is_some() {
        icon_size + icon_gap
    } else {
        0.0
    };
    let padding = Vec2::new(16.0, 8.0);
    let size = Vec2::new(galley.size().x + icon_width, galley.size().y.max(18.0)) + padding * 2.0;
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let text_x = if icon.is_some() && !icon_right {
        rect.left() + padding.x + icon_width
    } else {
        rect.left() + padding.x
    };
    let words_rect = egui::Rect::from_min_size(
        egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
        galley.size(),
    );
    widgets::note_settings_button(rect, words_rect, label, active);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let (idle_fill, hover_fill) = if palette.tidal_dark() {
            (Color32::from_rgb(36, 36, 41), Color32::from_rgb(46, 46, 53))
        } else {
            (palette.surface, palette.surface_hover)
        };
        let fill = if active {
            palette.text
        } else {
            crate::motion::color(
                ui.ctx(),
                response.id.with("fill"),
                response.hovered(),
                idle_fill,
                hover_fill,
                crate::motion::tidal::HOVER,
            )
        };
        let native = crate::native_theme::active();
        let radius = native.as_deref().map_or(CornerRadius::same(8), |nt| {
            CornerRadius::same(nt.corners.button.clamp(0.0, 255.0).round() as u8)
        });
        ui.painter().rect_filled(rect, radius, fill);
        if !active
            && let Some(stroke) = native
                .as_deref()
                .and_then(crate::native_theme::paint::region_stroke)
        {
            ui.painter()
                .rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
        }
        ui.painter().galley(words_rect.min, galley, color);
        if let Some(icon) = icon {
            let icon_cx = if icon_right {
                words_rect.right() + icon_gap + icon_size / 2.0
            } else {
                rect.left() + padding.x + icon_size / 2.0
            };
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(icon_cx, rect.center().y),
                Vec2::splat(icon_size),
            );
            theme::paint_icon(ui, icon, icon_rect, icon_size, color);
        }
    }
    theme::focus_ring(ui, &response);
    response
}

fn settings_button(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    settings_icon_button(ui, palette, None, false, label, false)
}

fn settings_button_width(ui: &egui::Ui, label: &str) -> f32 {
    let galley =
        crate::bidi::layout_line(ui.painter(), label, theme::semibold(13.5), Color32::WHITE);
    galley.size().x + 32.0
}

/// A full-row clickable link or drill-in row inside a settings card, with an
/// optional subtle trailing label and right-aligned chevron / external-link icon.
fn clickable_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    description: &str,
    trailing_label: Option<&str>,
    trailing_icon: Icon,
) -> egui::Response {
    widgets::setting_row_separator(ui, palette);
    note(|s| {
        if !s.open_row {
            s.row(None);
        }
    });
    let row_key = super::plugin_dom::current_settings_row_key();
    let top = ui.cursor().top();
    let has_desc = !description.is_empty();
    let row_height = if has_desc { 42.0 } else { 24.0 };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), row_height),
        egui::Sense::click(),
    );
    if let Some(rk) = &row_key {
        super::plugin_dom::note_focus_widget(response.id, rk, false);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let hover_fill = if response.hovered() {
            if palette.dark {
                Color32::from_white_alpha(10)
            } else {
                palette.surface.gamma_multiply(0.7)
            }
        } else {
            Color32::TRANSPARENT
        };
        let box_rect = rect.expand2(Vec2::new(widgets::SETTING_CARD_MARGIN_X - 4.0, 10.0));
        let row_look = if let Some(rk) = &row_key {
            super::plugin_dom::paint_part(ui, rk, box_rect, CornerRadius::same(10), hover_fill)
        } else {
            if hover_fill.a() > 0 {
                ui.painter()
                    .rect_filled(box_rect, CornerRadius::same(10), hover_fill);
            }
            None
        };
        let base_desc_color = if palette.tidal_dark() {
            Color32::from_rgb(175, 175, 182)
        } else {
            palette.secondary
        };
        let (title_color, desc_color) = if let Some(rk) = &row_key {
            let row_ink = super::plugin_dom::look_text(rk, row_look.as_deref(), palette.text);
            let title_key = format!("{rk}:title");
            let title_look = super::plugin_dom::anchor_look(&title_key);
            let title_ink =
                super::plugin_dom::look_text(&title_key, title_look.as_deref(), row_ink);
            let desc_key = format!("{rk}:description");
            let desc_look = super::plugin_dom::anchor_look(&desc_key);
            let desc_ink =
                super::plugin_dom::look_text(&desc_key, desc_look.as_deref(), base_desc_color);
            (title_ink, desc_ink)
        } else {
            (palette.text, base_desc_color)
        };
        let painter = ui.painter();
        if has_desc {
            painter.text(
                egui::pos2(rect.left(), rect.top() + 1.0),
                egui::Align2::LEFT_TOP,
                title,
                theme::semibold(14.0),
                title_color,
            );
            painter.text(
                egui::pos2(rect.left(), rect.top() + 23.0),
                egui::Align2::LEFT_TOP,
                description,
                theme::medium(12.0),
                desc_color,
            );
        } else {
            painter.text(
                egui::pos2(rect.left(), rect.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                theme::semibold(14.0),
                title_color,
            );
        }
        let icon_color = if response.hovered() {
            title_color
        } else {
            palette.secondary
        };
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            Vec2::splat(16.0),
        );
        let trailing_color = if let Some(rk) = &row_key {
            super::plugin_dom::paint_themed_icon(ui, rk, trailing_icon, icon_rect, 15.0, icon_color)
        } else {
            theme::paint_icon(ui, trailing_icon, icon_rect, 15.0, icon_color);
            icon_color
        };
        if let Some(trailing) = trailing_label {
            ui.painter().text(
                egui::pos2(icon_rect.left() - 8.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                trailing,
                theme::medium(13.0),
                trailing_color,
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), title)
    });
    widgets::end_setting_row_note(ui, top);
    theme::focus_ring(ui, &response);
    response
}

/// TIDAL's settings column: 816 wide, centred in the page.
const COLUMN_WIDTH: f32 = 816.0;

/// The settings tabs: TIDAL's General, Account and About, with the
/// playback and download settings TIDAL keeps in its apps on tabs of their
/// own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Playback,
    Downloads,
    Account,
    About,
}

impl SettingsTab {
    /// The tab's name in TIDAL's `data-test=settings-tab--NAME` (TIDAL
    /// has General, Account and About).
    fn name(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Playback => "playback",
            Self::Downloads => "downloads",
            Self::Account => "account",
            Self::About => "about",
        }
    }
}

const SETTINGS_TAB_ID: &str = "settings-tab";

/// Settings opens on `tab` next: the quality pill opens Playback, where
/// the audio quality is, as TIDAL's opens its audio settings.
pub(crate) fn open_on(ctx: &egui::Context, tab: SettingsTab) {
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::new(SETTINGS_TAB_ID), tab);
        data.remove_temp::<String>(egui::Id::new(SETTINGS_FILTER_ID));
    });
    ctx.request_repaint();
}

/// The tab Settings opens on. Demo builds take `TIDALFAST_SETTINGS_TAB`
/// (`playback`, `downloads`, `account` or `about`) so each tab can be shot.
fn first_tab() -> SettingsTab {
    #[cfg(feature = "demo")]
    match std::env::var("TIDALFAST_SETTINGS_TAB").as_deref() {
        Ok("playback") => return SettingsTab::Playback,
        Ok("downloads") => return SettingsTab::Downloads,
        Ok("account") => return SettingsTab::Account,
        Ok("about") => return SettingsTab::About,
        _ => {}
    }
    SettingsTab::General
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let full = ui.available_width();
    let width = full.min(COLUMN_WIDTH);
    let top_left = egui::pos2(ui.cursor().left() + (full - width) / 2.0, ui.cursor().top());
    super::plugin_dom::note(|f| {
        if let Some(page) = f.page.as_mut() {
            page.settings = Some(SettingsPage::default());
        }
    });
    let column = ui.scope_builder(
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
            top_left,
            Vec2::new(width, f32::INFINITY),
        )),
        |ui| {
            ui.set_width(width);
            page(app, ui);
        },
    );
    let noted = super::plugin_dom::rect(column.response.rect);
    note(|s| s.column = noted);
}

/// Notes a dropdown's box in the row being drawn.
fn note_select(response: &egui::Response) {
    let noted = super::plugin_dom::rect(response.rect);
    note(|s| s.select(noted));
}

/// Notes something about this page's anchors ([`SettingsPage`]).
fn note(f: impl FnOnce(&mut SettingsPage)) {
    widgets::note_settings(f);
}

/// The title, the tabs with the settings filter at their right, and the
/// chosen tab's sections; a filter shows matches from every tab.
fn tabs_row(app: &App, ui: &mut egui::Ui) -> (SettingsTab, String) {
    let palette = app.palette;
    let locale = app.locale;
    let tab_id = egui::Id::new(SETTINGS_TAB_ID);
    let mut tab = ui
        .data(|data| data.get_temp::<SettingsTab>(tab_id))
        .unwrap_or_else(first_tab);
    let mut filter = ui
        .data(|data| data.get_temp::<String>(egui::Id::new(SETTINGS_FILTER_ID)))
        .unwrap_or_default();
    // TIDAL's hairline under the tabs, painted under the open tab's line.
    let hairline = ui.painter().add(egui::Shape::Noop);
    let mut tabs_bottom = None;
    let mut search_rect = None;
    let search_hint = gettext(locale, "Search settings").into_owned();
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 24.0;
        for (tab_idx, (choice, label)) in [
            (SettingsTab::General, gettext(locale, "General")),
            (SettingsTab::Playback, gettext(locale, "Playback")),
            (SettingsTab::Downloads, gettext(locale, "Downloads")),
            (SettingsTab::Account, gettext(locale, "Account")),
            (SettingsTab::About, gettext(locale, "About")),
        ]
        .into_iter()
        .enumerate()
        {
            let name = choice.name();
            let selected = tab == choice && filter.trim().is_empty();
            // Laid out without a colour, so the tab's own (grey at rest)
            // applies when it is painted.
            let galley = ui.painter().layout_no_wrap(
                label.to_string(),
                theme::semibold(14.0),
                egui::Color32::PLACEHOLDER,
            );
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(galley.size().x, 35.0), egui::Sense::click());
            let tab_key = crate::luna::dom_anchors::keys::settings_tab(tab_idx);
            super::plugin_dom::note_focus_widget(response.id, &tab_key, false);
            tabs_bottom = Some(rect.bottom());
            // TIDAL's paging tabs: `color .1s` on the enter curve, and the
            // underline grows in (`height .1s`).
            let words_rect =
                egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 6.0), galley.size());
            let tab_note = TabNote {
                name,
                words: label.to_string(),
                rect: super::plugin_dom::rect(rect),
                words_rect: super::plugin_dom::rect(words_rect),
                active: selected,
            };
            note(|s| s.tabs.push(tab_note));
            let tab_fade = crate::motion::Transition::new(0.1, crate::motion::ease::ENTER);
            let lit = crate::motion::progress(
                ui.ctx(),
                response.id.with("lit"),
                selected || response.hovered(),
                tab_fade,
            );
            // TIDAL desktop's resting tabs read about #8f8f95 on black.
            let rest = palette.secondary;
            let mut color = crate::motion::blend(rest, palette.text, lit);
            let mut line_color = palette.text;
            if super::plugin_dom::on() {
                let tab_look = super::plugin_dom::anchor_look(&tab_key);
                if let Some(look) = tab_look.as_deref()
                    && look.paints_box()
                {
                    super::plugin_dom::paint_look(ui, &tab_key, look, rect, CornerRadius::same(6));
                }
                let text_key = format!("{tab_key}:text");
                let text_look = super::plugin_dom::anchor_look(&text_key);
                let after_tab = super::plugin_dom::look_text(&tab_key, tab_look.as_deref(), color);
                color = super::plugin_dom::look_text(&text_key, text_look.as_deref(), after_tab);
                if selected {
                    line_color = color;
                }
            }
            ui.painter()
                .galley(egui::pos2(rect.left(), rect.top() + 6.0), galley, color);
            let line =
                crate::motion::progress(ui.ctx(), response.id.with("line"), selected, tab_fade);
            if line > 0.0 {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.bottom() - 2.0 * line),
                        rect.right_bottom(),
                    ),
                    1.0,
                    line_color,
                );
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    selected,
                    label.as_ref(),
                )
            });
            if response.clicked() {
                tab = choice;
                filter.clear();
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            search_rect = Some(
                widgets::search_field_as(
                    ui,
                    &palette,
                    locale,
                    egui::Id::new("settings-search-field"),
                    &mut filter,
                    &search_hint,
                    ui.available_width().min(240.0),
                    widgets::SearchLook::Own(
                        crate::luna::dom_anchors::keys::SETTINGS_SEARCH,
                        crate::luna::dom_anchors::keys::SETTINGS_SEARCH,
                    ),
                )
                .rect,
            );
        });
    });
    let noted = super::plugin_dom::rect(row.response.rect);
    let search = search_rect.map(|r| (search_hint, super::plugin_dom::rect(r)));
    let panel = tab.name();
    note(|s| {
        s.tab_row = noted;
        s.search = search;
        s.panel = panel;
    });
    if let Some(bottom) = tabs_bottom {
        ui.painter().set(
            hairline,
            egui::Shape::hline(
                row.response.rect.x_range(),
                bottom - 0.5,
                Stroke::new(1.0, widgets::setting_card_line(&palette)),
            ),
        );
    }
    ui.data_mut(|data| {
        data.insert_temp(tab_id, tab);
        data.insert_temp(egui::Id::new(SETTINGS_FILTER_ID), filter.clone());
    });
    (tab, filter.trim().to_lowercase())
}

fn page(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    // TIDAL desktop: the title 64 from the top of the page, its tabs 52
    // under it and the first heading 84 under those.
    ui.add_space(19.0);
    let words = gettext(locale, "Settings").into_owned();
    let title_color = super::plugin_dom::headline_color(palette.text);
    let title_galley = super::plugin_dom::headline_galley(
        ui,
        words.clone(),
        super::plugin_dom::headline_font(28.0),
        title_color,
    );
    let title = ui
        .add(egui::Label::new(title_galley).selectable(false))
        .rect;
    let noted = super::plugin_dom::rect(title);
    note(|s| s.title = Some((words, noted)));
    ui.add_space(11.0);
    let (tab, needle) = tabs_row(app, ui);
    let general = !needle.is_empty() || tab == SettingsTab::General;
    let playback_tab = !needle.is_empty() || tab == SettingsTab::Playback;
    let downloads_tab = !needle.is_empty() || tab == SettingsTab::Downloads;
    let account_tab = !needle.is_empty() || tab == SettingsTab::Account;
    let about_tab = !needle.is_empty() || tab == SettingsTab::About;
    ui.add_space(44.0);
    let dirty_id = egui::Id::new(PLAYBACK_DIRTY_ID);
    let playback_dirty = ui
        .data(|data| data.get_temp::<bool>(dirty_id))
        .unwrap_or(false);
    let proxy_dirty_id = egui::Id::new(PROXY_DIRTY_ID);
    let mut proxy_dirty = ui
        .data(|data| data.get_temp::<bool>(proxy_dirty_id))
        .unwrap_or(false);
    let mut state = SettingsState {
        needle: &needle,
        changed: false,
        playback_dirty,
        any_visible: false,
    };

    if account_tab {
        draw_account_tab(app, ui, &mut state);
    }

    if general || playback_tab {
        draw_audio_quality_section(app, ui, &mut state, playback_tab);
    }

    let (status, detail, action) = match &app.local_playback {
        crate::backend::LocalPlayback::Ready { .. } => (
            pgettext(locale, "playback status", "Ready"),
            gettext(locale, "TIDAL plays on this computer."),
            None,
        ),
        crate::backend::LocalPlayback::Connecting => (
            pgettext(locale, "playback status", "Connecting"),
            gettext(locale, "Starting playback…"),
            None,
        ),
        crate::backend::LocalPlayback::Failed(message) => (
            pgettext(locale, "playback status", "Unavailable"),
            message.clone().into(),
            Some(gettext(locale, "Try again")),
        ),
        crate::backend::LocalPlayback::Unavailable => (
            pgettext(locale, "playback status", "Not signed in"),
            gettext(locale, "Sign in to TIDAL to play music."),
            None,
        ),
    };
    let playback_computer = gettext(locale, "Playback on this computer");
    let gapless = gettext(locale, "Gapless playback");
    let apply_playback = gettext(locale, "Apply and restart playback");
    let apply_playback_note = gettext(locale, "Restart local playback to apply these settings.");
    let crossfade = gettext(locale, "Crossfade");
    let report_plays = gettext(locale, "Report plays to TIDAL");
    let playback_computer_rows = [
        RowText::new(
            // Translators: {status} is a playback state such as Ready or Not set up.
            gettext(locale, "Status: {status}").replace("{status}", &status),
            detail,
        ),
        RowText::new(
            crossfade.clone(),
            gettext(
                locale,
                "Adjust the length of fading and overlap in between tracks.",
            ),
        ),
        RowText::new(
            report_plays.clone(),
            gettext(
                locale,
                "Tell TIDAL what you listen to, as its own apps do, for your history and recommendations.",
            ),
        ),
        RowText::new(
            gapless.clone(),
            gettext(locale, "Play tracks without silence between them."),
        ),
        RowText::new(
            gettext(locale, "Output buffer"),
            gettext(
                locale,
                "More buffering can prevent clicks on busy computers. Less buffering makes controls respond sooner.",
            ),
        )
        .when(cfg!(windows)),
        RowText::new(apply_playback.clone(), apply_playback_note.clone())
            .when(state.playback_dirty),
        RowText::new(gettext(locale, "Playback settings applied"), "").when(!state.playback_dirty),
    ];
    let playback_computer_shown =
        playback_tab && section_matches(&needle, &playback_computer, &playback_computer_rows);

    if general || playback_tab {
        draw_playback_shared_section(app, ui, &mut state, !playback_computer_shown);
    }

    if playback_computer_shown {
        state.any_visible = true;
        section(ui, &palette, &playback_computer, |ui| {
            filtered_row(
                ui,
                &palette,
                &needle,
                &playback_computer,
                &playback_computer_rows[0],
                |ui| {
                    if let Some(label) = action {
                        if theme::pill_button(ui, &palette, &label, true).clicked() {
                            app.actions.push(Action::RestartEngine);
                        }
                    } else if app.local_ready
                        && settings_icon_button(
                            ui,
                            &palette,
                            Some(Icon::Refresh),
                            false,
                            &gettext(locale, "Reconnect"),
                            false,
                        )
                        .clicked()
                    {
                        app.actions.push(Action::RestartEngine);
                    }
                },
            );
            filtered_row_sized(
                ui,
                &palette,
                &needle,
                &playback_computer,
                &playback_computer_rows[1],
                300.0,
                |ui| {
                    ui.add_enabled_ui(!app.settings.bit_perfect, |ui| {
                        let mut seconds = app.settings.crossfade_ms as f32 / 1000.0;
                        let max = crate::tidal_engine::MAX_CROSSFADE_MS as f32 / 1000.0;
                        let off = gettext(locale, "Off");
                        let off_parse = off.clone();
                        let response = setting_slider(
                            ui,
                            &palette,
                            &mut seconds,
                            0.0..=max,
                            |slider| slider.step_by(0.5),
                            |value| {
                                value
                                    .speed(0.1)
                                    .custom_formatter(move |n, _| crossfade_label(n as f32, &off))
                                    .custom_parser(move |text| parse_crossfade(text, &off_parse))
                            },
                        );
                        if response.changed() {
                            app.settings.crossfade_ms = (seconds * 1000.0).round() as u32;
                            state.changed = true;
                            state.playback_dirty = true;
                        }
                    });
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &playback_computer,
                &playback_computer_rows[2],
                |ui| {
                    if widgets::switch(ui, &palette, &report_plays, &mut app.settings.report_plays)
                        .changed()
                    {
                        state.changed = true;
                        app.backend.send(crate::backend::Command::SetPlayReporting(
                            app.settings.report_plays,
                        ));
                    }
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &playback_computer,
                &playback_computer_rows[3],
                |ui| {
                    if widgets::switch(ui, &palette, &gapless, &mut app.settings.gapless).changed()
                    {
                        state.changed = true;
                        state.playback_dirty = true;
                    }
                },
            );
            #[cfg(windows)]
            filtered_row(
                ui,
                &palette,
                &needle,
                &playback_computer,
                &playback_computer_rows[4],
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let current = app.settings.audio_buffer_ms;
                        for ms in [50u32, 100, 200] {
                            let label = format!("{ms} ms");
                            if settings_icon_button(
                                ui,
                                &palette,
                                None,
                                false,
                                &label,
                                current == ms,
                            )
                            .clicked()
                                && current != ms
                            {
                                app.settings.audio_buffer_ms = ms;
                                state.changed = true;
                                state.playback_dirty = true;
                            }
                        }
                    });
                },
            );
            ui.add_space(4.0);
            if state.playback_dirty
                || playback_computer_rows[5].matches(&needle, &playback_computer)
                || playback_computer_rows[6].matches(&needle, &playback_computer)
            {
                ui.horizontal(|ui| {
                    if state.playback_dirty {
                        if theme::pill_button(ui, &palette, &apply_playback, true).clicked() {
                            app.actions.push(Action::RestartEngine);
                            state.playback_dirty = false;
                        }
                        theme::subtle(ui, &palette, &apply_playback_note);
                    } else {
                        theme::subtle(ui, &palette, &gettext(locale, "Playback settings applied."));
                    }
                });
            }
        });
    }

    let video_quality = gettext(locale, "Video quality");
    let video_rows = [RowText::new(
        video_quality.clone(),
        gettext(
            locale,
            "Music videos play at this resolution or the closest below. Auto picks the best that fits the window.",
        ),
    )];
    if playback_tab && section_matches(&needle, &video_quality, &video_rows) {
        state.any_visible = true;
        section(ui, &palette, &video_quality, |ui| {
            use crate::tidal_engine::hls::VideoQuality;
            for choice in VideoQuality::ALL {
                let (label, detail) = match choice {
                    VideoQuality::Auto => (
                        pgettext(locale, "video quality", "Auto"),
                        gettext(locale, "The best that fits the window"),
                    ),
                    other => (other.label().into(), std::borrow::Cow::Borrowed("")),
                };
                let selected = app.settings.video_quality == choice;
                if quality_choice(ui, &palette, &label, &detail, selected, (None, "")) && !selected
                {
                    app.settings.video_quality = choice;
                    state.changed = true;
                    app.actions.push(Action::RestartEngine);
                }
            }
        });
    }

    if general {
        draw_display_section(app, ui, &mut state);
        draw_appearance_section(app, ui, &mut state);
        draw_connect_section(app, ui, &mut state);
        draw_preferences_section(app, ui, &mut state);
    }

    let proxy = gettext(locale, "Proxy");
    let proxy_rows = [RowText::new(
        gettext(locale, "Mode, host, port, username and password"),
        gettext(
            locale,
            "Off, System, HTTP or SOCKS5 proxy for network requests.",
        ),
    )];
    let advanced = gettext(locale, "Advanced");
    let middle_click = gettext(locale, "Middle-click autoscroll");
    let advanced_rows = [
        RowText::new(
            middle_click.clone(),
            gettext(
                locale,
                "Middle-click a list, then move the pointer to scroll it. Off by default, because a middle click usually pastes on Linux.",
            ),
        )
        .when(cfg!(target_os = "linux")),
        RowText::new(
            gettext(locale, "TIDAL client"),
            gettext(
                locale,
                "Optional: a TIDAL client to sign in with instead of the built-in one. Leave empty to use the built-in one; changes apply at the next sign-in.",
            ),
        ),
    ];
    // Developer-ish and rarely needed: folded away until asked for, and
    // open whenever the search field is looking for something.
    let filtering = !needle.is_empty();
    let advanced_id = egui::Id::new("settings-advanced-open");
    let mut advanced_open = ui
        .data(|data| data.get_temp::<bool>(advanced_id))
        .unwrap_or(false);
    let advanced_any = general
        && (section_matches(&needle, &advanced, &advanced_rows)
            || section_matches(&needle, &proxy, &proxy_rows));
    if advanced_any && !filtering {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let icon = if advanced_open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            if settings_icon_button(ui, &palette, Some(icon), false, &advanced, false).clicked() {
                advanced_open = !advanced_open;
            }
        });
        ui.add_space(if advanced_open { 17.0 } else { 40.0 });
    }
    ui.data_mut(|data| data.insert_temp(advanced_id, advanced_open));
    let show_advanced = advanced_any && (advanced_open || filtering);
    if show_advanced && section_matches(&needle, &advanced, &advanced_rows) {
        state.any_visible = true;
        card(ui, &palette, |ui| {
            if cfg!(target_os = "linux") {
                filtered_row(ui, &palette, &needle, &advanced, &advanced_rows[0], |ui| {
                    if widgets::switch(
                        ui,
                        &palette,
                        &middle_click,
                        &mut app.settings.middle_click_autoscroll,
                    )
                    .changed()
                    {
                        state.changed = true;
                    }
                });
            }
            filtered_row(ui, &palette, &needle, &advanced, &advanced_rows[1], |ui| {
                ui.vertical(|ui| {
                    for (hint, value, secret) in [
                        (
                            gettext(locale, "Client ID"),
                            &mut app.settings.tidal_client_id,
                            false,
                        ),
                        (
                            gettext(locale, "Client secret"),
                            &mut app.settings.tidal_client_secret,
                            true,
                        ),
                        (
                            gettext(locale, "Browser sign-in client ID (Max)"),
                            &mut app.settings.tidal_pkce_client_id,
                            false,
                        ),
                    ] {
                        let response = Frame::new()
                            .fill(palette.surface)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                widgets::text_edit(
                                    ui,
                                    locale,
                                    egui::TextEdit::singleline(value)
                                        .password(secret)
                                        .hint_text(
                                            egui::RichText::new(hint.as_ref()).color(palette.dim),
                                        )
                                        .font(theme::regular(13.0))
                                        .frame(egui::Frame::NONE)
                                        .desired_width(220.0),
                                )
                            })
                            .inner;
                        state.changed |= response.changed();
                    }
                });
            });
        });
    }

    if show_advanced && section_matches(&needle, &proxy, &proxy_rows) {
        state.any_visible = true;
        ui.push_id("proxy-settings", |ui| {
            section(ui, &palette, &proxy, |ui| {
                widgets::setting_row(
                    ui,
                    &palette,
                    &pgettext(locale, "proxy", "Mode"),
                    &gettext(
                        locale,
                        "Off ignores environment variables. System uses them, and the OS proxy on macOS and Windows.",
                    ),
                    |_| {},
                );
                // The row's control slot is right-to-left and too narrow for four
                // choices; they sit on this line so they read Off, System, HTTP, SOCKS5.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for choice in ProxyMode::ALL {
                        if settings_icon_button(
                            ui,
                            &palette,
                            None,
                            false,
                            &choice.label(locale),
                            app.settings.proxy_mode == choice,
                        )
                        .clicked()
                            && app.settings.proxy_mode != choice
                        {
                            app.settings.proxy_mode = choice;
                            state.changed = true;
                            app.actions.push(Action::ProxyEdited);
                            if choice.is_manual() {
                                proxy_dirty = true;
                            } else {
                                proxy_dirty = false;
                                app.actions.push(Action::ApplyProxy);
                            }
                        }
                    }
                });
                ui.add_space(10.0);
                if app.settings.proxy_mode.is_manual() {
                    if widgets::proxy_manual_form(
                        ui,
                        &palette,
                        app.locale,
                        &mut app.settings.proxy_host,
                        &mut app.settings.proxy_port,
                        &mut app.settings.proxy_username,
                        &mut app.settings.proxy_password,
                    ) {
                        state.changed = true;
                        app.actions.push(Action::ProxyEdited);
                        proxy_dirty = true;
                    }
                    ui.add_space(6.0);
                    widgets::proxy_scope_note(ui, &palette, app.locale, app.settings.proxy_mode);
                    ui.add_space(10.0);
                }
                if app.settings.proxy_mode.is_manual() {
                    ui.horizontal(|ui| {
                        if theme::pill_button(
                            ui,
                            &palette,
                            &gettext(locale, "Apply settings"),
                            true,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::ApplyProxy);
                            if app.settings.proxy_config().is_ok() {
                                proxy_dirty = false;
                            }
                        }
                    });
                } else {
                    theme::subtle(
                        ui,
                        &palette,
                        &match app.settings.proxy_mode {
                            ProxyMode::Off => gettext(locale, "Not using a proxy."),
                            ProxyMode::System => gettext(locale, "Using the system proxy."),
                            ProxyMode::Http | ProxyMode::Socks => "".into(),
                        },
                    );
                }
            });
        });
    }

    let equalizer = gettext(locale, "Equalizer");
    let equalizer_rows = [
        RowText::new(
            equalizer.clone(),
            gettext(
                locale,
                "Shape the sound of playback on this computer with ten sliders or parametric bands. It does not affect other devices.",
            ),
        ),
        RowText::new(
            format!(
                "{} {} {} dB AutoEQ Equalizer APO {} {}",
                gettext(locale, "Presets"),
                // Translators: a search keyword for the equalizer's preamplifier slider.
                gettext(locale, "Preamp"),
                // Translators: a search keyword for the equalizer's frequency band sliders.
                gettext(locale, "Bands"),
                pgettext(locale, "equalizer view", "Parametric"),
                gettext(locale, "Headphone correction (AutoEQ)"),
            ),
            crate::eq::PRESETS
                .iter()
                .map(|preset| preset.name)
                .collect::<Vec<_>>()
                .join(" "),
        ),
    ];
    if playback_tab && section_matches(&needle, &equalizer, &equalizer_rows) {
        state.any_visible = true;
        section(ui, &palette, &equalizer, |ui| {
            filtered_row(
                ui,
                &palette,
                &needle,
                &equalizer,
                &equalizer_rows[0],
                |ui| {
                    let mut on = app.settings.eq_on;
                    if widgets::switch(ui, &palette, &equalizer, &mut on).changed() {
                        app.actions.push(Action::ToggleEq);
                    }
                },
            );
            if equalizer_rows[1].matches(&needle, &equalizer) {
                super::equalizer::contents(app, ui);
            }
        });
    }

    let download_quality_choices = [
        ("LOW", "Low (96 kbps)".to_string()),
        ("HIGH", "Low (320 kbps)".to_string()),
        (
            "LOSSLESS",
            pgettext(locale, "streaming quality", "High").into_owned(),
        ),
        (
            "HI_RES_LOSSLESS",
            pgettext(locale, "streaming quality", "Max").into_owned(),
        ),
    ];
    let downloads = gettext(locale, "Downloads");
    let downloads_rows = [
        RowText::new(
            gettext(locale, "Download quality"),
            gettext(
                locale,
                "Downloads are kept inside Tidalfast for offline listening, never as files to copy.",
            ),
        ),
        RowText::new(
            gettext(locale, "Download over metered connections"),
            gettext(
                locale,
                "Off: downloads wait while the system reports a metered or charged connection.",
            ),
        ),
        RowText::new(
            gettext(locale, "Downloads at once"),
            gettext(locale, "How many tracks download at the same time."),
        ),
        RowText::new(
            gettext(locale, "Remove all downloads"),
            super::collection::offline_usage(app),
        ),
        RowText::new(
            gettext(locale, "Offline mode"),
            gettext(
                locale,
                "Play only your downloads and make no requests to TIDAL until you turn it off.",
            ),
        ),
    ];
    if downloads_tab && section_matches(&needle, &downloads, &downloads_rows) {
        state.any_visible = true;
        section(ui, &palette, &downloads, |ui| {
            filtered_row(
                ui,
                &palette,
                &needle,
                &downloads,
                &downloads_rows[4],
                |ui| {
                    let label = gettext(locale, "Offline mode");
                    if widgets::switch(ui, &palette, &label, &mut app.settings.offline_mode)
                        .changed()
                    {
                        state.changed = true;
                    }
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &downloads,
                &downloads_rows[0],
                |ui| {
                    let same = gettext(locale, "Same as streaming");
                    let selected = download_quality_choices
                        .iter()
                        .find(|(name, _)| app.settings.download_quality == *name)
                        .map_or(same.as_ref(), |(_, label)| label.as_str());
                    widgets::tidal_combo_style(ui, &palette);
                    let response = egui::ComboBox::from_id_salt("settings-download-quality")
                        .icon(widgets::combo_chevron)
                        .selected_text(selected)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            let mut choice = app.settings.download_quality.clone();
                            ui.selectable_value(&mut choice, String::new(), same.as_ref());
                            for (name, label) in &download_quality_choices {
                                ui.selectable_value(
                                    &mut choice,
                                    (*name).to_string(),
                                    label.as_str(),
                                );
                            }
                            if choice != app.settings.download_quality {
                                app.settings.download_quality = choice;
                                state.changed = true;
                            }
                        });
                    note_select(&response.response);
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &downloads,
                &downloads_rows[1],
                |ui| {
                    let label = gettext(locale, "Download over metered connections");
                    if widgets::switch(ui, &palette, &label, &mut app.settings.download_metered)
                        .changed()
                    {
                        state.changed = true;
                    }
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &downloads,
                &downloads_rows[2],
                |ui| {
                    let current = app.settings.download_concurrency();
                    widgets::tidal_combo_style(ui, &palette);
                    let response = egui::ComboBox::from_id_salt("settings-download-concurrency")
                        .icon(widgets::combo_chevron)
                        .selected_text(current.to_string())
                        .width(80.0)
                        .show_ui(ui, |ui| {
                            let mut choice = current;
                            for count in 1..=6usize {
                                ui.selectable_value(&mut choice, count, count.to_string());
                            }
                            if choice != current {
                                app.settings.download_concurrency = choice as u8;
                                state.changed = true;
                            }
                        });
                    note_select(&response.response);
                },
            );
            filtered_row(
                ui,
                &palette,
                &needle,
                &downloads,
                &downloads_rows[3],
                |ui| {
                    if settings_icon_button(
                        ui,
                        &palette,
                        Some(Icon::Trash),
                        false,
                        &gettext(locale, "Remove all"),
                        false,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::RemoveAllDownloads);
                    }
                },
            );
        });
    }

    let storage = gettext(locale, "Storage");
    let audio_cache = gettext(locale, "Audio cache");
    let art_folder = app.dirs.art_cache_dir();
    let audio_folder = app.dirs.audio_cache_dir();
    let storage_rows = [
        RowText::new(
            gettext(locale, "Artwork cache"),
            // Translators: {folder} is the path of a cache folder.
            gettext(locale, "Stored in {folder}")
                .replace("{folder}", &art_folder.display().to_string()),
        ),
        RowText::new(
            audio_cache.clone(),
            // Translators: {folder} is the path of a cache folder.
            gettext(locale, "Stored in {folder}")
                .replace("{folder}", &audio_folder.display().to_string()),
        ),
        RowText::new(
            gettext(locale, "Play history"),
            gettext(
                locale,
                // Translators: {file} is the path of the play history file.
                "Tracks played here are stored in {file}. This file is never uploaded.",
            )
            .replace("{file}", &app.dirs.history_file().display().to_string()),
        ),
        RowText::new(
            gettext(locale, "Downloaded"),
            // Translators: {folder} is the path of a cache folder.
            gettext(locale, "Stored in {folder}")
                .replace("{folder}", &app.dirs.offline_dir().display().to_string()),
        ),
    ];
    if downloads_tab && section_matches(&needle, &storage, &storage_rows) {
        state.any_visible = true;
        // The folders are measured on another thread: the page opens with
        // placeholders and the sizes drop in when they are known.
        let sizes = StorageSizes::current(ui.ctx(), &art_folder, &audio_folder);
        section(ui, &palette, &storage, |ui| {
            filtered_row(ui, &palette, &needle, &storage, &storage_rows[0], |ui| {
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::Trash),
                    false,
                    &gettext(locale, "Clear artwork"),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::ClearArtCache);
                    sizes.measure_again(ui.ctx());
                }
                size_label(ui, &palette, sizes.art());
            });
            filtered_row_sized(
                ui,
                &palette,
                &needle,
                &storage,
                &storage_rows[1],
                360.0,
                |ui| {
                    // The control area lays out right-to-left: add the rightmost item first.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if widgets::switch(
                            ui,
                            &palette,
                            &audio_cache,
                            &mut app.settings.audio_cache,
                        )
                        .changed()
                        {
                            state.changed = true;
                            state.playback_dirty = true;
                        }
                        if app.settings.audio_cache {
                            ui.add_space(6.0);
                            for (mb, label) in [(4096u64, "4 GB"), (1024, "1 GB"), (512, "512 MB")]
                            {
                                if settings_icon_button(
                                    ui,
                                    &palette,
                                    None,
                                    false,
                                    label,
                                    app.settings.audio_cache_mb == mb,
                                )
                                .clicked()
                                    && app.settings.audio_cache_mb != mb
                                {
                                    app.settings.audio_cache_mb = mb;
                                    state.changed = true;
                                    state.playback_dirty = true;
                                }
                            }
                        }
                        size_label(ui, &palette, sizes.audio());
                    });
                },
            );
            filtered_row(ui, &palette, &needle, &storage, &storage_rows[2], |ui| {
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::Trash),
                    false,
                    &gettext(locale, "Clear history"),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::ClearPlayHistory);
                }
            });
            filtered_row(ui, &palette, &needle, &storage, &storage_rows[3], |ui| {
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::ChevronRight),
                    true,
                    &super::collection::offline_usage(app),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::Open(Page::Downloaded));
                }
            });
        });
        if state.playback_dirty {
            // The audio cache is read when playback starts.
            ui.horizontal(|ui| {
                if theme::pill_button(
                    ui,
                    &palette,
                    &gettext(locale, "Apply and restart playback"),
                    true,
                )
                .clicked()
                {
                    app.actions.push(Action::RestartEngine);
                    state.playback_dirty = false;
                }
                theme::subtle(
                    ui,
                    &palette,
                    &gettext(locale, "Restart local playback to apply these settings."),
                );
            });
        }
    }

    if about_tab {
        draw_about_tab(app, ui, &mut state);
    }

    if !needle.is_empty() && !state.any_visible {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Search,
            // Translators: {query} is the text typed into the settings search field.
            &gettext(locale, "No settings for “{query}”").replace("{query}", &needle),
            &gettext(locale, "Try fewer words, or check the spelling."),
        );
    }

    ui.data_mut(|data| data.insert_temp(dirty_id, state.playback_dirty));
    ui.data_mut(|data| data.insert_temp(proxy_dirty_id, proxy_dirty));
    if state.changed {
        app.actions.push(Action::SettingsChanged);
    }
}

/// The output devices, found on another thread: asking the audio host can
/// take a while, and the page must not wait for it. The list from the last
/// look stays in use while a newer one is on its way.
#[derive(Clone, Default)]
pub(crate) struct DeviceList {
    names: std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl DeviceList {
    /// The list kept in the context, started the first time it is asked for.
    pub(crate) fn current(ctx: &egui::Context) -> Self {
        let id = egui::Id::new("settings-output-devices");
        if let Some(list) = ctx.data(|data| data.get_temp::<Self>(id)) {
            return list;
        }
        let list = Self::default();
        ctx.data_mut(|data| data.insert_temp(id, list.clone()));
        list.look_again(ctx);
        list
    }

    pub(crate) fn look_again(&self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (names, busy, ctx) = (self.names.clone(), self.busy.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = fastframe_audio::output_device_names().unwrap_or_default();
            *names.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
            busy.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    /// `None` until the first look has finished.
    pub(crate) fn names(&self) -> Option<Vec<String>> {
        self.names.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The output device: the system default or one by name. The list is read
/// on another thread when the page shows it and again when the picker
/// opens, never on the page's own frame.
fn output_device_picker(app: &mut App, ui: &mut egui::Ui, changed: &mut bool, dirty: &mut bool) {
    let locale = app.locale;
    let palette = app.palette;
    let system = gettext(locale, "System default");
    let selected = app
        .settings
        .audio_device
        .clone()
        .unwrap_or_else(|| system.to_string());
    let devices = DeviceList::current(ui.ctx());
    let opened_id = egui::Id::new("settings-output-devices-opened");
    widgets::tidal_combo_style(ui, &palette);
    let response = egui::ComboBox::from_id_salt("settings-output-device")
        .icon(widgets::combo_chevron)
        .selected_text(selected)
        .width(240.0)
        .show_ui(ui, |ui| {
            let opened = ui.data(|data| data.get_temp::<bool>(opened_id)).is_some();
            if !opened {
                ui.data_mut(|data| data.insert_temp(opened_id, true));
                devices.look_again(ui.ctx());
            }
            let mut choice = app.settings.audio_device.clone();
            ui.selectable_value(&mut choice, None, system.as_ref());
            match devices.names() {
                Some(names) => {
                    for name in names {
                        let label = name.clone();
                        ui.selectable_value(&mut choice, Some(name), label);
                    }
                }
                None => skeleton::text_line(ui, &palette, 0.7, 22.0, 14.0),
            }
            if choice != app.settings.audio_device {
                let previous = std::mem::replace(&mut app.settings.audio_device, choice);
                app.actions.push(Action::OutputDeviceChanged(previous));
                *changed = true;
                *dirty = true;
            }
        });
    note_select(&response.response);
    if response.inner.is_none() {
        ui.data_mut(|data| data.remove::<bool>(opened_id));
    }
}

/// How much the artwork and audio caches hold, measured on another thread
/// and again whenever the numbers are half a minute old. Until then the
/// page shows placeholders.
#[derive(Clone, Default)]
struct StorageSizes {
    state: std::sync::Arc<std::sync::Mutex<SizesState>>,
}

#[derive(Default)]
struct SizesState {
    art: Option<u64>,
    audio: Option<u64>,
    measured: Option<std::time::Instant>,
    busy: bool,
    art_dir: std::path::PathBuf,
    audio_dir: std::path::PathBuf,
}

impl StorageSizes {
    fn current(
        ctx: &egui::Context,
        art_dir: &std::path::Path,
        audio_dir: &std::path::Path,
    ) -> Self {
        let id = egui::Id::new("settings-storage-sizes");
        let sizes = ctx
            .data(|data| data.get_temp::<Self>(id))
            .unwrap_or_else(|| {
                let sizes = Self::default();
                ctx.data_mut(|data| data.insert_temp(id, sizes.clone()));
                sizes
            });
        {
            let mut state = sizes.lock();
            state.art_dir = art_dir.to_path_buf();
            state.audio_dir = audio_dir.to_path_buf();
            let stale = state
                .measured
                .is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(30));
            if !stale || state.busy {
                return sizes.clone();
            }
        }
        sizes.measure(ctx, std::time::Duration::ZERO);
        sizes
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SizesState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn art(&self) -> Option<u64> {
        self.lock().art
    }

    fn audio(&self) -> Option<u64> {
        self.lock().audio
    }

    /// After a cache was cleared: forget the numbers and count once the
    /// files are gone.
    fn measure_again(&self, ctx: &egui::Context) {
        {
            let mut state = self.lock();
            if state.busy {
                return;
            }
            state.art = None;
        }
        self.measure(ctx, std::time::Duration::from_millis(1500));
    }

    fn measure(&self, ctx: &egui::Context, delay: std::time::Duration) {
        let (art_dir, audio_dir) = {
            let mut state = self.lock();
            if state.busy {
                return;
            }
            state.busy = true;
            (state.art_dir.clone(), state.audio_dir.clone())
        };
        let (sizes, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let art = directory_size(&art_dir, 0);
            let audio = directory_size(&audio_dir, 0);
            let mut state = sizes.lock();
            state.art = Some(art);
            state.audio = Some(audio);
            state.measured = Some(std::time::Instant::now());
            state.busy = false;
            ctx.request_repaint();
        });
    }
}

/// The bytes in the files under `path`; what cannot be read counts as none.
fn directory_size(path: &std::path::Path, depth: u8) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth < 8 => directory_size(&entry.path(), depth + 1),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |meta| meta.len()),
            _ => 0,
        })
        .sum()
}

/// A size as text, or a placeholder bar while it is being measured.
fn size_label(ui: &mut egui::Ui, palette: &Palette, bytes: Option<u64>) {
    match bytes {
        Some(bytes) => {
            theme::text(
                ui,
                crate::util::format_bytes(bytes),
                theme::medium(13.0),
                palette.secondary,
            );
        }
        None => {
            skeleton::block(ui, palette, Vec2::new(56.0, 14.0), 4.0);
        }
    }
}

/// Mutable state threaded through each settings section during one frame.
struct SettingsState<'a> {
    needle: &'a str,
    changed: bool,
    playback_dirty: bool,
    any_visible: bool,
}

/// Cached 64x24 white-alpha radial glow matching TIDAL 2.49.0's
/// `radial-gradient(65% 240% at 4% 50%, tint, transparent)` behind the active
/// audio-quality row and Account banner.
fn quality_glow_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::new("settings-quality-radial-glow");
    if let Some(tex) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let (w, h) = (64usize, 24usize);
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let fy = y as f32 / (h - 1) as f32;
        let dy = (fy - 0.50) / 2.40;
        for x in 0..w {
            let fx = x as f32 / (w - 1) as f32;
            let dx = (fx - 0.04) / 0.65;
            let d = (dx * dx + dy * dy).sqrt().clamp(0.0, 1.0);
            let alpha = ((1.0 - d).powf(1.35) * 255.0).round() as u8;
            pixels.push(Color32::from_rgba_unmultiplied(255, 255, 255, alpha));
        }
    }
    let image = egui::ColorImage::new([w, h], pixels);
    let tex = ctx.load_texture(
        "settings-quality-radial-glow",
        image,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(id, tex.clone()));
    tex
}

/// TIDAL 2.49.0's glowing radio dot: a 10px solid dot inside a soft halo.
fn paint_radio_dot(
    painter: &egui::Painter,
    palette: &Palette,
    center: egui::Pos2,
    selected: bool,
    level: &str,
) {
    if selected {
        let dot_color = if palette.tidal_dark() {
            match level {
                "Max" => Color32::from_rgb(0xff, 0xd4, 0x32),
                "High" => Color32::from_rgb(0x33, 0xff, 0xee),
                _ => Color32::WHITE,
            }
        } else {
            let quality = match level {
                "Max" => crate::tidal_engine::Quality::HiResLossless,
                "High" => crate::tidal_engine::Quality::Lossless,
                _ => crate::tidal_engine::Quality::Low,
            };
            palette.playing(quality)
        };
        painter.circle_filled(center, 11.0, dot_color.gamma_multiply(0.20));
        painter.circle_filled(center, 5.0, dot_color);
    } else {
        let (halo, dot) = if palette.tidal_dark() {
            (
                Color32::from_white_alpha(15),
                Color32::from_rgb(0x6e, 0x6e, 0x76),
            )
        } else if palette.dark {
            (palette.text.gamma_multiply(0.08), palette.dim)
        } else {
            (Color32::from_black_alpha(15), palette.dim)
        };
        painter.circle_filled(center, 11.0, halo);
        painter.circle_filled(center, 5.0, dot);
    }
}

fn draw_account_tab(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let display_name = app.user_display_name();
    let connected_user = match &app.auth {
        crate::backend::AuthStatus::Connected { username } if !username.trim().is_empty() => {
            Some(username.trim().to_string())
        }
        _ => None,
    };
    let email = connected_user
        .as_deref()
        .filter(|u| u.contains('@'))
        .map(str::to_string);
    let username_val = connected_user
        .as_deref()
        .filter(|u| !u.contains('@'))
        .map(str::to_string)
        .or_else(|| (!display_name.is_empty()).then(|| display_name.clone()));
    let plan = app
        .subscription
        .as_deref()
        .map(|plan| match plan {
            "HIFI" => "TIDAL HiFi".to_string(),
            "HIFI_PLUS" => "TIDAL HiFi Plus".to_string(),
            "PREMIUM" => "TIDAL Premium".to_string(),
            "FREE" => gettext(locale, "TIDAL Free, playback needs a subscription").into_owned(),
            other => format!("TIDAL {other}"),
        })
        .unwrap_or_else(|| "TIDAL".to_string());

    let banner_rows = [RowText::new("Edit profile", display_name.clone())];
    if needle.is_empty() || section_matches(needle, "Account Profile", &banner_rows) {
        state.any_visible = true;
        outlined_card(ui, &palette, 40.0, |ui| {
            let glow_slot = ui.painter().add(egui::Shape::Noop);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let avatar = app.user.as_ref().and_then(|user| {
                    pick_image(&user.images, app.art_px(56.0)).map(str::to_string)
                });
                widgets::cover(ui, &palette, avatar.as_deref(), 56.0, 28.0, Icon::User);
                let shown_name = if display_name.is_empty() {
                    "TIDAL"
                } else {
                    display_name.as_str()
                };
                let edit_w = settings_button_width(ui, "Edit profile") + 16.0;
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - edit_w).max(80.0));
                    ui.add_space(16.0);
                    theme::text(ui, shown_name, theme::bold(20.0), palette.text);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if settings_button(ui, &palette, "Edit profile").clicked() {
                        app.actions.push(Action::OpenEditProfile);
                    }
                });
            });
            if palette.dark {
                let inner = egui::Rect::from_min_max(
                    egui::pos2(
                        ui.max_rect().left() - (widgets::SETTING_CARD_MARGIN_X - 1.0),
                        row.response.rect.top() - (widgets::SETTING_ROW_PADDING - 1.0),
                    ),
                    egui::pos2(
                        ui.max_rect().right() + (widgets::SETTING_CARD_MARGIN_X - 1.0),
                        row.response.rect.bottom() + (widgets::SETTING_ROW_PADDING - 1.0),
                    ),
                );
                let tex = quality_glow_texture(ui.ctx());
                let (r, g, b) = app
                    .studio
                    .home
                    .get()
                    .and_then(|h| h.background_color.as_deref())
                    .and_then(crate::api::tidal::studio::parse_hex_rgb)
                    .map(|(r, g, b)| (r.max(150), g.max(140), b.max(145)))
                    .unwrap_or_else(|| {
                        if palette.tidal_dark() {
                            (195, 180, 185)
                        } else {
                            let [ar, ag, ab, _] = palette.accent.to_srgba_unmultiplied();
                            (ar, ag, ab)
                        }
                    });
                let alpha = if palette.tidal_dark() { 48 } else { 32 };
                let tint = Color32::from_rgba_unmultiplied(r, g, b, alpha);
                let glow_r = crate::native_theme::active().map_or(15u8, |nt| {
                    (nt.corners.card.clamp(0.0, 255.0).round() as u8).saturating_sub(1)
                });
                ui.painter().set(
                    glow_slot,
                    egui::Shape::Rect(
                        egui::epaint::RectShape::filled(inner, CornerRadius::same(glow_r), tint)
                            .with_texture(
                                tex.id(),
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            ),
                    ),
                );
            }
        });
    }

    let manage = gettext(locale, "Manage");
    let personal_info = "Personal info";
    let personal_rows = [
        RowText::new(
            "First name",
            if display_name.is_empty() {
                "-".to_string()
            } else {
                display_name.clone()
            },
        ),
        RowText::new("Email", email.clone().unwrap_or_default()).when(email.is_some()),
    ];
    if section_matches(needle, personal_info, &personal_rows) {
        state.any_visible = true;
        section(ui, &palette, personal_info, |ui| {
            filtered_row(
                ui,
                &palette,
                needle,
                personal_info,
                &personal_rows[0],
                |ui| {
                    if settings_icon_button(
                        ui,
                        &palette,
                        Some(Icon::ExternalLink),
                        true,
                        &manage,
                        false,
                    )
                    .clicked()
                    {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab("https://account.tidal.com"));
                    }
                },
            );
            filtered_row(
                ui,
                &palette,
                needle,
                personal_info,
                &personal_rows[1],
                |_| {},
            );
        });
    }

    let account = gettext(locale, "Account");
    let sign_out = gettext(locale, "Sign out");
    let my_activity = gettext(locale, "My Activity");
    let sub_rows = [
        RowText::new("Current subscription", plan),
        RowText::new("Username", username_val.clone().unwrap_or_default())
            .when(username_val.is_some()),
    ];
    let action_rows = [
        RowText::new("Notification settings", ""),
        RowText::new("Change password", ""),
        RowText::new(my_activity.clone(), ""),
        RowText::new(sign_out.clone(), "Sign out of TIDAL on this computer."),
    ];
    let sub_any = section_matches(needle, &account, &sub_rows);
    let action_any = section_matches(needle, &account, &action_rows);
    if sub_any || action_any {
        state.any_visible = true;
        section_heading(ui, &palette, &account);
        if sub_any {
            let gap = if action_any { 16.0 } else { 40.0 };
            card_gap(ui, &palette, gap, |ui| {
                filtered_row(ui, &palette, needle, &account, &sub_rows[0], |ui| {
                    if settings_icon_button(
                        ui,
                        &palette,
                        Some(Icon::ExternalLink),
                        true,
                        &manage,
                        false,
                    )
                    .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                            "https://account.tidal.com/subscription",
                        ));
                    }
                });
                filtered_row(ui, &palette, needle, &account, &sub_rows[1], |_| {});
            });
        }
        if action_any {
            card(ui, &palette, |ui| {
                if action_rows[0].matches(needle, &account)
                    && clickable_row(
                        ui,
                        &palette,
                        &action_rows[0].title,
                        "",
                        None,
                        Icon::ExternalLink,
                    )
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(
                        "https://account.tidal.com/notifications",
                    ));
                }
                if action_rows[1].matches(needle, &account)
                    && clickable_row(
                        ui,
                        &palette,
                        &action_rows[1].title,
                        "",
                        None,
                        Icon::ExternalLink,
                    )
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://account.tidal.com/security"));
                }
                if action_rows[2].matches(needle, &account)
                    && clickable_row(
                        ui,
                        &palette,
                        &action_rows[2].title,
                        "",
                        None,
                        Icon::ChevronRight,
                    )
                    .clicked()
                {
                    app.actions.push(Action::Open(Page::MyActivity));
                }
                filtered_row(ui, &palette, needle, &account, &action_rows[3], |ui| {
                    if settings_button(ui, &palette, &sign_out).clicked() {
                        app.actions.push(Action::ShowDialog(Dialog::ConfirmSignOut));
                    }
                });
            });
        }
    }
}

fn draw_audio_quality_section(
    app: &mut App,
    ui: &mut egui::Ui,
    state: &mut SettingsState<'_>,
    show_audiophile: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let audio_quality = gettext(locale, "Audio quality");
    let low_title = pgettext(locale, "streaming quality", "Low");
    let high_title = pgettext(locale, "streaming quality", "High");
    let max_title = pgettext(locale, "streaming quality", "Max");
    let tier_rows = [
        RowText::new(low_title, "Balance audio quality and data consumption")
            .test("audio-quality-low"),
        RowText::new(high_title, gettext(locale, "16-bit, 44.1 kHz")).test("audio-quality-high"),
        RowText::new(max_title, gettext(locale, "Up to 24-bit, 192 kHz")).test("audio-quality-max"),
    ];
    let low_matches = tier_rows[0].matches(needle, &audio_quality)
        || (!needle.is_empty() && "320 kbps 96 kbps".contains(needle));
    let visible_tiers: Vec<usize> = [
        low_matches,
        tier_rows[1].matches(needle, &audio_quality),
        tier_rows[2].matches(needle, &audio_quality),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(i, matched)| matched.then_some(i))
    .collect();

    let adaptive = gettext(locale, "Adaptive streaming");
    let bit_perfect = gettext(locale, "Bit-perfect (exclusive mode)");
    let extra_rows = [
        RowText::new(
            adaptive.clone(),
            gettext(
                locale,
                "Automatically adjust audio quality based on your network conditions",
            ),
        ),
        RowText::new(
            bit_perfect.clone(),
            gettext(
                locale,
                "Holds the audio device and sends each track at its own format, untouched. Equalizer, normalisation and crossfade are off while it is on; volume moves the device's own control when it has one.",
            ),
        ),
    ];
    let extras_any = show_audiophile && section_matches(needle, &audio_quality, &extra_rows);
    if visible_tiers.is_empty() && !extras_any {
        return;
    }

    state.any_visible = true;
    section_heading(ui, &palette, &audio_quality);

    if !visible_tiers.is_empty() {
        let low_id = egui::Id::new(LOW_BITRATE_320_ID);
        let mut low_is_320 = ui
            .data(|data| data.get_temp::<bool>(low_id))
            .unwrap_or(true);
        if app.settings.tidal_quality == "LOW" {
            low_is_320 = false;
        } else if app.settings.tidal_quality == "HIGH" {
            low_is_320 = true;
        }
        ui.data_mut(|data| data.insert_temp(low_id, low_is_320));

        let glow_tex = quality_glow_texture(ui.ctx());
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        note(SettingsPage::card);
        let native = crate::native_theme::active();
        let card_r = native
            .as_deref()
            .map_or(16u8, |nt| nt.corners.card.clamp(0.0, 255.0).round() as u8);
        let inner_r = card_r.saturating_sub(1);
        let card_corners = CornerRadius::same(card_r);
        let card_fill = widgets::setting_card_fill(&palette);
        let card_stroke = Stroke::new(1.0, widgets::setting_card_line(&palette));
        let bg_slot = native.as_ref().map(|_| ui.painter().add(egui::Shape::Noop));
        let card_frame = if bg_slot.is_some() {
            Frame::new().fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        } else {
            Frame::new().fill(card_fill).stroke(card_stroke)
        };
        let card_rect = card_frame
            .corner_radius(card_corners)
            .inner_margin(Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                let count = visible_tiers.len();
                for (pos, &tier) in visible_tiers.iter().enumerate() {
                    let is_first = pos == 0;
                    let is_last = pos + 1 == count;
                    let row_info = &tier_rows[tier];
                    let (level, selected) = match tier {
                        0 => (
                            "Low",
                            matches!(app.settings.tidal_quality.as_str(), "LOW" | "HIGH"),
                        ),
                        1 => (
                            "High",
                            !matches!(
                                app.settings.tidal_quality.as_str(),
                                "LOW" | "HIGH" | "HI_RES_LOSSLESS"
                            ),
                        ),
                        _ => ("Max", app.settings.tidal_quality == "HI_RES_LOSSLESS"),
                    };
                    let (row_rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 74.0),
                        egui::Sense::hover(),
                    );
                    let click_rect = if tier == 0 {
                        egui::Rect::from_min_max(
                            row_rect.min,
                            egui::pos2(
                                (row_rect.right() - 134.0).max(row_rect.left()),
                                row_rect.max.y,
                            ),
                        )
                    } else {
                        row_rect
                    };
                    let response = ui.interact(
                        click_rect,
                        ui.id().with(("audio-quality-tier", tier)),
                        egui::Sense::click(),
                    );
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let corners = CornerRadius {
                        nw: if is_first { inner_r } else { 0 },
                        ne: if is_first { inner_r } else { 0 },
                        sw: if is_last { inner_r } else { 0 },
                        se: if is_last { inner_r } else { 0 },
                    };
                    let circle = egui::Rect::from_center_size(
                        egui::pos2(row_rect.left() + 28.0, row_rect.center().y),
                        Vec2::splat(20.0),
                    );
                    let mut words = [None; 2];
                    if ui.is_rect_visible(row_rect) {
                        let painter = ui.painter();
                        if selected {
                            let glow_tint = if palette.tidal_dark() {
                                match tier {
                                    0 => Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                                    1 => Color32::from_rgba_unmultiplied(0x33, 0xff, 0xee, 30),
                                    _ => Color32::from_rgba_unmultiplied(0xff, 0xd4, 0x32, 30),
                                }
                            } else {
                                let q = match tier {
                                    0 => crate::tidal_engine::Quality::Low,
                                    1 => crate::tidal_engine::Quality::Lossless,
                                    _ => crate::tidal_engine::Quality::HiResLossless,
                                };
                                palette.playing(q).gamma_multiply(0.11)
                            };
                            painter.add(
                                egui::epaint::RectShape::filled(row_rect, corners, glow_tint)
                                    .with_texture(glow_tex.id(), uv),
                            );
                        } else if response.hovered() {
                            let hover_bg = if palette.tidal_dark() {
                                Color32::from_white_alpha(8)
                            } else {
                                palette.surface_hover.gamma_multiply(0.55)
                            };
                            painter.rect_filled(row_rect, corners, hover_bg);
                        }
                        if !is_first {
                            painter.hline(
                                (row_rect.left() + 16.0)..=(row_rect.right() - 16.0),
                                row_rect.top() + 0.5,
                                Stroke::new(1.0, widgets::setting_card_line(&palette)),
                            );
                        }
                        paint_radio_dot(painter, &palette, circle.center(), selected, level);
                        let x = row_rect.left() + 56.0;
                        words[0] = Some(painter.text(
                            egui::pos2(x, row_rect.top() + 17.0),
                            egui::Align2::LEFT_TOP,
                            row_info.title.as_ref(),
                            theme::semibold(14.0),
                            palette.text,
                        ));
                        words[1] = Some(painter.text(
                            egui::pos2(x, row_rect.top() + 39.0),
                            egui::Align2::LEFT_TOP,
                            row_info.description.as_ref(),
                            theme::medium(12.0),
                            if palette.tidal_dark() {
                                Color32::from_rgb(175, 175, 182)
                            } else {
                                palette.secondary
                            },
                        ));
                    }
                    if super::plugin_dom::on() {
                        let [title_rect, desc_rect] =
                            words.map(|r| r.and_then(super::plugin_dom::rect));
                        let title_s = row_info.title.to_string();
                        let desc_s = row_info.description.to_string();
                        let circle_r = super::plugin_dom::rect(circle);
                        let row_r = super::plugin_dom::rect(row_rect);
                        let test = row_info.test;
                        note(|s| {
                            s.row(test);
                            s.control(SettingsControlKind::Radio(selected, level), circle_r);
                            if let Some(row) = s.open() {
                                row.rect = row_r;
                                row.title = Some((title_s, title_rect));
                                row.description = Some((desc_s, desc_rect));
                            }
                        });
                    }
                    if tier == 0 {
                        let combo_rect = egui::Rect::from_min_max(
                            egui::pos2(row_rect.right() - 126.0, row_rect.top()),
                            egui::pos2(row_rect.right() - 16.0, row_rect.bottom()),
                        );
                        let mut combo_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(combo_rect)
                                .layout(Layout::right_to_left(Align::Center)),
                        );
                        widgets::tidal_combo_style(&mut combo_ui, &palette);
                        let selected_label = if low_is_320 { "320 kbps" } else { "96 kbps" };
                        let mut picked = low_is_320;
                        let mut picked_now = false;
                        let combo = egui::ComboBox::from_id_salt("audio-quality-low-select")
                            .icon(widgets::combo_chevron)
                            .selected_text(selected_label)
                            .width(106.0)
                            .show_ui(&mut combo_ui, |ui| {
                                if ui.selectable_label(picked, "320 kbps").clicked() {
                                    picked = true;
                                    picked_now = true;
                                }
                                if ui.selectable_label(!picked, "96 kbps").clicked() {
                                    picked = false;
                                    picked_now = true;
                                }
                            });
                        note_select(&combo.response);
                        if picked_now {
                            low_is_320 = picked;
                            ui.data_mut(|data| data.insert_temp(low_id, low_is_320));
                            let next = if picked { "HIGH" } else { "LOW" };
                            if app.settings.tidal_quality != next {
                                app.settings.tidal_quality = next.to_string();
                                state.changed = true;
                                app.actions.push(Action::RestartEngine);
                            }
                        }
                    }
                    if super::plugin_dom::on() {
                        note(|s| s.open_row = false);
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::RadioButton,
                            true,
                            selected,
                            row_info.title.as_ref(),
                        )
                    });
                    theme::focus_ring(ui, &response);
                    if response.clicked() && !selected {
                        let next = match tier {
                            0 => {
                                if low_is_320 {
                                    "HIGH"
                                } else {
                                    "LOW"
                                }
                            }
                            1 => "LOSSLESS",
                            _ => "HI_RES_LOSSLESS",
                        };
                        app.settings.tidal_quality = next.to_string();
                        state.changed = true;
                        app.actions.push(Action::RestartEngine);
                    }
                }
            })
            .response
            .rect;
        if let (Some(slot), Some(nt)) = (bg_slot, native.as_deref()) {
            widgets::paint_native_region_into(
                ui,
                slot,
                card_rect,
                card_corners,
                crate::native_theme::RegionKind::Cards,
                nt,
                card_fill,
                card_stroke,
                egui::epaint::Shadow::NONE,
            );
        }
        let noted = super::plugin_dom::rect(card_rect);
        note(|s| s.card_rect(noted));
        ui.add_space(if extras_any { 16.0 } else { 40.0 });
    }

    if extras_any {
        card(ui, &palette, |ui| {
            filtered_row(ui, &palette, needle, &audio_quality, &extra_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &adaptive,
                    &mut app.settings.adaptive_streaming,
                )
                .changed()
                {
                    state.changed = true;
                    app.actions.push(Action::RestartEngine);
                }
            });
            filtered_row(ui, &palette, needle, &audio_quality, &extra_rows[1], |ui| {
                if widgets::switch(ui, &palette, &bit_perfect, &mut app.settings.bit_perfect)
                    .changed()
                {
                    state.changed = true;
                    app.actions.push(Action::RestartEngine);
                }
            });
            if extra_rows[1].matches(needle, &audio_quality) {
                super::audio_output::details(app, ui, &mut state.changed);
            }
        });
    }
}

fn draw_playback_shared_section(
    app: &mut App,
    ui: &mut egui::Ui,
    state: &mut SettingsState<'_>,
    show_apply: bool,
) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let playback = gettext(locale, "Playback");
    let normalize_volume = gettext(locale, "Normalize volume");
    let autoplay = gettext(locale, "Autoplay");
    let allow_explicit = gettext(locale, "Allow explicit content");
    let allow_ai = gettext(locale, "Allow AI content");
    let blocked = gettext(locale, "Blocked");

    let card1_rows = [
        RowText::new(
            normalize_volume.clone(),
            gettext(locale, "Set the same volume level for all tracks."),
        )
        .test("switch-volume-normalization"),
        RowText::new(
            "Sound output",
            gettext(locale, "The speakers or headphones to play on."),
        )
        .test("select-sound-output"),
    ];
    let card2_rows = [
        RowText::new(
            autoplay.clone(),
            gettext(locale, "Keep playing similar content when your queue ends."),
        )
        .test("switch-autoplay"),
        RowText::new(
            allow_explicit.clone(),
            gettext(
                locale,
                "When on, music labeled with the E badge will be playable. To prevent explicit music from playing, switch this off. Videos aren't included. (Tracks will appear greyed out.)",
            ),
        )
        .test("switch-explicit-content"),
        RowText::new(
            allow_ai.clone(),
            gettext(
                locale,
                "When on, music labeled with the AI badge will be playable. To prevent AI-labeled music from playing, switch this off. (Tracks will appear greyed out.)",
            ),
        )
        .test("switch-ai-content"),
    ];
    let card3_rows = [RowText::new(
        blocked.clone(),
        gettext(locale, "View and edit your blocked content."),
    )];

    let card1_any = section_matches(needle, &playback, &card1_rows);
    let card2_any = section_matches(needle, &playback, &card2_rows);
    let card3_any = section_matches(needle, &playback, &card3_rows);
    if !(card1_any || card2_any || card3_any) {
        return;
    }

    state.any_visible = true;
    section_heading(ui, &palette, &playback);
    // TIDAL's Playback section is a scroll target (its links scroll to it).
    note(|s| {
        if let Some(section) = s.sections.last_mut() {
            section.scroll_target = true;
        }
    });

    if card1_any {
        let gap = if card2_any || card3_any {
            16.0
        } else if state.playback_dirty && show_apply {
            12.0
        } else {
            40.0
        };
        card_gap(ui, &palette, gap, |ui| {
            filtered_row(ui, &palette, needle, &playback, &card1_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &normalize_volume,
                    &mut app.settings.normalisation,
                )
                .changed()
                {
                    state.changed = true;
                    state.playback_dirty = true;
                }
            });
            filtered_row(ui, &palette, needle, &playback, &card1_rows[1], |ui| {
                output_device_picker(app, ui, &mut state.changed, &mut state.playback_dirty);
            });
        });
    }

    if card2_any {
        let gap = if card3_any {
            16.0
        } else if state.playback_dirty && show_apply {
            12.0
        } else {
            40.0
        };
        card_gap(ui, &palette, gap, |ui| {
            filtered_row(ui, &palette, needle, &playback, &card2_rows[0], |ui| {
                if widgets::switch(ui, &palette, &autoplay, &mut app.settings.autoplay).changed() {
                    state.changed = true;
                    state.playback_dirty = true;
                }
            });
            filtered_row(ui, &palette, needle, &playback, &card2_rows[1], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &allow_explicit,
                    &mut app.settings.allow_explicit,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &playback, &card2_rows[2], |ui| {
                if widgets::switch(ui, &palette, &allow_ai, &mut app.settings.allow_ai).changed() {
                    state.changed = true;
                }
            });
        });
    }

    if card3_any {
        let gap = if state.playback_dirty && show_apply {
            12.0
        } else {
            40.0
        };
        card_gap(ui, &palette, gap, |ui| {
            if clickable_row(
                ui,
                &palette,
                &card3_rows[0].title,
                &card3_rows[0].description,
                None,
                Icon::ChevronRight,
            )
            .clicked()
            {
                app.actions.push(Action::ShowBlocked);
            }
        });
    }

    if state.playback_dirty && show_apply {
        let apply_playback = gettext(locale, "Apply and restart playback");
        let apply_playback_note =
            gettext(locale, "Restart local playback to apply these settings.");
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            if theme::pill_button(ui, &palette, &apply_playback, true).clicked() {
                app.actions.push(Action::RestartEngine);
                state.playback_dirty = false;
            }
            theme::subtle(ui, &palette, &apply_playback_note);
        });
        ui.add_space(32.0);
    }
}

fn draw_display_section(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let display = "Display";
    let audio_metadata = gettext(locale, "Audio metadata");
    let hide_uploads = gettext(locale, "Hide Uploads tab");
    let collection_in_sidebar = gettext(locale, "Show collection in sidebar");

    let card1_rows = [RowText::new(
        gettext(locale, "Player background"),
        gettext(
            locale,
            "Choose your preferred look for the player background.",
        ),
    )
    .test("appearance-settings")];
    let card2_rows = [
        RowText::new(
            audio_metadata.clone(),
            gettext(locale, "Show additional fields (e.g. BPM) in track lists."),
        )
        .test("switch-dj-metadata"),
        RowText::new(
            "Alphanumeric keys",
            "Display musical keys as alphanumeric codes (e.g., 5A, 11B).",
        )
        .test("switch-dj-metadata-key-camelot"),
    ];
    let card3_rows = [
        RowText::new(
            hide_uploads.clone(),
            gettext(locale, "Hide the Uploads tab from the navigation."),
        )
        .test("switch-hide-upload-tab"),
        RowText::new(
            collection_in_sidebar.clone(),
            gettext(
                locale,
                "Show all collection items directly in the sidebar instead of a submenu.",
            ),
        )
        .test("switch-pin-collection-to-sidebar"),
    ];

    let card1_any = section_matches(needle, display, &card1_rows);
    let card2_any = section_matches(needle, display, &card2_rows);
    let card3_any = section_matches(needle, display, &card3_rows);
    if !(card1_any || card2_any || card3_any) {
        return;
    }

    state.any_visible = true;
    section_heading(ui, &palette, display);
    if card1_any {
        let gap = if card2_any || card3_any { 16.0 } else { 40.0 };
        card_gap(ui, &palette, gap, |ui| {
            filtered_row_sized(
                ui,
                &palette,
                needle,
                display,
                &card1_rows[0],
                super::player_background::PICKER_WIDTH,
                |ui| {
                    let labels = [
                        pgettext(locale, "player background", "Color"),
                        pgettext(locale, "player background", "Blur"),
                    ];
                    if super::player_background::picker(
                        ui,
                        &palette,
                        [&labels[0], &labels[1]],
                        &mut app.settings.player_background,
                    ) {
                        state.changed = true;
                    }
                },
            );
        });
    }
    if card2_any {
        let gap = if card3_any { 16.0 } else { 40.0 };
        card_gap(ui, &palette, gap, |ui| {
            filtered_row(ui, &palette, needle, display, &card2_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &audio_metadata,
                    &mut app.settings.audio_metadata,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
            filtered_row(ui, &palette, needle, display, &card2_rows[1], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    "Alphanumeric keys",
                    &mut app.settings.alphanumeric_keys,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
        });
    }
    if card3_any {
        card(ui, &palette, |ui| {
            filtered_row(ui, &palette, needle, display, &card3_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &hide_uploads,
                    &mut app.settings.hide_uploads_tab,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
            filtered_row(ui, &palette, needle, display, &card3_rows[1], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &collection_in_sidebar,
                    &mut app.settings.collection_in_sidebar,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
        });
    }
}

fn draw_appearance_section(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let appearance = gettext(locale, "Appearance");
    let theme_title = gettext(locale, "Theme");
    let accent_from_art = gettext(locale, "Colour from album art");
    let custom_titlebar = gettext(locale, "Use Tidalfast's title bar");
    let animated_covers = gettext(locale, "Animated covers");
    let show_custom_titlebar = cfg!(target_os = "linux") || app.windows_controls_visible();
    let appearance_rows = [
        RowText::new(
            theme_title.clone(),
            gettext(
                locale,
                "Follow system uses your desktop's light or dark appearance.",
            ),
        ),
        RowText::new("App theme", "Built-in and custom visual themes."),
        RowText::new(
            accent_from_art.clone(),
            gettext(
                locale,
                "Use the current cover's colour in the notch player.",
            ),
        )
        .when(cfg!(target_os = "macos")),
        RowText::new(
            gettext(locale, "Interface zoom"),
            super::keys::platform_shortcut(
                &gettext(
                    locale,
                    "Ctrl+Plus and Ctrl+Minus work anywhere; Ctrl+0 resets.",
                ),
                &gettext(
                    locale,
                    "Cmd+Plus and Cmd+Minus work anywhere; Cmd+0 resets.",
                ),
            )
            .to_owned(),
        ),
        RowText::new(
            custom_titlebar.clone(),
            gettext(
                locale,
                "Draw Tidalfast's own title bar and window buttons instead of the desktop's.",
            ),
        )
        .when(show_custom_titlebar),
        RowText::new(
            animated_covers.clone(),
            gettext(
                locale,
                "Play TIDAL's moving album covers, silently, where covers are shown large.",
            ),
        ),
    ];
    if !section_matches(needle, &appearance, &appearance_rows) {
        return;
    }

    state.any_visible = true;
    section(ui, &palette, &appearance, |ui| {
        filtered_row(
            ui,
            &palette,
            needle,
            &appearance,
            &appearance_rows[0],
            |ui| {
                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                    let selected = app.settings.theme.label(locale);
                    widgets::tidal_combo_style(ui, &palette);
                    let response = egui::ComboBox::from_id_salt("appearance_theme")
                        .icon(widgets::combo_chevron)
                        .selected_text(selected.as_ref())
                        .width(200.0_f32.min(ui.available_width()))
                        .show_ui(ui, |ui| {
                            for choice in ThemeChoice::ALL {
                                if ui
                                    .selectable_label(
                                        app.settings.theme == choice,
                                        choice.label(locale).as_ref(),
                                    )
                                    .clicked()
                                {
                                    app.actions.push(Action::SetTheme(choice));
                                }
                            }
                        });
                    note_select(&response.response);
                    response.response.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            ui.is_enabled(),
                            theme_title.as_ref(),
                        );
                        info.current_text_value = Some(selected.to_string());
                        info
                    });
                });
            },
        );
        filtered_row_sized(
            ui,
            &palette,
            needle,
            &appearance,
            &appearance_rows[1],
            436.0,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let active_id = app.settings.native_theme.as_deref();
                    let default_id = crate::native_theme::presets::DEFAULT_ID;
                    let is_default = active_id.is_none() || active_id == Some(default_id);
                    let selected_name = active_id
                        .and_then(|id| app.native_themes.find(id))
                        .map(|t| t.name.as_str())
                        .unwrap_or("Default")
                        .to_string();
                    let swatch_r = crate::native_theme::active()
                        .map_or(CornerRadius::same(5), |nt| {
                            CornerRadius::same(nt.corners.button.clamp(0.0, 5.0).round() as u8)
                        });
                    let (swatch, _) =
                        ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                    if ui.is_rect_visible(swatch) {
                        ui.painter().rect_filled(swatch, swatch_r, palette.window);
                        let accent_half = egui::Rect::from_min_max(
                            egui::pos2(swatch.center().x, swatch.top()),
                            swatch.max,
                        );
                        ui.painter().rect_filled(
                            accent_half,
                            CornerRadius {
                                nw: 0,
                                ne: swatch_r.ne,
                                sw: 0,
                                se: swatch_r.se,
                            },
                            palette.accent,
                        );
                        ui.painter().rect_stroke(
                            swatch,
                            swatch_r,
                            Stroke::new(1.0, palette.outline),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let mut next_theme: Option<Option<String>> = None;
                    widgets::tidal_combo_style(ui, &palette);
                    let combo_w = 160.0_f32.min((ui.available_width() - 230.0).max(110.0));
                    let response = egui::ComboBox::from_id_salt("appearance_native_theme")
                        .icon(widgets::combo_chevron)
                        .selected_text(&selected_name)
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(is_default, "Default").clicked() {
                                next_theme = Some(None);
                            }
                            for preset in crate::native_theme::NativeThemeStore::all_builtins() {
                                if preset.id == default_id {
                                    continue;
                                }
                                let sel = active_id == Some(preset.id.as_str());
                                if ui.selectable_label(sel, &preset.name).clicked() {
                                    next_theme = Some(Some(preset.id.clone()));
                                }
                            }
                            let custom = app.native_themes.all_custom();
                            if !custom.is_empty() {
                                ui.separator();
                                for theme in custom {
                                    let sel = active_id == Some(theme.id.as_str());
                                    if ui.selectable_label(sel, &theme.name).clicked() {
                                        next_theme = Some(Some(theme.id.clone()));
                                    }
                                }
                            }
                        });
                    if let Some(choice) = next_theme {
                        app.actions.push(Action::SetNativeTheme(choice));
                    }
                    note_select(&response.response);
                    response.response.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            ui.is_enabled(),
                            "App theme",
                        );
                        info.current_text_value = Some(selected_name.clone());
                        info
                    });
                    if settings_button(ui, &palette, "Customize").clicked() {
                        app.actions.push(Action::OpenThemeStudio(None));
                    }
                    if settings_button(ui, &palette, "Browse themes").clicked() {
                        app.actions.push(Action::Open(Page::Plugins));
                    }
                });
            },
        );
        if cfg!(target_os = "macos") {
            filtered_row(
                ui,
                &palette,
                needle,
                &appearance,
                &appearance_rows[2],
                |ui| {
                    if widgets::switch(
                        ui,
                        &palette,
                        &accent_from_art,
                        &mut app.settings.accent_from_art,
                    )
                    .changed()
                    {
                        state.changed = true;
                    }
                },
            );
        }
        filtered_row(
            ui,
            &palette,
            needle,
            &appearance,
            &appearance_rows[3],
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mut zoom = app.settings.zoom;
                    if settings_button(ui, &palette, "+").clicked() {
                        zoom = (zoom + 0.1).min(2.5);
                    }
                    theme::text(
                        ui,
                        format!("{:.0}%", zoom * 100.0),
                        theme::medium(13.5),
                        palette.text,
                    );
                    if settings_button(ui, &palette, "-").clicked() {
                        zoom = (zoom - 0.1).max(0.5);
                    }
                    if (zoom - app.settings.zoom).abs() > 0.001 {
                        app.settings.zoom = zoom;
                        ui.ctx().set_zoom_factor(zoom);
                        app.mark_settings_dirty();
                    }
                });
            },
        );
        if show_custom_titlebar {
            filtered_row(
                ui,
                &palette,
                needle,
                &appearance,
                &appearance_rows[4],
                |ui| {
                    let mut custom = app.settings.custom_titlebar;
                    if widgets::switch(ui, &palette, &custom_titlebar, &mut custom).changed() {
                        app.actions.push(Action::SetCustomTitlebar(custom));
                    }
                },
            );
        }
        filtered_row(
            ui,
            &palette,
            needle,
            &appearance,
            &appearance_rows[5],
            |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &animated_covers,
                    &mut app.settings.animated_covers,
                )
                .changed()
                {
                    if !app.settings.animated_covers {
                        crate::video_cover::stop_all();
                    }
                    state.changed = true;
                }
            },
        );
    });
}

fn draw_lastfm_badge(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .circle_filled(rect.center(), 20.0, Color32::WHITE);
        ui.painter().text(
            rect.center() - Vec2::new(0.0, 0.5),
            egui::Align2::CENTER_CENTER,
            "fm",
            theme::bold(15.5),
            Color32::from_rgb(17, 17, 19),
        );
    }
}

fn draw_listenbrainz_badge(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .circle_filled(rect.center(), 20.0, Color32::from_rgb(53, 48, 112));
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "LB",
            theme::bold(14.0),
            Color32::from_rgb(235, 116, 59),
        );
    }
}

fn draw_connect_section(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let connect_title = "Connect";
    let search_scope = format!("Connect {}", gettext(locale, "Scrobbling"));
    let lastfm_toggle = gettext(locale, "Scrobble to Last.fm");
    let listenbrainz_toggle = gettext(locale, "Scrobble to ListenBrainz");
    let now_playing_toggle = gettext(locale, "Send Now Playing");
    let sync_loved_toggle = gettext(locale, "Sync liked tracks");
    let scrobble_after_title = gettext(locale, "Scrobble after");
    let all_artists_toggle = gettext(locale, "Include all artists");
    let strip_remaster_toggle = gettext(locale, "Strip remaster tags");
    let strip_feat_toggle = gettext(locale, "Strip featuring tags");
    let scrobble_videos_toggle = gettext(locale, "Scrobble music videos");
    let any_scrobbler = app.settings.lastfm_enabled || app.settings.listenbrainz_enabled;

    let services_rows = [
        RowText::new("Last.fm", lastfm_toggle.clone()),
        RowText::new("ListenBrainz", listenbrainz_toggle.clone()),
    ];
    let option_rows = [
        RowText::new(now_playing_toggle.clone(), "").when(any_scrobbler),
        RowText::new(sync_loved_toggle.clone(), "").when(any_scrobbler),
        RowText::new(scrobble_after_title.clone(), "").when(any_scrobbler),
        RowText::new(all_artists_toggle.clone(), "").when(any_scrobbler),
        RowText::new(strip_remaster_toggle.clone(), "").when(any_scrobbler),
        RowText::new(strip_feat_toggle.clone(), "").when(any_scrobbler),
        RowText::new(scrobble_videos_toggle.clone(), "").when(any_scrobbler),
    ];
    let services_any = section_matches(needle, &search_scope, &services_rows);
    let options_any = any_scrobbler && section_matches(needle, &search_scope, &option_rows);
    if !services_any && !options_any {
        return;
    }

    state.any_visible = true;
    section_heading(ui, &palette, connect_title);
    let desc_color = if palette.tidal_dark() {
        Color32::from_rgb(175, 175, 182)
    } else {
        palette.secondary
    };

    if services_any {
        let gap = if options_any { 16.0 } else { 40.0 };
        card_with_gap(
            ui,
            &palette,
            widgets::setting_card_fill(&palette),
            gap,
            |ui| {
                if services_rows[0].matches(needle, &search_scope) {
                    widgets::setting_row_separator(ui, &palette);
                    let proxy_ready = crate::lastfm::proxy_available();
                    let subtitle = match &app.lastfm_status {
                        crate::lastfm::LastFmStatus::Connected { username } => {
                            gettext(locale, "Connected as {username}")
                                .replace("{username}", username)
                        }
                        crate::lastfm::LastFmStatus::Authorizing => {
                            gettext(locale, "Waiting for Last.fm...").into_owned()
                        }
                        _ => "Share what music you're enjoying on TIDAL.".to_string(),
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        draw_lastfm_badge(ui);
                        let ctrl_w = if app.settings.lastfm_enabled {
                            60.0
                        } else {
                            settings_button_width(ui, &gettext(locale, "Connect")) + 16.0
                        };
                        ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - ctrl_w).max(100.0));
                            theme::text(ui, "Last.fm", theme::semibold(14.0), palette.text);
                            theme::text(ui, subtitle, theme::medium(12.0), desc_color);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if app.settings.lastfm_enabled {
                                if widgets::switch(
                                    ui,
                                    &palette,
                                    &lastfm_toggle,
                                    &mut app.settings.lastfm_enabled,
                                )
                                .changed()
                                {
                                    state.changed = true;
                                    app.actions.push(Action::SetLastFmEnabled(
                                        app.settings.lastfm_enabled,
                                    ));
                                }
                            } else if settings_button(ui, &palette, &gettext(locale, "Connect"))
                                .clicked()
                            {
                                app.settings.lastfm_enabled = true;
                                state.changed = true;
                                app.actions.push(Action::SetLastFmEnabled(true));
                                if proxy_ready {
                                    app.actions.push(Action::ConnectLastFm);
                                }
                            }
                        });
                    });
                    if app.settings.lastfm_enabled {
                        ui.add_space(10.0);
                        let locked = matches!(
                            app.lastfm_status,
                            crate::lastfm::LastFmStatus::Connected { .. }
                                | crate::lastfm::LastFmStatus::Authorizing
                        );
                        let mut edited_now = false;
                        let mut commit = false;
                        let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if !proxy_ready
                            || !app.settings.lastfm_api_key.trim().is_empty()
                            || !app.settings.lastfm_api_secret.trim().is_empty()
                        {
                            ui.add_enabled_ui(!locked, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
                                    ui.vertical(|ui| {
                                        ui.set_width(half);
                                        let label = gettext(locale, "API key");
                                        let response = widgets::labeled_field(
                                            ui,
                                            &palette,
                                            locale,
                                            &label,
                                            &mut app.settings.lastfm_api_key,
                                            &label,
                                            false,
                                        );
                                        if response.changed() {
                                            edited_now = true;
                                            app.actions.push(Action::LastFmEdited);
                                        }
                                        if response.lost_focus() || (response.has_focus() && enter)
                                        {
                                            commit = true;
                                        }
                                    });
                                    ui.vertical(|ui| {
                                        ui.set_width(half);
                                        let label = gettext(locale, "API secret");
                                        let response = widgets::labeled_field(
                                            ui,
                                            &palette,
                                            locale,
                                            &label,
                                            &mut app.settings.lastfm_api_secret,
                                            &label,
                                            true,
                                        );
                                        if response.changed() {
                                            edited_now = true;
                                            app.actions.push(Action::LastFmEdited);
                                        }
                                        if response.lost_focus() || (response.has_focus() && enter)
                                        {
                                            commit = true;
                                        }
                                    });
                                });
                            });
                            if !locked && commit && (app.lastfm_credentials_dirty || edited_now) {
                                state.changed = true;
                                app.actions.push(Action::SaveLastFmCredentials);
                            }
                            ui.add_space(10.0);
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            match &app.lastfm_status {
                                crate::lastfm::LastFmStatus::Connected { username } => {
                                    if settings_button(ui, &palette, &gettext(locale, "Disconnect"))
                                        .clicked()
                                    {
                                        app.actions.push(Action::DisconnectLastFm);
                                    }
                                    let label = gettext(locale, "Connected as {username}")
                                        .replace("{username}", username);
                                    if settings_icon_button(
                                        ui,
                                        &palette,
                                        Some(Icon::ExternalLink),
                                        true,
                                        &label,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                                            crate::lastfm::profile_url(username),
                                        ));
                                    }
                                    if app.lastfm_pending > 0 {
                                        let queued = gettext(locale, "{count} queued")
                                            .replace("{count}", &app.lastfm_pending.to_string());
                                        theme::subtle(ui, &palette, &queued);
                                        if settings_button(ui, &palette, &gettext(locale, "Retry"))
                                            .clicked()
                                        {
                                            app.actions.push(Action::FlushLastFm);
                                        }
                                    } else if let Some(last) = &app.lastfm_last_scrobbled {
                                        theme::subtle(
                                            ui,
                                            &palette,
                                            &format!("{} - {}", last.artist, last.track),
                                        );
                                    }
                                }
                                crate::lastfm::LastFmStatus::Authorizing => {
                                    if settings_button(ui, &palette, &gettext(locale, "Cancel"))
                                        .clicked()
                                    {
                                        app.actions.push(Action::CancelLastFmConnect);
                                    }
                                    theme::subtle(
                                        ui,
                                        &palette,
                                        &gettext(locale, "Waiting for Last.fm..."),
                                    );
                                }
                                status => {
                                    let ready = proxy_ready
                                        || (!app.settings.lastfm_api_key.trim().is_empty()
                                            && !app.settings.lastfm_api_secret.trim().is_empty());
                                    if ui
                                        .add_enabled_ui(ready, |ui| {
                                            theme::pill_button(
                                                ui,
                                                &palette,
                                                &gettext(locale, "Connect"),
                                                true,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        state.changed = true;
                                        app.actions.push(Action::ConnectLastFm);
                                    }
                                    if !proxy_ready
                                        && settings_icon_button(
                                            ui,
                                            &palette,
                                            Some(Icon::ExternalLink),
                                            true,
                                            &gettext(locale, "Get API key"),
                                            false,
                                        )
                                        .clicked()
                                    {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                                            crate::lastfm::API_KEY_CREATE_URL,
                                        ));
                                    }
                                    match status {
                                        crate::lastfm::LastFmStatus::SessionExpired => {
                                            theme::subtle(
                                                ui,
                                                &palette,
                                                &gettext(locale, "Session expired"),
                                            );
                                        }
                                        crate::lastfm::LastFmStatus::Error(message) => {
                                            theme::subtle(ui, &palette, message);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        });
                    }
                }

                if services_rows[1].matches(needle, &search_scope) {
                    widgets::setting_row_separator(ui, &palette);
                    let subtitle = match &app.listenbrainz_status {
                        crate::listenbrainz::ListenBrainzStatus::Connected { username } => {
                            gettext(locale, "Connected as {username}")
                                .replace("{username}", username)
                        }
                        crate::listenbrainz::ListenBrainzStatus::Validating => {
                            gettext(locale, "Checking token...").into_owned()
                        }
                        _ => listenbrainz_toggle.to_string(),
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        draw_listenbrainz_badge(ui);
                        let ctrl_w = if app.settings.listenbrainz_enabled {
                            60.0
                        } else {
                            settings_button_width(ui, &gettext(locale, "Connect")) + 16.0
                        };
                        ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - ctrl_w).max(100.0));
                            theme::text(ui, "ListenBrainz", theme::semibold(14.0), palette.text);
                            theme::text(ui, subtitle, theme::medium(12.0), desc_color);
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if app.settings.listenbrainz_enabled {
                                if widgets::switch(
                                    ui,
                                    &palette,
                                    &listenbrainz_toggle,
                                    &mut app.settings.listenbrainz_enabled,
                                )
                                .changed()
                                {
                                    state.changed = true;
                                    app.actions.push(Action::SetListenBrainzEnabled(
                                        app.settings.listenbrainz_enabled,
                                    ));
                                }
                            } else if settings_button(ui, &palette, &gettext(locale, "Connect"))
                                .clicked()
                            {
                                app.settings.listenbrainz_enabled = true;
                                state.changed = true;
                                app.actions.push(Action::SetListenBrainzEnabled(true));
                            }
                        });
                    });
                    if app.settings.listenbrainz_enabled {
                        ui.add_space(10.0);
                        let lb_locked = matches!(
                            app.listenbrainz_status,
                            crate::listenbrainz::ListenBrainzStatus::Connected { .. }
                                | crate::listenbrainz::ListenBrainzStatus::Validating
                        );
                        let mut lb_edited = false;
                        let mut lb_commit = false;
                        let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                        ui.add_enabled_ui(!lb_locked, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
                                ui.vertical(|ui| {
                                    ui.set_width(half);
                                    let label = gettext(locale, "User token");
                                    let response = widgets::labeled_field(
                                        ui,
                                        &palette,
                                        locale,
                                        &label,
                                        &mut app.settings.listenbrainz_token,
                                        &label,
                                        true,
                                    );
                                    if response.changed() {
                                        lb_edited = true;
                                        app.actions.push(Action::ListenBrainzEdited);
                                    }
                                    if response.lost_focus() || (response.has_focus() && enter) {
                                        lb_commit = true;
                                    }
                                });
                                ui.vertical(|ui| {
                                    ui.set_width(half);
                                    let label = gettext(locale, "Server URL");
                                    let response = widgets::labeled_field(
                                        ui,
                                        &palette,
                                        locale,
                                        &label,
                                        &mut app.settings.listenbrainz_url,
                                        crate::listenbrainz::DEFAULT_API_URL,
                                        false,
                                    );
                                    if response.changed() {
                                        lb_edited = true;
                                        app.actions.push(Action::ListenBrainzEdited);
                                    }
                                    if response.lost_focus() || (response.has_focus() && enter) {
                                        lb_commit = true;
                                    }
                                });
                            });
                        });
                        if !lb_locked
                            && lb_commit
                            && (app.listenbrainz_credentials_dirty || lb_edited)
                        {
                            state.changed = true;
                            app.actions.push(Action::SaveListenBrainzConfig);
                        }
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            match &app.listenbrainz_status {
                                crate::listenbrainz::ListenBrainzStatus::Connected { username } => {
                                    if settings_button(ui, &palette, &gettext(locale, "Disconnect"))
                                        .clicked()
                                    {
                                        state.changed = true;
                                        app.actions.push(Action::DisconnectListenBrainz);
                                    }
                                    let label = gettext(locale, "Connected as {username}")
                                        .replace("{username}", username);
                                    if let Some(url) = crate::listenbrainz::profile_url(
                                        &app.settings.listenbrainz_url,
                                        username,
                                    ) {
                                        if settings_icon_button(
                                            ui,
                                            &palette,
                                            Some(Icon::ExternalLink),
                                            true,
                                            &label,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                                        }
                                    } else {
                                        theme::subtle(ui, &palette, &label);
                                    }
                                    if app.listenbrainz_pending > 0 {
                                        let queued = gettext(locale, "{count} queued").replace(
                                            "{count}",
                                            &app.listenbrainz_pending.to_string(),
                                        );
                                        theme::subtle(ui, &palette, &queued);
                                        if settings_button(ui, &palette, &gettext(locale, "Retry"))
                                            .clicked()
                                        {
                                            app.actions.push(Action::FlushListenBrainz);
                                        }
                                    } else if let Some(last) = &app.listenbrainz_last_scrobbled {
                                        theme::subtle(
                                            ui,
                                            &palette,
                                            &format!("{} - {}", last.artist, last.track),
                                        );
                                    }
                                }
                                crate::listenbrainz::ListenBrainzStatus::Validating => {
                                    theme::subtle(
                                        ui,
                                        &palette,
                                        &gettext(locale, "Checking token..."),
                                    );
                                }
                                status => {
                                    let ready = !app.settings.listenbrainz_token.trim().is_empty();
                                    if ui
                                        .add_enabled_ui(ready, |ui| {
                                            theme::pill_button(
                                                ui,
                                                &palette,
                                                &gettext(locale, "Connect"),
                                                true,
                                            )
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        state.changed = true;
                                        app.actions.push(Action::ConnectListenBrainz);
                                    }
                                    if settings_icon_button(
                                        ui,
                                        &palette,
                                        Some(Icon::ExternalLink),
                                        true,
                                        &gettext(locale, "Get token"),
                                        false,
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(
                                            crate::listenbrainz::TOKEN_SETTINGS_URL,
                                        ));
                                    }
                                    match status {
                                        crate::listenbrainz::ListenBrainzStatus::InvalidToken => {
                                            theme::subtle(
                                                ui,
                                                &palette,
                                                &gettext(locale, "Invalid token"),
                                            );
                                        }
                                        crate::listenbrainz::ListenBrainzStatus::Error(message) => {
                                            theme::subtle(ui, &palette, message);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        });
                    }
                }
            },
        );
    }

    if options_any {
        card(ui, &palette, |ui| {
            let mut opts_changed = false;
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &now_playing_toggle,
                    &mut app.settings.lastfm_now_playing,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[1], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &sync_loved_toggle,
                    &mut app.settings.lastfm_sync_loved,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            filtered_row_sized(
                ui,
                &palette,
                needle,
                &search_scope,
                &option_rows[2],
                240.0,
                |ui| {
                    let mut pct = app.settings.lastfm_scrobble_percent.clamp(
                        crate::scrobble::MIN_SCROBBLE_PERCENT,
                        crate::scrobble::MAX_SCROBBLE_PERCENT,
                    );
                    let resp = setting_slider(
                        ui,
                        &palette,
                        &mut pct,
                        crate::scrobble::MIN_SCROBBLE_PERCENT
                            ..=crate::scrobble::MAX_SCROBBLE_PERCENT,
                        |s| s.step_by(5.0),
                        |v| v.speed(1.0).suffix("%"),
                    );
                    if resp.changed() {
                        app.settings.lastfm_scrobble_percent = pct;
                        opts_changed = true;
                    }
                },
            );
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[3], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &all_artists_toggle,
                    &mut app.settings.lastfm_all_artists,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[4], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &strip_remaster_toggle,
                    &mut app.settings.lastfm_clean_tags,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[5], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &strip_feat_toggle,
                    &mut app.settings.lastfm_strip_feat,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &search_scope, &option_rows[6], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &scrobble_videos_toggle,
                    &mut app.settings.lastfm_scrobble_videos,
                )
                .changed()
                {
                    opts_changed = true;
                }
            });
            if opts_changed {
                state.changed = true;
                app.actions.push(Action::UpdateScrobbleOptions);
            }
        });
    }
}

fn draw_preferences_section(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let preferences = "Preferences";
    let keep_playing = gettext(locale, "Keep music playing when the window closes");
    let notch_widget = gettext(locale, "MacBook notch widget");
    let launch_login = gettext(locale, "Launch at login");
    let start_minimized = gettext(locale, "Start minimized");
    let enable_luna = gettext(locale, "Enable TidaLuna plugins");

    let card1_rows = [
        RowText::new(
            gettext(locale, "Language"),
            gettext(
                locale,
                "System follows your computer's language. Untranslated text stays in English.",
            ),
        )
        .test("select-language"),
        RowText::new(
            launch_login.clone(),
            gettext(locale, "Open Tidalfast when you log in to this computer."),
        )
        .test("switch-startup")
        .when(crate::autostart::supported()),
        RowText::new(
            keep_playing.clone(),
            super::keys::platform_shortcut(
                &gettext(
                    locale,
                    "Tidalfast hides to the system tray. Quit from the tray menu or with Ctrl+Q.",
                ),
                &gettext(
                    locale,
                    "Tidalfast hides to the system tray. Quit from the tray menu or with Cmd+Q.",
                ),
            )
            .to_owned(),
        )
        .test("switch-close-to-tray"),
        RowText::new(
            start_minimized.clone(),
            gettext(
                locale,
                "When Tidalfast opens at login, start with the window minimized.",
            ),
        )
        .when(crate::autostart::supported()),
        RowText::new(
            notch_widget.clone(),
            gettext(
                locale,
                "Show interactive Now Playing widget when hovering over the notch.",
            ),
        )
        .when(cfg!(target_os = "macos")),
    ];
    let card2_rows = [RowText::new(
        enable_luna.clone(),
        gettext(
            locale,
            "Run TidaLuna plugins inside Tidalfast. Off by default; turning it off unloads them and keeps them installed.",
        ),
    )];
    let card3_rows = [
        RowText::new("Terms & Conditions", ""),
        RowText::new("Privacy Notice", ""),
    ];

    let card1_any = section_matches(needle, preferences, &card1_rows);
    let card2_any = section_matches(needle, preferences, &card2_rows);
    let card3_any = section_matches(needle, preferences, &card3_rows);
    if !(card1_any || card2_any || card3_any) {
        return;
    }

    state.any_visible = true;
    section_heading(ui, &palette, preferences);
    if card1_any {
        let gap = if card2_any || card3_any { 16.0 } else { 40.0 };
        card_with_gap(
            ui,
            &palette,
            widgets::setting_card_fill(&palette),
            gap,
            |ui| {
                filtered_row(ui, &palette, needle, preferences, &card1_rows[0], |ui| {
                    language_picker(app, ui);
                });
                if crate::autostart::supported() {
                    filtered_row(ui, &palette, needle, preferences, &card1_rows[1], |ui| {
                        if widgets::switch(
                            ui,
                            &palette,
                            &launch_login,
                            &mut app.settings.launch_at_login,
                        )
                        .changed()
                        {
                            state.changed = true;
                        }
                    });
                }
                filtered_row(ui, &palette, needle, preferences, &card1_rows[2], |ui| {
                    if widgets::switch(
                        ui,
                        &palette,
                        &keep_playing,
                        &mut app.settings.keep_playing_in_background,
                    )
                    .changed()
                    {
                        state.changed = true;
                    }
                });
                if crate::autostart::supported() {
                    filtered_row(ui, &palette, needle, preferences, &card1_rows[3], |ui| {
                        if widgets::switch(
                            ui,
                            &palette,
                            &start_minimized,
                            &mut app.settings.start_minimized,
                        )
                        .changed()
                        {
                            state.changed = true;
                        }
                    });
                }
                #[cfg(target_os = "macos")]
                filtered_row(ui, &palette, needle, preferences, &card1_rows[4], |ui| {
                    if widgets::switch(
                        ui,
                        &palette,
                        &notch_widget,
                        &mut app.settings.mac_notch_widget,
                    )
                    .changed()
                    {
                        state.changed = true;
                    }
                });
            },
        );
    }

    if card2_any {
        let gap = if card3_any { 16.0 } else { 40.0 };
        card_with_gap(
            ui,
            &palette,
            widgets::setting_card_fill(&palette),
            gap,
            |ui| {
                filtered_row(ui, &palette, needle, preferences, &card2_rows[0], |ui| {
                    if widgets::switch(
                        ui,
                        &palette,
                        &enable_luna,
                        &mut app.settings.plugins.luna_enabled,
                    )
                    .changed()
                    {
                        state.changed = true;
                    }
                    if app.settings.plugins.luna_enabled
                        && settings_icon_button(
                            ui,
                            &palette,
                            Some(Icon::ChevronRight),
                            true,
                            &gettext(locale, "Manage"),
                            false,
                        )
                        .clicked()
                    {
                        app.actions.push(Action::Open(Page::Plugins));
                    }
                });
            },
        );
    }

    if card3_any {
        card(ui, &palette, |ui| {
            if card3_rows[0].matches(needle, preferences)
                && clickable_row(
                    ui,
                    &palette,
                    &card3_rows[0].title,
                    "",
                    None,
                    Icon::ExternalLink,
                )
                .clicked()
            {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab("https://tidal.com/terms"));
            }
            if card3_rows[1].matches(needle, preferences)
                && clickable_row(
                    ui,
                    &palette,
                    &card3_rows[1].title,
                    "",
                    None,
                    Icon::ExternalLink,
                )
                .clicked()
            {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab("https://tidal.com/privacy"));
            }
        });
    }
}

fn draw_about_tab(app: &mut App, ui: &mut egui::Ui, state: &mut SettingsState<'_>) {
    let palette = app.palette;
    let locale = app.locale;
    let needle = state.needle;
    let about = gettext(locale, "About");
    let not_affiliated = gettext(locale, "Tidalfast is not affiliated with TIDAL.");
    let check_for_updates = gettext(locale, "Check for updates");
    let checking = gettext(locale, "Checking…");
    let keyboard_shortcuts = gettext(locale, "Keyboard shortcuts");
    let source_code = gettext(locale, "Source code");
    let licenses = gettext(locale, "Licenses");
    let about_rows = [
        RowText::new(
            format!("Version Tidalfast {}", env!("CARGO_PKG_VERSION")),
            not_affiliated.clone(),
        ),
        RowText::new(
            format!("Release notes {check_for_updates} {checking}"),
            format!("{keyboard_shortcuts} {source_code} {licenses}"),
        ),
    ];
    if section_matches(needle, &about, &about_rows) {
        state.any_visible = true;
        section(ui, &palette, &about, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (tile, _) = ui.allocate_exact_size(Vec2::splat(72.0), egui::Sense::hover());
                let tile_fill = if palette.tidal_dark() {
                    Color32::BLACK
                } else {
                    palette.surface
                };
                ui.painter().rect(
                    tile,
                    CornerRadius::same(12),
                    tile_fill,
                    Stroke::new(1.0, widgets::setting_card_line(&palette)),
                    egui::StrokeKind::Inside,
                );
                theme::logo(ui, tile.center(), 38.0, palette.text);
                let check_label = if app.update_checking {
                    &checking
                } else {
                    &check_for_updates
                };
                let buttons_w = settings_button_width(ui, "Release notes")
                    + settings_button_width(ui, check_label)
                    + 36.0;
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - buttons_w).max(140.0));
                    ui.add_space(4.0);
                    theme::text(ui, "Version", theme::semibold(15.0), palette.text);
                    theme::text(
                        ui,
                        format!("Tidalfast {}", env!("CARGO_PKG_VERSION")),
                        theme::medium(13.0),
                        if palette.tidal_dark() {
                            Color32::from_rgb(175, 175, 182)
                        } else {
                            palette.secondary
                        },
                    );
                    ui.add_space(2.0);
                    theme::text(
                        ui,
                        not_affiliated.as_ref(),
                        theme::regular(12.5),
                        palette.secondary,
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if settings_icon_button(
                        ui,
                        &palette,
                        Some(Icon::Refresh),
                        false,
                        check_label,
                        false,
                    )
                    .clicked()
                        && !app.update_checking
                    {
                        app.actions.push(Action::CheckForUpdates);
                    }
                    if settings_button(ui, &palette, "Release notes").clicked() {
                        app.actions
                            .push(Action::ShowDialog(Dialog::WhatsNew { since: None }));
                    }
                });
            });
            ui.add_space(16.0);
            let y = ui.cursor().top();
            ui.painter().hline(
                ui.max_rect().x_range(),
                y,
                Stroke::new(1.0, widgets::setting_card_line(&palette)),
            );
            ui.add_space(15.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::Info),
                    false,
                    &keyboard_shortcuts,
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::ShowDialog(Dialog::Shortcuts));
                }
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::ExternalLink),
                    true,
                    &source_code,
                    false,
                )
                .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(env!("CARGO_PKG_REPOSITORY")));
                }
                if settings_icon_button(
                    ui,
                    &palette,
                    Some(Icon::ExternalLink),
                    true,
                    &licenses,
                    false,
                )
                .clicked()
                {
                    let repository = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
                        "{repository}/blob/main/LICENSE"
                    )));
                }
            });
        });
    }

    let updates = gettext(locale, "Updates");
    let update_checks = gettext(locale, "Automatic update checks");
    let download_updates = gettext(locale, "Download updates automatically");
    let update_channel = gettext(locale, "Update channel");
    let channel_labels = [
        pgettext(locale, "update channel", "Stable"),
        pgettext(locale, "update channel", "Beta"),
        pgettext(locale, "update channel", "Dev"),
    ];
    let updates_rows = [
        RowText::new(
            update_checks.clone(),
            gettext(
                locale,
                "Checks for a new version once a day. No personal data is sent.",
            ),
        ),
        RowText::new(
            download_updates.clone(),
            gettext(
                locale,
                "Downloads in the background. You choose when to restart.",
            ),
        ),
        RowText::new(
            update_channel.clone(),
            gettext(
                locale,
                "Stable gets tested releases. Beta and Dev get new features earlier and may be rougher.",
            ),
        ),
    ];
    if section_matches(needle, &updates, &updates_rows) {
        state.any_visible = true;
        section(ui, &palette, &updates, |ui| {
            // Inline live update status strip with direct CTA.
            if needle.is_empty() {
                draw_update_status_strip(app, ui, &palette, locale);
                ui.add_space(12.0);
                let y = ui.cursor().top();
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    y,
                    Stroke::new(1.0, widgets::setting_card_line(&palette)),
                );
                ui.add_space(10.0);
            }
            filtered_row(ui, &palette, needle, &updates, &updates_rows[0], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &update_checks,
                    &mut app.settings.check_for_updates,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
            filtered_row(ui, &palette, needle, &updates, &updates_rows[1], |ui| {
                if widgets::switch(
                    ui,
                    &palette,
                    &download_updates,
                    &mut app.settings.download_updates_automatically,
                )
                .changed()
                {
                    state.changed = true;
                }
            });
            let channels_width = channel_labels
                .iter()
                .map(|label| settings_button_width(ui, label))
                .sum::<f32>()
                + 6.0 * 2.0;
            filtered_row_sized(
                ui,
                &palette,
                needle,
                &updates,
                &updates_rows[2],
                channels_width,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // Laid right to left, so the last channel goes first.
                        for (channel, label) in crate::settings::UpdateChannel::ALL
                            .iter()
                            .zip(&channel_labels)
                            .rev()
                        {
                            let active = app.settings.update_channel == *channel;
                            if settings_icon_button(ui, &palette, None, false, label, active)
                                .clicked()
                                && !active
                            {
                                app.actions.push(Action::SetUpdateChannel(*channel));
                            }
                        }
                    });
                },
            );
        });
    }

    let built_with = "Tidalfast is built using the following:";
    let license_rows = [RowText::new(built_with, ABOUT_CREDITS.join(" "))];
    if section_matches(needle, built_with, &license_rows) {
        state.any_visible = true;
        section_heading(ui, &palette, built_with);
        outlined_card(ui, &palette, 40.0, |ui| {
            let mono_color = if palette.tidal_dark() {
                Color32::from_rgb(160, 160, 168)
            } else {
                palette.secondary
            };
            egui::ScrollArea::vertical()
                .id_salt("about-licenses-scroll")
                .max_height(300.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for credit in ABOUT_CREDITS {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(*credit)
                                    .font(egui::FontId::monospace(12.0))
                                    .color(palette.text),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(ABOUT_LICENSES)
                                .font(egui::FontId::monospace(11.5))
                                .color(mono_color),
                        )
                        .wrap(),
                    );
                });
        });
    }
}

fn format_checked_ago(instant: std::time::Instant) -> String {
    let secs = instant.elapsed().as_secs();
    if secs < 60 {
        "Checked just now".to_owned()
    } else if secs < 3600 {
        format!("Checked {}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("Checked {}h ago", secs / 3600)
    } else {
        format!("Checked {}d ago", secs / 86_400)
    }
}

fn draw_update_status_strip(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
) {
    use crate::updates::DownloadState;

    let green = if palette.dark {
        Color32::from_rgb(104, 185, 132)
    } else {
        Color32::from_rgb(35, 122, 75)
    };
    let status_accent = super::release_notes::ui_accent(palette);
    let mut cancel_download = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if app.update_checking {
            theme::spinner(ui, 15.0, status_accent);
            theme::text(
                ui,
                gettext(locale, "Checking…"),
                theme::medium(13.5),
                palette.text,
            );
            return;
        }

        if !crate::updates::SELF_UPDATE_ENABLED {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
            theme::paint_icon(ui, Icon::Info, rect, 15.0, palette.secondary);
            theme::text(
                ui,
                crate::updates::NO_UPDATE_CHANNEL,
                theme::regular(13.0),
                palette.secondary,
            );
            return;
        }

        if let Some(Err(reason)) = &app.update_support {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
            theme::paint_icon(ui, Icon::Info, rect, 15.0, palette.secondary);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(reason)
                        .font(theme::regular(13.0))
                        .color(palette.secondary),
                )
                .wrap()
                .selectable(false),
            );
            return;
        }

        match &app.update_download {
            DownloadState::Downloading { received, total } => {
                theme::spinner(ui, 15.0, status_accent);
                let mut label = if *total > 0 {
                    let pct = ((*received as f64 / *total as f64) * 100.0).clamp(0.0, 100.0);
                    format!("Downloading update ({pct:.0}%)")
                } else {
                    gettext(locale, "Downloading update…").into_owned()
                };
                if let Some(live) = &app.update_progress
                    && live.speed_bps >= 1024.0
                {
                    let speed = if live.speed_bps >= 1_000_000.0 {
                        format!("{:.1} MB/s", live.speed_bps / 1_000_000.0)
                    } else {
                        format!("{:.0} KB/s", live.speed_bps / 1_000.0)
                    };
                    label.push_str(&format!(" · {speed}"));
                }
                theme::text(ui, label, theme::medium(13.5), palette.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if settings_button(ui, palette, &gettext(locale, "Cancel")).clicked() {
                        cancel_download = true;
                    }
                    if settings_button(ui, palette, "Details").clicked() {
                        app.actions.push(Action::ShowUpdate);
                    }
                });
            }
            DownloadState::Ready(prepared) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                theme::paint_icon(ui, Icon::CircleCheck, rect, 16.0, green);
                theme::text(
                    ui,
                    format!("Update ready (v{})", prepared.version()),
                    theme::semibold(13.5),
                    palette.text,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if settings_icon_button(
                        ui,
                        palette,
                        Some(Icon::Refresh),
                        false,
                        &gettext(locale, "Restart to update"),
                        true,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::InstallUpdate);
                    }
                });
            }
            DownloadState::Installing => {
                theme::spinner(ui, 15.0, status_accent);
                theme::text(
                    ui,
                    gettext(locale, "Preparing to restart…"),
                    theme::medium(13.5),
                    palette.text,
                );
            }
            DownloadState::Failed(_) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                theme::paint_icon(ui, Icon::CircleAlert, rect, 16.0, palette.danger);
                theme::text(
                    ui,
                    "Update download failed",
                    theme::medium(13.5),
                    palette.danger,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if settings_icon_button(
                        ui,
                        palette,
                        Some(Icon::Download),
                        false,
                        &gettext(locale, "Retry download"),
                        true,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::DownloadUpdate);
                    }
                    if settings_button(ui, palette, "Details").clicked() {
                        app.actions.push(Action::ShowUpdate);
                    }
                });
            }
            DownloadState::Idle => {
                if let Some(release) = &app.update {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    theme::paint_icon(ui, Icon::Download, rect, 16.0, status_accent);
                    let status = if app.is_update_skipped(&release.version) {
                        format!("v{} available (skipped)", release.version)
                    } else {
                        format!("v{} available", release.version)
                    };
                    theme::text(ui, status, theme::semibold(13.5), palette.text);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if settings_icon_button(
                            ui,
                            palette,
                            Some(Icon::Download),
                            false,
                            &gettext(locale, "Update now"),
                            true,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::ShowUpdate);
                        }
                    });
                } else if app.update_last_error.is_some() {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    theme::paint_icon(ui, Icon::CircleAlert, rect, 16.0, palette.danger);
                    theme::text(
                        ui,
                        "Couldn't reach the update server",
                        theme::regular(13.0),
                        palette.danger,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if settings_icon_button(
                            ui,
                            palette,
                            Some(Icon::Refresh),
                            false,
                            &gettext(locale, "Check for updates"),
                            false,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::CheckForUpdates);
                        }
                    });
                } else {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    theme::paint_icon(ui, Icon::CircleCheck, rect, 15.0, green);
                    let mut text = "Up to date".to_owned();
                    if let Some(checked_at) = app.last_update_checked_at {
                        text.push_str(&format!(" · {}", format_checked_ago(checked_at)));
                    }
                    theme::text(ui, text, theme::regular(13.0), palette.secondary);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if settings_icon_button(
                            ui,
                            palette,
                            Some(Icon::Refresh),
                            false,
                            &gettext(locale, "Check for updates"),
                            false,
                        )
                        .clicked()
                        {
                            app.actions.push(Action::CheckForUpdates);
                        }
                    });
                }
            }
        }
    });

    if cancel_download {
        app.cancel_update_download();
    }
}

/// One of TIDAL's radio choices (used for Video quality): a radio dot, the
/// name 14/20 w600 and its format 12/18 w500 under it. Returns whether it
/// was clicked.
fn quality_choice(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    detail: &str,
    selected: bool,
    (test, level): (Option<&'static str>, &'static str),
) -> bool {
    widgets::setting_row_separator(ui, palette);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), egui::Sense::click());
    let circle = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Vec2::splat(20.0),
    );
    let mut words = [None; 2];
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect.expand2(Vec2::new(widgets::SETTING_CARD_MARGIN_X - 4.0, 12.0)),
                12.0,
                palette.surface.gamma_multiply(0.6),
            );
        }
        paint_radio_dot(painter, palette, circle.center(), selected, level);
        let x = rect.left() + 36.0;
        words[0] = Some(painter.text(
            egui::pos2(x, rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            label,
            theme::semibold(14.0),
            palette.text,
        ));
        words[1] = Some(painter.text(
            egui::pos2(x, rect.top() + 25.0),
            egui::Align2::LEFT_TOP,
            detail,
            theme::medium(12.0),
            if palette.tidal_dark() {
                Color32::from_rgb(175, 175, 182)
            } else {
                palette.secondary
            },
        ));
    }
    if super::plugin_dom::on() {
        let [title, description] = words.map(|r| r.and_then(super::plugin_dom::rect));
        let (label, detail) = (label.to_string(), detail.to_string());
        let circle = super::plugin_dom::rect(circle);
        note(|s| {
            s.row(test);
            s.control(SettingsControlKind::Radio(selected, level), circle);
            if let Some(row) = s.open() {
                row.title = Some((label, title));
                row.description = Some((detail, description));
            }
        });
        widgets::end_setting_row_note(ui, rect.top());
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label)
    });
    theme::focus_ring(ui, &response);
    response.clicked()
}

/// The interface language: System first, then each language by its own name,
/// so a reader can find theirs whatever language the app is showing.
fn language_picker(app: &mut App, ui: &mut egui::Ui) {
    let locale = app.locale;
    let system = pgettext(locale, "language", "System");
    let current = app.settings.language;
    let selected = match current {
        LanguageChoice::System => system.clone(),
        LanguageChoice::Locale(chosen) => chosen.native_name().into(),
    };
    widgets::tidal_combo_style(ui, &app.palette);
    let response = egui::ComboBox::from_id_salt("interface_language")
        .icon(widgets::combo_chevron)
        .selected_text(selected.as_ref())
        .width(200.0_f32.min(ui.available_width()))
        // As many languages as a menu holds before it scrolls, not five.
        .height(1000.0)
        .show_ui(ui, |ui| {
            let choices = std::iter::once((LanguageChoice::System, system.clone())).chain(
                crate::i18n::LOCALES
                    .iter()
                    .map(|&each| (LanguageChoice::Locale(each), each.native_name().into())),
            );
            for (choice, label) in choices {
                if ui
                    .selectable_label(current == choice, label.as_ref())
                    .clicked()
                    && current != choice
                {
                    app.actions.push(Action::SetLanguage(choice));
                }
            }
        });
    note_select(&response.response);
    let name = gettext(locale, "Language");
    response.response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), name.as_ref());
        info.current_text_value = Some(selected.to_string());
        info
    });
}

/// Credits under the version on the About page. Cisco's licence for the
/// OpenH264 binary the app fetches for animated covers asks for this exact
/// notice wherever the codec is used.
const ABOUT_CREDITS: &[&str] = &[
    "Based on Spotifast by Carmine Paolino (MIT)",
    "OpenH264 Video Codec provided by Cisco Systems, Inc.",
];

/// Third-party open-source attribution displayed in About's scrollable
/// license box, matching TIDAL 2.49.0's About layout.
const ABOUT_LICENSES: &str = "\
egui / eframe - MIT OR Apache-2.0
Copyright (c) Emil Ernerfeldt

Symphonia - MPL-2.0
Copyright (c) The Project Symphonia Developers

reqwest / tokio - MIT OR Apache-2.0
Copyright (c) Sean McArthur & Tokio Contributors

serde / serde_json - MIT OR Apache-2.0
Copyright (c) Erick Tryzelaar & David Tolnay

Lucide Icons - ISC License
Copyright (c) Lucide Contributors

Hanken Grotesk - SIL Open Font License 1.1
Copyright (c) Hanken Design Co.

TidaLuna compatibility layer - MIT";

#[cfg(test)]
mod tests {
    use super::{
        ABOUT_CREDITS, RowText, crossfade_label, parse_crossfade, row_matches, section_matches,
    };

    #[test]
    fn about_page_carries_the_cisco_openh264_notice() {
        assert!(
            ABOUT_CREDITS.contains(&"OpenH264 Video Codec provided by Cisco Systems, Inc."),
            "Cisco's OpenH264 licence requires this notice in the app's About page"
        );
        assert!(
            ABOUT_CREDITS
                .iter()
                .any(|line| line.contains("Carmine Paolino"))
        );
    }

    #[test]
    fn crossfade_zero_reads_off() {
        assert_eq!(crossfade_label(0.0, "Off"), "Off");
        assert_eq!(crossfade_label(0.5, "Off"), "0.5 s");
        assert_eq!(parse_crossfade("off", "Off"), Some(0.0));
        assert_eq!(parse_crossfade("1.5 s", "Off"), Some(1.5));
    }

    #[test]
    fn empty_filter_matches_everything() {
        assert!(row_matches(
            "",
            "Normalize volume",
            "Keep loud tracks level"
        ));
        assert!(section_matches(
            "",
            "Playback on this computer",
            &[RowText::new("Status", "TIDAL")]
        ));
    }

    #[test]
    fn row_matches_title_or_description_case_insensitively() {
        assert!(row_matches(
            "volume",
            "Normalize volume",
            "Keep loud tracks level"
        ));
        assert!(row_matches(
            "VOLUME",
            "Normalize volume",
            "Keep loud tracks level"
        ));
        assert!(row_matches(
            "quiet",
            "Normalize volume",
            "Keep loud and quiet tracks level"
        ));
        assert!(!row_matches(
            "theme",
            "Normalize volume",
            "Keep loud tracks level"
        ));
    }

    #[test]
    fn section_matches_title_or_any_row() {
        let rows = [
            RowText::new("Normalize volume", "Keep loud and quiet tracks level"),
            RowText::new("Autoplay", "Keep playing similar songs"),
        ];
        assert!(section_matches(
            "playback",
            "Playback on this computer",
            &rows
        ));
        assert!(section_matches(
            "autoplay",
            "Playback on this computer",
            &rows
        ));
        assert!(section_matches("quiet", "Playback on this computer", &rows));
        assert!(!section_matches(
            "theme",
            "Playback on this computer",
            &rows
        ));
    }

    #[test]
    fn the_slider_fill_stops_under_its_handle() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Palette::dark();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, &palette);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let mut style = (**ui.style()).clone();
            super::slider_rail_style(&mut style, &palette);
            // egui paints the accent fill this far past the handle's centre,
            // and the handle's radius is at least this for a slider of the
            // settings' height.
            let overshoot = f32::from(style.visuals.widgets.inactive.corner_radius.nw);
            let handle = style.spacing.interact_size.y / 2.5;
            assert!(overshoot < handle, "{overshoot} >= {handle}");

            super::slider_value_style(&mut style, &palette);
            assert_eq!(
                style.visuals.widgets.inactive.corner_radius,
                egui::CornerRadius::same(14)
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_setting_slider_draws_its_rail_and_value_box() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Palette::dark();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, &palette);
        let mut value = 42u32;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let response =
                super::setting_slider(ui, &palette, &mut value, 2..=300, |s| s, |v| v.suffix(" s"));
            // The rail and the box sit side by side, so together they are
            // wider than the rail alone.
            assert!(response.rect.width() > ui.spacing().slider_width);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn settings_249_helpers_render_cleanly_in_dark_and_light() {
        for palette in [
            crate::theme::Palette::dark(),
            crate::theme::Palette::light(),
        ] {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            crate::theme::apply(&ctx, &palette);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let tex = super::quality_glow_texture(ui.ctx());
                assert_eq!(tex.size(), [64, 24]);
                let btn = super::settings_button(ui, &palette, "Edit profile");
                assert!(btn.rect.height() >= 32.0);
                super::outlined_card(ui, &palette, 16.0, |ui| {
                    let row = super::clickable_row(
                        ui,
                        &palette,
                        "Blocked",
                        "View and edit your blocked content.",
                        Some("View"),
                        crate::theme::Icon::ChevronRight,
                    );
                    assert!(row.rect.height() >= 40.0);
                });
            });
            output.textures_delta.clear();
        }
    }
}
