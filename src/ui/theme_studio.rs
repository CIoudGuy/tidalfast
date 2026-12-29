//! Native Theme Customizer ("Theme Studio"): right-side slide-over drawer for
//! live-editing dark/light variants, palette colors with WCAG contrast badges
//! and accent harmonies, solid/gradient/starfield/wallpaper backgrounds,
//! region-targeted frosted glass, chrome layout, corners, borders, scrollbars,
//! Now Playing, and typography.

#[path = "theme_studio_code.rs"]
mod code;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{
    Align, Button, Color32, CornerRadius, Frame, Id, Key, Layout, Margin, Modifiers, Order, Pos2,
    Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use crate::app::App;
use crate::model::Action;
use crate::native_theme::resolve::contrast_ratio;
use crate::native_theme::schema::{format_hex_color, parse_hex_color};
use crate::native_theme::{
    BackgroundLayer, BackgroundSpec, BorderStyle as Bs, CompatBadge, CornerStyle as Cs,
    FontStyle as Fs, MAX_BG_LAYERS, MAX_BLUR_PX, NativeTheme, NativeThemeStore, PlayerBarStyle,
    RegionGlassSpec, RegionKind, SCHEMA_VERSION, ScrollbarSpec, SidebarStyle, ThemeMode,
    ThemeVariant, WallpaperSource, presets,
};
use crate::theme::{self, Icon, Palette};
use crate::ui::widgets;

/// Temp data key storing the pass number when Theme Studio was open, so global
/// `keys::handle` yields `Escape` without double-dismissing panels behind it.
pub const STUDIO_OPEN_PASS_KEY: &str = "tidalfast-theme-studio-open-pass";

const DRAFT_ID: &str = "user:theme-studio-draft";
const UNDO_CAP: usize = 50;
const DRAG_IDLE_MS: u64 = 350;
const MAX_EDITOR_STOPS: usize = 5;
const QUICK_ANGLES: [f32; 8] = [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0];

const DOCK: &[(bool, &str)] = &[(false, "Docked"), (true, "Floating")];
const BGS: &[(u8, &str)] = &[(0, "Solid"), (1, "Gradient"), (2, "Wallpaper")];
const GRAD_TYPES: &[(bool, &str)] = &[(false, "Linear"), (true, "Radial")];
const VARIANT_SIDE: &[(bool, &str)] = &[(true, "Dark"), (false, "Light")];
const FONTS: &[(Fs, &str)] = &[
    (Fs::Default, "Default"),
    (Fs::Monospace, "Mono"),
    (Fs::System, "System"),
    (Fs::Custom, "Custom"),
];
const SCROLLBARS: &[(u8, &str)] = &[(0, "Default"), (1, "Thin"), (2, "Hidden")];
const ON_OFF: &[(bool, &str)] = &[(false, "Off"), (true, "On")];
const NOW_PLAYING_MODES: &[(bool, &str)] = &[(false, "Album blur"), (true, "Theme")];
const TABS: &[(StudioTab, &str)] = &[
    (StudioTab::Colors, "Colors"),
    (StudioTab::Background, "Background"),
    (StudioTab::Layout, "Layout"),
    (StudioTab::Code, "Code"),
];
const GLASS_PRESETS: &[(GlassPreset, &str)] = &[
    (GlassPreset::Off, "Off"),
    (GlassPreset::Subtle, "Subtle"),
    (GlassPreset::Frosted, "Frosted"),
    (GlassPreset::Heavy, "Heavy"),
];
const GLASS_TARGETS: &[(GlassTarget, &str)] = &[
    (GlassTarget::AllChrome, "All Chrome"),
    (GlassTarget::Sidebar, "Sidebar"),
    (GlassTarget::PlayerBar, "Player Bar"),
    (GlassTarget::Topbar, "Topbar"),
    (GlassTarget::Queue, "Queue"),
    (GlassTarget::Menus, "Menus"),
    (GlassTarget::Cards, "Cards"),
];

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum StudioTab {
    #[default]
    Colors,
    Background,
    Layout,
    Code,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum GlassTarget {
    #[default]
    AllChrome,
    Sidebar,
    PlayerBar,
    Topbar,
    Queue,
    Menus,
    Cards,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GlassPreset {
    Off,
    Subtle,
    Frosted,
    Heavy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    Window,
    Panel,
    Surface,
    Accent,
    Text,
    Border,
    Secondary,
    Dim,
    Overlay,
    PlayingMax,
    PlayingLossless,
    ScrollbarThumb,
    GradStop(usize),
    WallpaperTint,
}

impl Slot {
    fn label(self) -> String {
        match self {
            Self::Window => "Window".into(),
            Self::Panel => "Panel".into(),
            Self::Surface => "Surface".into(),
            Self::Accent => "Accent".into(),
            Self::Text => "Text".into(),
            Self::Border => "Border".into(),
            Self::Secondary => "Secondary".into(),
            Self::Dim => "Dim".into(),
            Self::Overlay => "Overlay".into(),
            Self::PlayingMax => "Max quality".into(),
            Self::PlayingLossless => "Lossless".into(),
            Self::ScrollbarThumb => "Scrollbar".into(),
            Self::GradStop(i) => format!("Stop {}", i + 1),
            Self::WallpaperTint => "Wallpaper tint".into(),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct EditOutcome {
    changed: bool,
    continuous: bool,
}

impl EditOutcome {
    fn merge(&mut self, other: Self) {
        if other.changed {
            self.changed = true;
            if other.continuous {
                self.continuous = true;
            }
        }
    }

    fn discrete(&mut self) {
        self.changed = true;
    }

    fn continuous_change(&mut self) {
        self.changed = true;
        self.continuous = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DrawerCmd {
    None,
    Close,
    Save,
    SaveAndClose,
    DiscardAndClose,
    Reset,
    ImportFile,
    Export,
    CopyJson,
    PickWallpaper,
    Duplicate,
    Undo,
    Redo,
}

#[derive(Default)]
pub struct ThemeStudioState {
    open: bool,
    draft: Option<NativeTheme>,
    initial: Option<NativeTheme>,
    edit_dark: bool,
    edit_dark_synced: bool,
    tab: StudioTab,
    more_colors_open: bool,
    glass_target: GlassTarget,
    swatch: Option<Slot>,
    hex_buf: String,
    hex_slot: Option<Slot>,
    hex_copied_until: Option<Instant>,
    wallpaper_url_buf: String,
    wallpaper_url_err: bool,
    wallpaper_url_synced_variant: Option<bool>,
    wallpaper_rx: Option<Receiver<Option<PathBuf>>>,
    confirm_close: bool,
    code: code::CodeEditorState,
    undo: Vec<NativeTheme>,
    redo: Vec<NativeTheme>,
    drag_base: Option<NativeTheme>,
    drag_last_edit: Option<Instant>,
    stashed_bg: [Option<BackgroundSpec>; 2],
    stashed_wallpaper: [Option<BackgroundSpec>; 2],
    fresh_variant: [bool; 2],
    revision: u64,
}

impl ThemeStudioState {
    pub fn open(&mut self, mut theme: NativeTheme) {
        let is_def = theme.id.is_empty() || theme.id == presets::DEFAULT_ID;
        if is_def || theme.builtin || theme.id.starts_with("builtin:") {
            let empty = theme.name.trim().is_empty() || theme.name == "Default";
            theme.name = if is_def || empty {
                "Custom Theme".into()
            } else {
                format!("{} Custom", theme.name)
            };
            theme.id = DRAFT_ID.into();
            theme.builtin = false;
            theme.compat = CompatBadge::Native;
        }
        theme.schema = theme.schema.max(SCHEMA_VERSION);
        let has_dark = theme.dark.is_some();
        let has_light = theme.light.is_some();
        let (edit_dark, edit_dark_synced) = match theme.mode {
            ThemeMode::Light => (false, true),
            ThemeMode::Dark => (true, true),
            ThemeMode::Adaptive => match (has_dark, has_light) {
                (true, false) => (true, true),
                (false, true) => (false, true),
                _ => (true, false),
            },
        };
        let fresh_variant = [!has_light, !has_dark];
        let next_rev = self.revision.wrapping_add(1).max(1);
        *self = Self {
            open: true,
            initial: Some(theme.clone()),
            draft: Some(theme),
            edit_dark,
            edit_dark_synced,
            fresh_variant,
            revision: next_rev,
            ..Self::default()
        };
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_dirty(&self) -> bool {
        self.open && self.initial.as_ref() != self.draft.as_ref()
    }

    pub fn editing_id(&self) -> Option<&str> {
        self.open
            .then(|| self.draft.as_ref().map(|d| d.id.as_str()))
            .flatten()
    }

    /// Returns the dark/light polarity to preview while Theme Studio is open,
    /// falling back to `system_dark` when closed or before an adaptive theme
    /// has adopted the active appearance.
    pub fn preview_dark(&self, system_dark: bool) -> bool {
        if !self.open || !self.edit_dark_synced {
            return system_dark;
        }
        self.edit_dark
    }

    pub fn close(&mut self) {
        if self.open {
            let revision = self.revision.wrapping_add(1).max(1);
            *self = Self {
                revision,
                ..Self::default()
            };
        }
    }

    pub fn preview_theme(&self) -> Option<&NativeTheme> {
        self.open.then_some(self.draft.as_ref()).flatten()
    }

    pub fn preview_revision(&self) -> u64 {
        self.revision
    }

    #[cfg(feature = "demo")]
    pub fn select_tab_name(&mut self, name: &str) {
        self.tab = match name.to_ascii_lowercase().as_str() {
            "background" => StudioTab::Background,
            "layout" => StudioTab::Layout,
            "code" => StudioTab::Code,
            _ => StudioTab::Colors,
        };
    }

    fn can_undo(&self) -> bool {
        !self.undo.is_empty()
            || self
                .drag_base
                .as_ref()
                .is_some_and(|base| Some(base) != self.draft.as_ref())
    }

    fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn push_undo_capped(&mut self, snapshot: NativeTheme) {
        if self.undo.last() == Some(&snapshot) {
            return;
        }
        if self.undo.len() >= UNDO_CAP {
            self.undo.remove(0);
        }
        self.undo.push(snapshot);
    }

    fn push_redo_capped(&mut self, snapshot: NativeTheme) {
        if self.redo.last() == Some(&snapshot) {
            return;
        }
        if self.redo.len() >= UNDO_CAP {
            self.redo.remove(0);
        }
        self.redo.push(snapshot);
    }

    fn flush_drag(&mut self) {
        if let Some(base) = self.drag_base.take() {
            self.drag_last_edit = None;
            if Some(&base) != self.draft.as_ref() {
                self.push_undo_capped(base);
            }
        }
    }

    fn flush_drag_if_idle(&mut self, pointer_down: bool, pointer_released: bool, now: Instant) {
        if self.drag_base.is_none() {
            return;
        }
        let idle = self.drag_last_edit.is_some_and(|t| {
            now.saturating_duration_since(t) >= Duration::from_millis(DRAG_IDLE_MS)
        });
        if pointer_released || (!pointer_down && idle) {
            self.flush_drag();
        }
    }

    fn record_edit(&mut self, before: NativeTheme, continuous: bool, now: Instant) {
        if Some(&before) == self.draft.as_ref() {
            return;
        }
        if continuous {
            if self.drag_base.is_none() {
                self.drag_base = Some(before);
                self.redo.clear();
            }
            self.drag_last_edit = Some(now);
        } else {
            if let Some(base) = self.drag_base.take() {
                self.drag_last_edit = None;
                if base != before {
                    self.push_undo_capped(base);
                }
            }
            self.push_undo_capped(before);
            self.redo.clear();
        }
        self.fresh_variant[usize::from(self.edit_dark)] = false;
        self.bump_revision();
    }

    fn undo(&mut self) -> bool {
        let Some(cur) = self.draft.clone() else {
            return false;
        };
        if let Some(base) = self.drag_base.take() {
            self.drag_last_edit = None;
            if base != cur {
                self.push_redo_capped(cur);
                self.draft = Some(base);
                self.hex_slot = None;
                self.wallpaper_url_synced_variant = None;
                self.bump_revision();
                return true;
            }
        }
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.push_redo_capped(cur);
        self.draft = Some(prev);
        self.hex_slot = None;
        self.wallpaper_url_synced_variant = None;
        self.bump_revision();
        true
    }

    fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.drag_base = None;
        self.drag_last_edit = None;
        if let Some(cur) = self.draft.replace(next) {
            self.push_undo_capped(cur);
        }
        self.hex_slot = None;
        self.wallpaper_url_synced_variant = None;
        self.bump_revision();
        true
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    fn poll_wallpaper(&mut self, ctx: &egui::Context) -> bool {
        let Some(rx) = &self.wallpaper_rx else {
            return false;
        };
        let path = match rx.try_recv() {
            Ok(p) => p,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(120));
                return false;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        self.wallpaper_rx = None;
        let (Some(path), Some(before)) = (path, self.draft.clone()) else {
            return false;
        };
        let Some(draft) = self.draft.as_mut() else {
            return false;
        };
        let v = variant_for_edit_mut(draft, self.edit_dark);
        if let BackgroundSpec::Layered { layers, .. } = &mut v.background
            && let Some(BackgroundLayer::Wallpaper { source, .. }) = layers
                .iter_mut()
                .find(|l| matches!(l, BackgroundLayer::Wallpaper { .. }))
        {
            *source = WallpaperSource::File(path);
        } else {
            let (dim, tint, blur_px) = match &v.background {
                BackgroundSpec::Wallpaper {
                    dim, tint, blur_px, ..
                } => (*dim, *tint, *blur_px),
                _ => (0.35, None, 0.0),
            };
            v.background = BackgroundSpec::Wallpaper {
                source: WallpaperSource::File(path),
                dim,
                tint,
                blur_px,
            };
        }
        self.wallpaper_url_buf.clear();
        self.wallpaper_url_err = false;
        self.record_edit(before, false, Instant::now());
        true
    }

    fn pick_wallpaper(&mut self, ctx: &egui::Context) {
        if self.wallpaper_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        if std::thread::Builder::new()
            .name("theme-wallpaper-pick".into())
            .spawn(move || {
                let f = rfd::FileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file();
                let _ = tx.send(f);
                wake.request_repaint();
            })
            .is_ok()
        {
            self.wallpaper_rx = Some(rx);
        }
    }
}

/// Reserves the right-side column beside the main page while Theme Studio is
/// open so every page lays out cleanly beside the editor and remains 100%
/// interactive.
pub fn reserve_right_room(ctx: &egui::Context, ui: &mut Ui) {
    let w = drawer_width(ctx.content_rect().width());
    egui::Panel::right("tidalfast-theme-studio-slot")
        .resizable(false)
        .exact_size(w)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |_| {});
}

pub fn draw(ctx: &egui::Context, app: &mut App) {
    if !app.theme_studio.is_open() {
        return;
    }

    let now = Instant::now();
    let pass_nr = ctx.cumulative_pass_nr();
    let higher_modal_open = app.dialog.is_some()
        || app.has_pending_plugin_install()
        || app.plugins.pending_program().is_some()
        || app.plugins.pending_permission().is_some()
        || app.plugins.pending_message_box().is_some();
    let popup_open = egui::Popup::is_any_open(ctx);
    let text_blurred = super::keys::escape_blurred_text_edit(ctx);
    let text_focused = ctx.text_edit_focused() || ctx.egui_wants_keyboard_input();

    let can_escape = !higher_modal_open && !popup_open && !text_blurred && !text_focused;
    if can_escape && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if app.theme_studio.swatch.is_some() {
            app.theme_studio.swatch = None;
            app.theme_studio.hex_slot = None;
        } else if app.theme_studio.confirm_close {
            app.theme_studio.confirm_close = false;
        } else if app.theme_studio.is_dirty() {
            app.theme_studio.confirm_close = true;
        } else {
            app.theme_studio.close();
            ctx.data_mut(|d| d.remove::<u64>(Id::new(STUDIO_OPEN_PASS_KEY)));
        }
        ctx.request_repaint();
        return;
    }

    // Undo / Redo keyboard shortcuts while Theme Studio is open and not typing.
    if !higher_modal_open && !text_focused {
        let redo_shift =
            ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z));
        let redo_y = !redo_shift && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Y));
        let undo_z =
            !redo_shift && !redo_y && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
        if ((redo_shift || redo_y) && app.theme_studio.redo())
            || (undo_z && app.theme_studio.undo())
        {
            ctx.request_repaint();
        }
    }

    ctx.data_mut(|d| d.insert_temp(Id::new(STUDIO_OPEN_PASS_KEY), pass_nr));

    let (pointer_down, pointer_released) =
        ctx.input(|i| (i.pointer.primary_down(), i.pointer.primary_released()));
    app.theme_studio
        .flush_drag_if_idle(pointer_down, pointer_released, now);

    let p = app.palette;
    let bg = p.panel;
    if !app.theme_studio.edit_dark_synced {
        app.theme_studio.edit_dark = p.dark;
        app.theme_studio.edit_dark_synced = true;
    }

    let wallpaper_changed = app.theme_studio.poll_wallpaper(ctx);
    let Some(mut draft) = app.theme_studio.draft.take() else {
        return;
    };
    let before_frame = draft.clone();

    let scr = ctx.content_rect();
    let titlebar_h = super::titlebar::height(ctx);
    let player_h = super::player_bar::reserved_height(ctx);
    let floating_bar = super::player_bar::page_runs_under(ctx);
    let rect = drawer_rect(scr, titlebar_h, player_h, floating_bar);

    let mut cmd = DrawerCmd::None;
    let mut outcome = EditOutcome::default();

    let can_undo = app.theme_studio.can_undo();
    let can_redo = app.theme_studio.can_redo();
    let is_new_draft = draft.id == DRAFT_ID;
    let dirty_from_initial = app.theme_studio.initial.as_ref() != Some(&draft);
    if !dirty_from_initial {
        app.theme_studio.confirm_close = false;
    }
    let picking = app.theme_studio.wallpaper_rx.is_some();
    let cur_revision = app.theme_studio.revision;

    let mut edit_dark = app.theme_studio.edit_dark;
    let mut tab = app.theme_studio.tab;
    let mut more_colors_open = app.theme_studio.more_colors_open;
    let mut glass_target = app.theme_studio.glass_target;
    let mut swatch = app.theme_studio.swatch;
    let mut hex_buf = std::mem::take(&mut app.theme_studio.hex_buf);
    let mut hex_slot = app.theme_studio.hex_slot;
    let mut hex_copied_until = app.theme_studio.hex_copied_until;
    let mut wp_url_buf = std::mem::take(&mut app.theme_studio.wallpaper_url_buf);
    let mut wp_url_err = app.theme_studio.wallpaper_url_err;
    let mut wp_url_synced_variant = app.theme_studio.wallpaper_url_synced_variant;
    let mut confirm_close = app.theme_studio.confirm_close;
    let mut code_state = std::mem::take(&mut app.theme_studio.code);
    let mut stashed_bg = app.theme_studio.stashed_bg.clone();
    let mut stashed_wp = app.theme_studio.stashed_wallpaper.clone();
    let mut fresh_variant = app.theme_studio.fresh_variant;
    let mut edit_dark_changed = false;

    egui::Area::new(Id::new("tidalfast-theme-studio-drawer"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            ui.set_clip_rect(rect);
            let native = crate::native_theme::active();
            let mut native_painted_border = false;
            if let Some(nt) = native.as_deref() {
                let reg = nt.region(RegionKind::Queue);
                if reg.has_glass() || reg.has_fill {
                    crate::native_theme::paint::paint_region_bg(
                        ui,
                        rect,
                        CornerRadius::ZERO,
                        RegionKind::Queue,
                        nt,
                    );
                    native_painted_border = nt.border.is_some();
                } else {
                    ui.painter().rect_filled(rect, 0.0, bg);
                }
            } else {
                ui.painter().rect_filled(rect, 0.0, bg);
            }
            if !native_painted_border {
                let border_stroke = native
                    .as_deref()
                    .and_then(crate::native_theme::paint::region_stroke)
                    .unwrap_or_else(|| Stroke::new(1.0, p.hairline()));
                ui.painter()
                    .line_segment([rect.left_top(), rect.left_bottom()], border_stroke);
                if rect.top() > scr.top() {
                    ui.painter()
                        .line_segment([rect.left_top(), rect.right_top()], border_stroke);
                }
                if rect.bottom() < scr.bottom() {
                    ui.painter()
                        .line_segment([rect.left_bottom(), rect.right_bottom()], border_stroke);
                }
            }
            let _ = ui.interact(rect, Id::new("ts-block"), Sense::click_and_drag());

            let pad_x = 16.0;
            let inner_w = (rect.width() - pad_x * 2.0).max(220.0);
            let footer_h = if confirm_close && dirty_from_initial {
                122.0
            } else {
                56.0
            };
            let footer_top = (rect.bottom() - footer_h).max(rect.top() + 140.0);

            let top_region = Rect::from_min_max(rect.min, pos2(rect.right(), footer_top));
            let mut header_bottom = rect.top() + 150.0;

            ui.scope_builder(UiBuilder::new().max_rect(top_region), |ui| {
                Frame::new()
                    .inner_margin(Margin {
                        left: pad_x as i8,
                        right: pad_x as i8,
                        top: 12,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 8.0;

                        // Header: Customize + [Undo | Redo] + Close
                        ui.horizontal(|ui| {
                            theme::text(ui, "Customize", theme::semibold(17.0), p.text);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if theme::icon_button(
                                    ui,
                                    Icon::X,
                                    17.0,
                                    p.secondary,
                                    p.text,
                                    "Close",
                                )
                                .clicked()
                                {
                                    cmd = DrawerCmd::Close;
                                }
                                let redo_tip = if cfg!(target_os = "macos") {
                                    "Redo (Cmd+Shift+Z)"
                                } else {
                                    "Redo (Ctrl+Shift+Z)"
                                };
                                if history_icon_button(ui, &p, false, can_redo, redo_tip).clicked()
                                {
                                    cmd = DrawerCmd::Redo;
                                }
                                let undo_tip = if cfg!(target_os = "macos") {
                                    "Undo (Cmd+Z)"
                                } else {
                                    "Undo (Ctrl+Z)"
                                };
                                if history_icon_button(ui, &p, true, can_undo, undo_tip).clicked() {
                                    cmd = DrawerCmd::Undo;
                                }
                            });
                        });

                        // Editable theme name pill
                        let name_frame = Frame::new()
                            .fill(p.surface)
                            .stroke(Stroke::new(1.0, p.hairline()))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 5));
                        name_frame.show(ui, |ui| {
                            let ed = egui::TextEdit::singleline(&mut draft.name)
                                .hint_text("Theme name")
                                .font(theme::medium(13.0))
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width());
                            if ui.add(ed).changed() {
                                outcome.continuous_change();
                            }
                        });

                        // Unified Editing row: Editing: [Dark | Light] + Auto toggle + Copy companion
                        let (row_changed, switched_side) = draw_variant_bar(
                            ui,
                            &p,
                            &mut draft,
                            &mut edit_dark,
                            &mut fresh_variant,
                            &mut swatch,
                            &mut hex_slot,
                        );
                        if row_changed {
                            outcome.discrete();
                        }
                        if switched_side {
                            edit_dark_changed = true;
                            wp_url_synced_variant = None;
                        }

                        // 3-tab segmented bar (pure tonal pills, zero underlines)
                        if pill_segmented(ui, "studio-tabs", &p, TABS, &mut tab) {
                            swatch = None;
                            hex_slot = None;
                        }
                    });
                header_bottom = ui.cursor().top();
                ui.painter().line_segment(
                    [
                        pos2(rect.left(), header_bottom),
                        pos2(rect.right(), header_bottom),
                    ],
                    Stroke::new(1.0, p.hairline()),
                );
            });

            // Scrollable tab body strictly bounded between header_bottom and footer_top
            let body_rect = Rect::from_min_max(
                pos2(rect.left(), (header_bottom + 1.0).min(footer_top)),
                pos2(rect.right(), footer_top),
            );
            let scroll_h = body_rect.height().max(40.0);
            let scroll_content_w = (inner_w - 8.0).max(200.0);
            ui.scope_builder(UiBuilder::new().max_rect(body_rect), |ui| {
                ui.set_clip_rect(body_rect);
                egui::ScrollArea::vertical()
                    .id_salt(("theme-studio-body", tab as u8))
                    .min_scrolled_height(scroll_h)
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin {
                                left: pad_x as i8,
                                right: (pad_x as i8 - 4).max(8),
                                top: 12,
                                bottom: 14,
                            })
                            .show(ui, |ui| {
                                ui.set_width(scroll_content_w);
                                ui.spacing_mut().item_spacing.y = 10.0;
                                let base_pal = if edit_dark {
                                    Palette::dark()
                                } else {
                                    Palette::light()
                                };
                                match tab {
                                    StudioTab::Colors => {
                                        let v = variant_for_edit_mut(&mut draft, edit_dark);
                                        let res = draw_colors_tab(
                                            ui,
                                            &p,
                                            &base_pal,
                                            v,
                                            edit_dark,
                                            &mut more_colors_open,
                                            &mut swatch,
                                            &mut hex_buf,
                                            &mut hex_slot,
                                            &mut hex_copied_until,
                                            now,
                                        );
                                        outcome.merge(res);
                                    }
                                    StudioTab::Background => {
                                        let v = variant_for_edit_mut(&mut draft, edit_dark);
                                        let idx = usize::from(edit_dark);
                                        if wp_url_synced_variant != Some(edit_dark) {
                                            wp_url_buf = current_wallpaper_url(&v.background)
                                                .unwrap_or_default();
                                            wp_url_err = false;
                                            wp_url_synced_variant = Some(edit_dark);
                                        }
                                        let res = draw_background_tab(
                                            ui,
                                            &p,
                                            &base_pal,
                                            v,
                                            &mut stashed_bg[idx],
                                            &mut stashed_wp[idx],
                                            &mut swatch,
                                            &mut hex_buf,
                                            &mut hex_slot,
                                            &mut hex_copied_until,
                                            &mut wp_url_buf,
                                            &mut wp_url_err,
                                            picking,
                                            now,
                                            &mut cmd,
                                        );
                                        outcome.merge(res);
                                    }
                                    StudioTab::Layout => {
                                        let v = variant_for_edit_mut(&mut draft, edit_dark);
                                        let res = draw_layout_tab(
                                            ui,
                                            &p,
                                            &base_pal,
                                            v,
                                            &mut glass_target,
                                            &mut swatch,
                                            &mut hex_buf,
                                            &mut hex_slot,
                                            &mut hex_copied_until,
                                            now,
                                        );
                                        outcome.merge(res);
                                    }
                                    StudioTab::Code => {
                                        let (code_changed, code_act) = code::draw_code_tab(
                                            ui,
                                            &p,
                                            &mut draft,
                                            &mut edit_dark,
                                            cur_revision,
                                            &mut code_state,
                                        );
                                        if code_changed {
                                            outcome.discrete();
                                            wp_url_synced_variant = None;
                                        }
                                        match code_act {
                                            code::CodeAction::None => {}
                                            code::CodeAction::CopyJson => cmd = DrawerCmd::CopyJson,
                                            code::CodeAction::ImportFile => {
                                                cmd = DrawerCmd::ImportFile
                                            }
                                            code::CodeAction::ExportFile => cmd = DrawerCmd::Export,
                                        }
                                    }
                                }
                            });
                    });
            });

            // Bottom-docked sticky footer (+ optional unsaved-changes guard bar)
            let footer_rect =
                Rect::from_min_max(pos2(rect.left(), footer_top), rect.right_bottom());
            ui.scope_builder(UiBuilder::new().max_rect(footer_rect), |ui| {
                ui.set_clip_rect(footer_rect);
                ui.painter().line_segment(
                    [footer_rect.left_top(), footer_rect.right_top()],
                    Stroke::new(1.0, p.hairline()),
                );
                Frame::new()
                    .inner_margin(Margin {
                        left: pad_x as i8,
                        right: pad_x as i8,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        if confirm_close && dirty_from_initial {
                            draw_unsaved_close_bar(ui, &p, &mut confirm_close, &mut cmd);
                            ui.add_space(8.0);
                        }
                        draw_sticky_footer(ui, &p, dirty_from_initial, is_new_draft, &mut cmd);
                    });
            });
        });

    app.theme_studio.edit_dark = edit_dark;
    app.theme_studio.tab = tab;
    app.theme_studio.more_colors_open = more_colors_open;
    app.theme_studio.glass_target = glass_target;
    app.theme_studio.swatch = swatch;
    app.theme_studio.hex_buf = hex_buf;
    app.theme_studio.hex_slot = hex_slot;
    app.theme_studio.hex_copied_until = hex_copied_until;
    app.theme_studio.wallpaper_url_buf = wp_url_buf;
    app.theme_studio.wallpaper_url_err = wp_url_err;
    app.theme_studio.wallpaper_url_synced_variant = wp_url_synced_variant;
    app.theme_studio.confirm_close = confirm_close;
    app.theme_studio.code = code_state;
    app.theme_studio.stashed_bg = stashed_bg;
    app.theme_studio.stashed_wallpaper = stashed_wp;
    app.theme_studio.fresh_variant = fresh_variant;
    app.theme_studio.draft = Some(draft);

    if outcome.changed {
        app.theme_studio.confirm_close = false;
        app.theme_studio
            .record_edit(before_frame, outcome.continuous, now);
    } else if edit_dark_changed {
        app.theme_studio.bump_revision();
    }

    match cmd {
        DrawerCmd::PickWallpaper => app.theme_studio.pick_wallpaper(ctx),
        DrawerCmd::ImportFile => {
            app.actions.push(Action::ImportNativeThemeFile);
            ctx.request_repaint();
            return;
        }
        DrawerCmd::Close => {
            if app.theme_studio.is_dirty() {
                app.theme_studio.confirm_close = true;
            } else {
                app.theme_studio.close();
                ctx.data_mut(|d| d.remove::<u64>(Id::new(STUDIO_OPEN_PASS_KEY)));
            }
            ctx.request_repaint();
            return;
        }
        DrawerCmd::DiscardAndClose => {
            app.theme_studio.close();
            ctx.data_mut(|d| d.remove::<u64>(Id::new(STUDIO_OPEN_PASS_KEY)));
            ctx.request_repaint();
            return;
        }
        DrawerCmd::Undo => {
            if app.theme_studio.undo() {
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::Redo => {
            if app.theme_studio.redo() {
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::Reset => {
            if let (Some(before), Some(initial)) = (
                app.theme_studio.draft.clone(),
                app.theme_studio.initial.clone(),
            ) && before != initial
            {
                app.theme_studio.draft = Some(initial);
                app.theme_studio.swatch = None;
                app.theme_studio.hex_slot = None;
                app.theme_studio.wallpaper_url_synced_variant = None;
                app.theme_studio.confirm_close = false;
                app.theme_studio.record_edit(before, false, now);
                app.toast("Changes reset (Ctrl+Z to undo)");
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::CopyJson => {
            if let Some(theme) = app.theme_studio.draft.as_ref()
                && let Ok(json) = serde_json::to_string_pretty(theme)
            {
                ctx.copy_text(json);
                app.toast("Theme JSON copied to clipboard");
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::Duplicate => {
            if let Some(mut copy) = app.theme_studio.draft.clone() {
                if !copy.name.ends_with(" Copy") {
                    copy.name = format!("{} Copy", copy.name.trim());
                }
                copy.id = DRAFT_ID.into();
                copy.builtin = false;
                assign_id(&mut copy, &app.native_themes);
                let id = copy.id.clone();
                app.theme_studio.flush_drag();
                app.theme_studio.initial = Some(copy.clone());
                app.theme_studio.draft = Some(copy.clone());
                app.theme_studio.confirm_close = false;
                app.theme_studio.undo.clear();
                app.theme_studio.redo.clear();
                app.actions.push(Action::SaveNativeTheme(Box::new(copy)));
                app.actions.push(Action::SetNativeTheme(Some(id)));
                app.theme_studio.bump_revision();
                app.toast("Saved as new theme");
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::Save | DrawerCmd::SaveAndClose | DrawerCmd::Export => {
            if let Some(mut theme) = app.theme_studio.draft.clone() {
                assign_id(&mut theme, &app.native_themes);
                let id = theme.id.clone();
                app.actions
                    .push(Action::SaveNativeTheme(Box::new(theme.clone())));
                app.actions.push(Action::SetNativeTheme(Some(id.clone())));
                if cmd == DrawerCmd::SaveAndClose {
                    app.theme_studio.close();
                    ctx.data_mut(|d| d.remove::<u64>(Id::new(STUDIO_OPEN_PASS_KEY)));
                } else {
                    app.theme_studio.flush_drag();
                    app.theme_studio.initial = Some(theme.clone());
                    app.theme_studio.draft = Some(theme);
                    app.theme_studio.confirm_close = false;
                    app.theme_studio.bump_revision();
                    if cmd == DrawerCmd::Export {
                        app.actions.push(Action::ExportNativeTheme(id));
                    }
                }
                ctx.request_repaint();
            }
            return;
        }
        DrawerCmd::None => {}
    }

    if outcome.changed || edit_dark_changed || wallpaper_changed {
        ctx.request_repaint();
    }
    if app.theme_studio.drag_base.is_some()
        || app
            .theme_studio
            .hex_copied_until
            .is_some_and(|until| now < until)
    {
        ctx.request_repaint_after(Duration::from_millis(120));
    }
}

fn draw_unsaved_close_bar(ui: &mut Ui, p: &Palette, confirm_close: &mut bool, cmd: &mut DrawerCmd) {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::text(ui, "Unsaved changes", theme::semibold(12.5), p.text);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let save_close = Button::new(
                    RichText::new("Save & close")
                        .font(theme::semibold(12.0))
                        .color(p.on_primary()),
                )
                .fill(p.primary_fill(false))
                .stroke(Stroke::NONE)
                .corner_radius(6.0)
                .min_size(vec2(96.0, 26.0));
                if ui
                    .add(save_close)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    *cmd = DrawerCmd::SaveAndClose;
                }

                let discard = Button::new(
                    RichText::new("Discard")
                        .font(theme::medium(12.0))
                        .color(p.danger),
                )
                .fill(p.panel.lerp_to_gamma(p.danger, 0.12))
                .stroke(Stroke::NONE)
                .corner_radius(6.0)
                .min_size(vec2(68.0, 26.0));
                if ui
                    .add(discard)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    *cmd = DrawerCmd::DiscardAndClose;
                }

                let cancel = Button::new(
                    RichText::new("Cancel")
                        .font(theme::medium(12.0))
                        .color(p.secondary),
                )
                .fill(p.surface_hover)
                .stroke(Stroke::NONE)
                .corner_radius(6.0)
                .min_size(vec2(62.0, 26.0));
                if ui
                    .add(cancel)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    *confirm_close = false;
                }
            });
        });
}

fn draw_sticky_footer(
    ui: &mut Ui,
    p: &Palette,
    dirty: bool,
    is_new_draft: bool,
    cmd: &mut DrawerCmd,
) {
    let total_w = ui.available_width();
    let more_w = 34.0;
    let reset_w = 76.0;
    let gap = 8.0;
    let save_w = (total_w - reset_w - more_w - gap * 2.0).max(96.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;

        let needs_save = dirty || is_new_draft;
        let save_label = if needs_save { "Save" } else { "Saved" };
        let (save_fill, save_ink) = if needs_save {
            (p.primary_fill(false), p.on_primary())
        } else {
            (p.surface, p.secondary)
        };
        let save_btn = Button::new(
            RichText::new(save_label)
                .font(theme::semibold(13.0))
                .color(save_ink),
        )
        .fill(save_fill)
        .stroke(Stroke::NONE)
        .corner_radius(8.0)
        .min_size(vec2(save_w, 34.0));
        if ui
            .add(save_btn)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *cmd = DrawerCmd::Save;
        }

        let reset_ink = if dirty { p.text } else { p.dim };
        let reset_btn = Button::new(
            RichText::new("Reset")
                .font(theme::medium(12.5))
                .color(reset_ink),
        )
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(8.0)
        .min_size(vec2(reset_w, 34.0));
        let reset_resp = ui
            .add_enabled(dirty, reset_btn)
            .on_hover_text("Reset edits to last saved state (Ctrl+Z to undo)");
        if reset_resp.clicked() {
            *cmd = DrawerCmd::Reset;
        }

        let (more_rect, more_resp) = ui.allocate_exact_size(vec2(more_w, 34.0), Sense::click());
        let more_fill = if more_resp.hovered() {
            p.surface_hover
        } else {
            p.surface
        };
        ui.painter().rect_filled(more_rect, 8.0, more_fill);
        ui.painter().rect_stroke(
            more_rect,
            8.0,
            Stroke::new(1.0, p.hairline()),
            StrokeKind::Inside,
        );
        theme::paint_icon(
            ui,
            Icon::Ellipsis,
            more_rect,
            16.0,
            if more_resp.hovered() {
                p.text
            } else {
                p.secondary
            },
        );
        more_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "More theme actions")
        });
        let more_resp = more_resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("More actions");
        widgets::menu_popup(&more_resp)
            .id(Id::new("theme-studio-more-menu"))
            .frame(widgets::menu_frame(p))
            .show(|ui| {
                ui.set_min_width(168.0);
                if widgets::menu_item(ui, p, Some(Icon::Copy), "Save as new") {
                    *cmd = DrawerCmd::Duplicate;
                    ui.close();
                }
                if widgets::menu_item(ui, p, Some(Icon::Upload), "Import CSS / JSON") {
                    *cmd = DrawerCmd::ImportFile;
                    ui.close();
                }
                if widgets::menu_item(ui, p, Some(Icon::Code), "Copy JSON") {
                    *cmd = DrawerCmd::CopyJson;
                    ui.close();
                }
                if widgets::menu_item(ui, p, Some(Icon::Download), "Export JSON") {
                    *cmd = DrawerCmd::Export;
                    ui.close();
                }
            });
    });
}

/// Draws the unified `Editing: [Dark | Light]` + `Auto` toggle + optional
/// `Copy to/from` companion variant helper. Returns `(draft_changed, edit_dark_changed)`.
fn draw_variant_bar(
    ui: &mut Ui,
    p: &Palette,
    draft: &mut NativeTheme,
    edit_dark: &mut bool,
    fresh_variant: &mut [bool; 2],
    swatch: &mut Option<Slot>,
    hex_slot: &mut Option<Slot>,
) -> (bool, bool) {
    let mut changed = false;
    let mut switched = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        theme::text(ui, "Editing", theme::medium(12.0), p.secondary);

        let prev_dark = *edit_dark;
        if compact_pair(ui, "edit-side", p, VARIANT_SIDE, edit_dark) {
            switched = *edit_dark != prev_dark;
            let _ = variant_for_edit_mut(draft, *edit_dark);
            if draft.mode != ThemeMode::Adaptive {
                draft.mode = if *edit_dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                changed = true;
            }
            *swatch = None;
            *hex_slot = None;
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let is_auto = draft.mode == ThemeMode::Adaptive;
            let auto_tip = if is_auto {
                "Adaptive mode: follows app Dark/Light appearance"
            } else if *edit_dark {
                "Locked to Dark mode. Click Auto to support both Dark and Light."
            } else {
                "Locked to Light mode. Click Auto to support both Dark and Light."
            };
            if toggle_chip(ui, p, "Auto", is_auto, auto_tip).clicked() {
                draft.mode = if is_auto {
                    if *edit_dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    }
                } else {
                    ThemeMode::Adaptive
                };
                changed = true;
            }
        });
    });

    // Companion copy helper: shown only when the other side is empty or the
    // current side is untouched default while the other side exists.
    let companion_missing = if *edit_dark {
        draft.light.is_none()
    } else {
        draft.dark.is_none()
    };
    let current_fresh = fresh_variant[usize::from(*edit_dark)];
    let companion_present = if *edit_dark {
        draft.light.is_some()
    } else {
        draft.dark.is_some()
    };

    if companion_missing {
        let lbl = if *edit_dark {
            "Copy Dark to Light"
        } else {
            "Copy Light to Dark"
        };
        if subtle_action_row(ui, p, lbl, "Clone current variant to companion side").clicked() {
            copy_variant_to_companion(draft, *edit_dark);
            *edit_dark = !*edit_dark;
            fresh_variant[usize::from(*edit_dark)] = false;
            *swatch = None;
            *hex_slot = None;
            switched = true;
            changed = true;
        }
    } else if current_fresh && companion_present {
        let lbl = if *edit_dark {
            "Copy from Light"
        } else {
            "Copy from Dark"
        };
        if subtle_action_row(ui, p, lbl, "Start this variant from the companion side").clicked() {
            copy_variant_from_companion(draft, *edit_dark);
            fresh_variant[usize::from(*edit_dark)] = false;
            *swatch = None;
            *hex_slot = None;
            changed = true;
        }
    }

    (changed, switched)
}

fn copy_variant_to_companion(draft: &mut NativeTheme, from_dark: bool) {
    let src = if from_dark {
        draft.dark.clone().unwrap_or_else(|| default_variant(true))
    } else {
        draft
            .light
            .clone()
            .unwrap_or_else(|| default_variant(false))
    };
    if from_dark {
        draft.light = Some(src);
    } else {
        draft.dark = Some(src);
    }
    draft.mode = ThemeMode::Adaptive;
}

fn copy_variant_from_companion(draft: &mut NativeTheme, to_dark: bool) {
    let src = if to_dark {
        draft.light.clone()
    } else {
        draft.dark.clone()
    };
    if let Some(v) = src {
        if to_dark {
            draft.dark = Some(v);
        } else {
            draft.light = Some(v);
        }
        draft.mode = ThemeMode::Adaptive;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_colors_tab(
    ui: &mut Ui,
    p: &Palette,
    base_pal: &Palette,
    v: &mut ThemeVariant,
    edit_dark: bool,
    more_open: &mut bool,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    now: Instant,
) -> EditOutcome {
    let mut out = EditOutcome::default();

    if code::draw_quick_palettes(ui, p, v, edit_dark) {
        *swatch = None;
        *hex_slot = None;
        out.discrete();
    }
    ui.add_space(2.0);

    let ps = v.palette;
    let win = ps.window.unwrap_or(base_pal.window);
    let panel = ps.panel.or(ps.sidebar).unwrap_or(base_pal.panel);
    let surface = ps.surface.unwrap_or(base_pal.surface);
    let accent = ps.accent.unwrap_or(base_pal.accent);
    let text = ps.text.unwrap_or(base_pal.text);
    let border_col = match v.border {
        Bs::Accent { color: Some(c), .. } => c,
        _ => ps.hairline.unwrap_or(base_pal.outline),
    };

    // Primary 2x3 spacious swatch cards
    let main_slots = [
        (Slot::Window, "Window", win),
        (Slot::Panel, "Panel", panel),
        (Slot::Surface, "Surface", surface),
        (Slot::Accent, "Accent", accent),
        (Slot::Text, "Text", text),
        (Slot::Border, "Border", border_col),
    ];
    swatch_card_grid(ui, p, &main_slots, swatch, hex_slot);

    // Inline picker if one of the primary slots is active
    if let Some(active) = *swatch
        && let Some(&(_, _, cur)) = main_slots.iter().find(|&&(s, _, _)| s == active)
        && let Some((col, cont)) = draw_inline_color_editor(
            ui,
            p,
            active,
            cur,
            swatch,
            hex_buf,
            hex_slot,
            hex_copied_until,
            now,
        )
    {
        apply_palette_slot(v, active, col);
        if cont {
            out.continuous_change();
        } else {
            out.discrete();
        }
    }

    // Accent Harmonies bar (4 derived + 4 curated calm accents)
    ui.add_space(2.0);
    theme::text(ui, "Accent harmonies", theme::medium(12.0), p.secondary);
    let cur_accent = v.palette.accent.unwrap_or(base_pal.accent);
    let harmonies = accent_harmonies(cur_accent, base_pal.dark);
    if let Some(picked) = draw_harmony_bar(ui, p, &harmonies, cur_accent) {
        v.palette.accent = Some(picked);
        if *swatch == Some(Slot::Accent) {
            *hex_buf = format_hex_color(picked);
        }
        out.discrete();
    }

    // Live WCAG contrast badges (Text vs Window, Accent vs Window)
    let eff_win = v.palette.window.unwrap_or(base_pal.window);
    let eff_text = v.palette.text.unwrap_or(base_pal.text);
    let eff_accent = v.palette.accent.unwrap_or(base_pal.accent);
    draw_wcag_strip(ui, p, eff_win, eff_text, eff_accent);

    // Collapsible More colors (Secondary, Dim, Overlay)
    ui.add_space(2.0);
    let chev = if *more_open {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    let more_resp = collapsible_header(ui, p, "More colors", chev, *more_open);
    if more_resp.clicked() {
        *more_open = !*more_open;
    }
    if *more_open {
        let sec = v.palette.secondary.unwrap_or(base_pal.secondary);
        let dim = v.palette.dim.unwrap_or(base_pal.dim);
        let ov = v.palette.overlay.unwrap_or(base_pal.overlay);
        let max_c = v.palette.playing_max.unwrap_or(theme::YELLOW);
        let los_c = v.palette.playing_lossless.unwrap_or(theme::TEAL);
        let extra_slots = [
            (Slot::Secondary, "Secondary", sec),
            (Slot::Dim, "Dim", dim),
            (Slot::Overlay, "Overlay", ov),
            (Slot::PlayingMax, "Max quality", max_c),
            (Slot::PlayingLossless, "Lossless", los_c),
        ];
        swatch_card_grid(ui, p, &extra_slots, swatch, hex_slot);
        if let Some(active) = *swatch
            && let Some(&(_, _, cur)) = extra_slots.iter().find(|&&(s, _, _)| s == active)
            && let Some((col, cont)) = draw_inline_color_editor(
                ui,
                p,
                active,
                cur,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                now,
            )
        {
            apply_palette_slot(v, active, col);
            if cont {
                out.continuous_change();
            } else {
                out.discrete();
            }
        }
    }

    out
}

fn apply_palette_slot(v: &mut ThemeVariant, slot: Slot, col: Color32) {
    match slot {
        Slot::Window => {
            v.palette.window = Some(col);
            if matches!(v.background, BackgroundSpec::Solid(_)) {
                v.background = BackgroundSpec::Solid(col);
            } else if let BackgroundSpec::Layered { base, .. } = &mut v.background {
                *base = col;
            }
        }
        Slot::Surface => {
            v.palette.surface = Some(col);
            v.palette.card = Some(col);
        }
        Slot::Accent => v.palette.accent = Some(col),
        Slot::Text => v.palette.text = Some(col),
        Slot::Panel => {
            v.palette.panel = Some(col);
            v.palette.sidebar = Some(col);
            v.palette.player_bar = Some(col);
            for reg in [
                &mut v.regions.sidebar,
                &mut v.regions.player_bar,
                &mut v.regions.topbar,
                &mut v.regions.queue,
            ] {
                if reg.blur_px > 0.0 || reg.opacity < 0.99 || reg.fill.is_some() {
                    reg.fill = Some(col);
                }
            }
        }
        Slot::Border => {
            v.palette.hairline = Some(col);
            if let Bs::Accent { color, .. } = &mut v.border {
                *color = Some(col);
            }
        }
        Slot::Secondary => v.palette.secondary = Some(col),
        Slot::Dim => v.palette.dim = Some(col),
        Slot::Overlay => v.palette.overlay = Some(col),
        Slot::PlayingMax => v.palette.playing_max = Some(col),
        Slot::PlayingLossless => v.palette.playing_lossless = Some(col),
        Slot::ScrollbarThumb => v.scrollbar.thumb = Some(col),
        Slot::GradStop(_) | Slot::WallpaperTint => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_background_tab(
    ui: &mut Ui,
    p: &Palette,
    base_pal: &Palette,
    v: &mut ThemeVariant,
    stashed_bg: &mut Option<BackgroundSpec>,
    stashed_wp: &mut Option<BackgroundSpec>,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    wp_url_buf: &mut String,
    wp_url_err: &mut bool,
    picking: bool,
    now: Instant,
    cmd: &mut DrawerCmd,
) -> EditOutcome {
    let mut out = EditOutcome::default();
    let win = v.palette.window.unwrap_or(base_pal.window);
    let acc = v.palette.accent.unwrap_or(base_pal.accent);

    let mut bg_mode = bg_kind(&v.background);
    if pill_segmented(ui, "bg-mode", p, BGS, &mut bg_mode) {
        switch_background_mode(v, bg_mode, win, acc, stashed_bg, stashed_wp);
        if matches!(swatch, Some(Slot::GradStop(_) | Slot::WallpaperTint)) {
            *swatch = None;
            *hex_slot = None;
        }
        *wp_url_buf = current_wallpaper_url(&v.background).unwrap_or_default();
        *wp_url_err = false;
        out.discrete();
    }

    match bg_mode {
        0 => {
            // Solid backdrop shortcut
            let cur_solid = match v.background {
                BackgroundSpec::Solid(c) if c.a() > 0 => c,
                _ => win,
            };
            let items = [(Slot::Window, "Backdrop", cur_solid)];
            swatch_card_grid(ui, p, &items, swatch, hex_slot);
            if *swatch == Some(Slot::Window)
                && let Some((col, cont)) = draw_inline_color_editor(
                    ui,
                    p,
                    Slot::Window,
                    cur_solid,
                    swatch,
                    hex_buf,
                    hex_slot,
                    hex_copied_until,
                    now,
                )
            {
                apply_palette_slot(v, Slot::Window, col);
                if cont {
                    out.continuous_change();
                } else {
                    out.discrete();
                }
            }
        }
        1 => {
            let res = draw_gradient_editor(
                ui,
                p,
                base_pal,
                v,
                win,
                acc,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                now,
            );
            out.merge(res);
        }
        _ => {
            let res = draw_wallpaper_editor(
                ui,
                p,
                v,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                wp_url_buf,
                wp_url_err,
                picking,
                now,
                cmd,
            );
            out.merge(res);
        }
    }

    // Now Playing background mode at bottom of Background tab
    ui.add_space(4.0);
    divider(ui, p);
    ui.add_space(2.0);
    theme::text(ui, "Now Playing", theme::semibold(12.5), p.text);
    if pill_segmented(
        ui,
        "np-mode",
        p,
        NOW_PLAYING_MODES,
        &mut v.override_now_playing_bg,
    ) {
        out.discrete();
    }

    out
}

fn switch_background_mode(
    v: &mut ThemeVariant,
    target_mode: u8,
    win: Color32,
    acc: Color32,
    stashed_bg: &mut Option<BackgroundSpec>,
    stashed_wp: &mut Option<BackgroundSpec>,
) {
    let cur_mode = bg_kind(&v.background);
    if cur_mode == target_mode {
        return;
    }
    if cur_mode == 1 {
        *stashed_bg = Some(v.background.clone());
    } else if cur_mode == 2 {
        *stashed_wp = Some(v.background.clone());
    }

    v.background = match target_mode {
        0 => BackgroundSpec::Solid(win),
        1 => stashed_bg
            .take()
            .unwrap_or_else(|| BackgroundSpec::LinearGradient {
                angle_deg: 135.0,
                stops: vec![(0.0, win), (1.0, win.lerp_to_gamma(acc, 0.35))],
                oklab: true,
            }),
        _ => stashed_wp
            .take()
            .unwrap_or_else(|| BackgroundSpec::Wallpaper {
                source: WallpaperSource::File(PathBuf::new()),
                dim: 0.35,
                tint: None,
                blur_px: 0.0,
            }),
    };
}

#[allow(clippy::too_many_arguments)]
fn draw_gradient_editor(
    ui: &mut Ui,
    p: &Palette,
    base_pal: &Palette,
    v: &mut ThemeVariant,
    win: Color32,
    acc: Color32,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    now: Instant,
) -> EditOutcome {
    let mut out = EditOutcome::default();

    let mut is_radial = is_radial_bg(&v.background);
    if pill_segmented(ui, "grad-shape", p, GRAD_TYPES, &mut is_radial) {
        switch_gradient_shape(&mut v.background, is_radial);
        out.discrete();
    }

    if let Some(grad) = primary_gradient_edit_mut(&mut v.background, win, acc) {
        match grad {
            GradEditMut::Linear {
                angle_deg,
                stops,
                oklab,
            } => {
                // Live gradient preview strip
                paint_gradient_strip(ui, p, stops);

                // Stops controls (up to 5 stops + Swap + OKLab)
                let stop_res = draw_gradient_stops(
                    ui,
                    p,
                    stops,
                    Some(oklab),
                    swatch,
                    hex_buf,
                    hex_slot,
                    hex_copied_until,
                    now,
                );
                out.merge(stop_res);

                // Quick angle chips (8 angles) + slim angle slider
                ui.add_space(2.0);
                theme::text(ui, "Angle", theme::medium(12.0), p.secondary);
                if draw_angle_chips(ui, p, angle_deg) {
                    out.discrete();
                }
                let lbl = format!("{:.0}\u{00B0}", *angle_deg);
                let s = slim_slider(ui, p, "Angle", &lbl, angle_deg, 0.0..=360.0, 135.0, false);
                out.merge(s);
            }
            GradEditMut::Radial {
                center,
                radius_x,
                radius_y,
                stops,
            } => {
                paint_gradient_strip(ui, p, stops);

                let stop_res = draw_gradient_stops(
                    ui,
                    p,
                    stops,
                    None,
                    swatch,
                    hex_buf,
                    hex_slot,
                    hex_copied_until,
                    now,
                );
                out.merge(stop_res);

                ui.add_space(2.0);
                let mut cx = (center[0] * 100.0).clamp(0.0, 100.0);
                let cx_lbl = format!("{cx:.0}%");
                let r1 = slim_slider(ui, p, "Center X", &cx_lbl, &mut cx, 0.0..=100.0, 50.0, true);
                if r1.changed {
                    center[0] = (cx / 100.0).clamp(0.0, 1.0);
                    out.merge(r1);
                }

                let mut cy = (center[1] * 100.0).clamp(0.0, 100.0);
                let cy_lbl = format!("{cy:.0}%");
                let r2 = slim_slider(ui, p, "Center Y", &cy_lbl, &mut cy, 0.0..=100.0, 35.0, true);
                if r2.changed {
                    center[1] = (cy / 100.0).clamp(0.0, 1.0);
                    out.merge(r2);
                }

                let mut rad = (*radius_x * 100.0).clamp(20.0, 160.0);
                let r_lbl = format!("{rad:.0}%");
                let r3 = slim_slider(ui, p, "Radius", &r_lbl, &mut rad, 20.0..=160.0, 90.0, true);
                if r3.changed {
                    let next = (rad / 100.0).clamp(0.2, 1.6);
                    if let Some(ry) = radius_y {
                        let ratio = if *radius_x > 0.05 {
                            (*ry / *radius_x).clamp(0.5, 2.0)
                        } else {
                            1.0
                        };
                        *ry = (next * ratio).clamp(0.2, 1.8);
                    }
                    *radius_x = next;
                    out.merge(r3);
                }
            }
        }
    }

    // Stars section (toggle + density & opacity sliders)
    ui.add_space(4.0);
    divider(ui, p);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        theme::text(ui, "Stars", theme::semibold(12.5), p.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut stars = has_stars(&v.background);
            if compact_pair(ui, "stars-toggle", p, ON_OFF, &mut stars) {
                set_stars(&mut v.background, stars, win, base_pal.dark);
                out.discrete();
            }
        });
    });

    if has_stars(&v.background) {
        let mut density = stars_density(&v.background) * 100.0;
        let d_lbl = format!("{density:.0}%");
        let r_d = slim_slider(
            ui,
            p,
            "Density",
            &d_lbl,
            &mut density,
            10.0..=100.0,
            60.0,
            true,
        );
        if r_d.changed {
            set_stars_density(&mut v.background, density / 100.0);
            out.merge(r_d);
        }

        let mut opacity = stars_opacity(&v.background) * 100.0;
        let o_lbl = format!("{opacity:.0}%");
        let r_o = slim_slider(
            ui,
            p,
            "Opacity",
            &o_lbl,
            &mut opacity,
            15.0..=100.0,
            75.0,
            true,
        );
        if r_o.changed {
            set_stars_opacity(&mut v.background, opacity / 100.0);
            out.merge(r_o);
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn draw_gradient_stops(
    ui: &mut Ui,
    p: &Palette,
    stops: &mut Vec<(f32, Color32)>,
    oklab_opt: Option<&mut bool>,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    now: Instant,
) -> EditOutcome {
    let mut out = EditOutcome::default();
    if stops.len() < 2 {
        stops.push((0.0, Color32::from_rgb(0x14, 0x14, 0x1A)));
        stops.push((1.0, Color32::from_rgb(0x28, 0x38, 0x58)));
    }

    ui.horizontal(|ui| {
        theme::text(
            ui,
            format!("Stops ({}/{MAX_EDITOR_STOPS})", stops.len()),
            theme::medium(12.0),
            p.secondary,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if stops.len() < MAX_EDITOR_STOPS
                && mini_pill_button(ui, p, "+ Stop", false)
                    .on_hover_text("Add gradient stop (up to 5)")
                    .clicked()
                && add_gradient_stop(stops)
            {
                out.discrete();
            }
            if mini_pill_button(ui, p, "Swap", false)
                .on_hover_text("Reverse gradient stops")
                .clicked()
            {
                swap_gradient_stops(stops);
                *hex_slot = None;
                out.discrete();
            }
            if let Some(oklab) = oklab_opt
                && toggle_chip(
                    ui,
                    p,
                    "OKLab",
                    *oklab,
                    "Perceptually smooth OKLab color interpolation",
                )
                .clicked()
            {
                *oklab = !*oklab;
                out.discrete();
            }
        });
    });

    let mut remove_idx = None;
    let stop_count = stops.len();
    for (i, stop) in stops.iter_mut().enumerate() {
        let (pos_val, col) = *stop;
        let slot = Slot::GradStop(i);
        let sel = *swatch == Some(slot);
        let default_pos = if stop_count <= 1 {
            0.0
        } else {
            i as f32 / (stop_count - 1) as f32
        };

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (chip_rect, chip_resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            ui.painter().rect_filled(chip_rect, 6.0, col);
            ui.painter().rect_stroke(
                chip_rect,
                6.0,
                Stroke::new(
                    if sel { 1.8 } else { 1.0 },
                    if sel { p.text } else { p.hairline() },
                ),
                StrokeKind::Inside,
            );
            if chip_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Edit stop {} ({})", i + 1, format_hex_color(col)))
                .clicked()
            {
                *swatch = (!sel).then_some(slot);
                *hex_slot = None;
            }

            let mut pct = (pos_val * 100.0).clamp(0.0, 100.0);
            let remove_w = if stop_count > 2 { 24.0 } else { 0.0 };
            let pct_w = 34.0;
            let track_w = (ui.available_width() - pct_w - remove_w - 12.0).max(60.0);
            let s_res = slim_slider_track(
                ui,
                p,
                Id::new(("grad-stop-pos", i)),
                track_w,
                &mut pct,
                0.0..=100.0,
                default_pos * 100.0,
            );
            if s_res.changed {
                stop.0 = (pct / 100.0).clamp(0.0, 1.0);
                out.merge(s_res);
            }

            ui.allocate_ui_with_layout(
                vec2(pct_w, 24.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    theme::text(
                        ui,
                        format!("{pct:.0}%"),
                        egui::FontId::monospace(11.0),
                        p.secondary,
                    );
                },
            );

            if stop_count > 2 {
                let (x_rect, x_resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                if x_resp.hovered() {
                    ui.painter().rect_filled(x_rect, 5.0, p.surface_hover);
                }
                theme::paint_icon(
                    ui,
                    Icon::X,
                    x_rect,
                    12.0,
                    if x_resp.hovered() { p.text } else { p.dim },
                );
                if x_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Remove stop")
                    .clicked()
                {
                    remove_idx = Some(i);
                }
            }
        });

        if sel
            && let Some((next_col, cont)) = draw_inline_color_editor(
                ui,
                p,
                slot,
                col,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                now,
            )
        {
            stop.1 = next_col;
            if cont {
                out.continuous_change();
            } else {
                out.discrete();
            }
        }
    }

    if let Some(rm) = remove_idx
        && stops.len() > 2
    {
        stops.remove(rm);
        if matches!(*swatch, Some(Slot::GradStop(_))) {
            *swatch = None;
            *hex_slot = None;
        }
        out.discrete();
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn draw_wallpaper_editor(
    ui: &mut Ui,
    p: &Palette,
    v: &mut ThemeVariant,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    wp_url_buf: &mut String,
    wp_url_err: &mut bool,
    picking: bool,
    now: Instant,
    cmd: &mut DrawerCmd,
) -> EditOutcome {
    let mut out = EditOutcome::default();

    let wp = match &mut v.background {
        BackgroundSpec::Wallpaper {
            source,
            dim,
            tint,
            blur_px,
        } => Some((source, Some(dim), None, Some(tint), blur_px)),
        BackgroundSpec::Layered { layers, .. } => layers.iter_mut().find_map(|l| match l {
            BackgroundLayer::Wallpaper {
                source,
                opacity,
                blur_px,
            } => Some((source, None, Some(opacity), None, blur_px)),
            _ => None,
        }),
        _ => None,
    };

    let Some((source, dim_opt, op_opt, tint_opt, blur_px)) = wp else {
        return out;
    };

    // Local image file picker + Clear
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let lbl = if picking {
            "Choosing..."
        } else {
            "Choose image"
        };
        let b = Button::new(RichText::new(lbl).font(theme::medium(12.5)).color(p.text))
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.hairline()))
            .corner_radius(8.0)
            .min_size(vec2(114.0, 30.0));
        if ui.add_enabled(!picking, b).clicked() {
            *cmd = DrawerCmd::PickWallpaper;
        }
        let has_source = !matches!(source, WallpaperSource::File(fp) if fp.as_os_str().is_empty());
        if has_source {
            let clear_btn = Button::new(
                RichText::new("Clear")
                    .font(theme::medium(12.5))
                    .color(p.secondary),
            )
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.hairline()))
            .corner_radius(8.0)
            .min_size(vec2(60.0, 30.0));
            if ui.add(clear_btn).clicked() {
                *source = WallpaperSource::File(PathBuf::new());
                wp_url_buf.clear();
                *wp_url_err = false;
                out.discrete();
            }
        }
    });

    if let WallpaperSource::File(fp) = source
        && let Some(n) = fp.file_name()
    {
        let name = n.to_string_lossy();
        theme::text(ui, name.as_ref(), theme::regular(11.5), p.secondary);
    }

    // HTTPS URL input
    theme::text(ui, "Image URL", theme::medium(12.0), p.secondary);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let apply_w = 58.0;
        let field_w = (ui.available_width() - apply_w - 6.0).max(120.0);
        let mut submit = false;
        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(
                1.0,
                if *wp_url_err { p.danger } else { p.hairline() },
            ))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                let ed = egui::TextEdit::singleline(wp_url_buf)
                    .hint_text("https://example.com/wallpaper.jpg")
                    .font(theme::regular(12.0))
                    .frame(Frame::NONE)
                    .desired_width((field_w - 18.0).max(80.0));
                let r = ui.add(ed);
                if r.changed() {
                    *wp_url_err = false;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                }
            });
        let apply_btn = Button::new(
            RichText::new("Apply")
                .font(theme::medium(12.0))
                .color(p.text),
        )
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(7.0)
        .min_size(vec2(apply_w, 28.0));
        if ui.add(apply_btn).clicked() {
            submit = true;
        }
        if submit {
            let trimmed = wp_url_buf.trim().to_string();
            if trimmed.is_empty() {
                *source = WallpaperSource::File(PathBuf::new());
                *wp_url_err = false;
                out.discrete();
            } else {
                let cand = WallpaperSource::Url(trimmed);
                if cand.is_safe() {
                    *source = cand;
                    *wp_url_err = false;
                    out.discrete();
                } else {
                    *wp_url_err = true;
                }
            }
        }
    });
    if *wp_url_err {
        theme::text(
            ui,
            "Enter a valid https:// image URL",
            theme::regular(11.5),
            p.danger,
        );
    }

    // Tint swatch (available on BackgroundSpec::Wallpaper)
    if let Some(tint) = tint_opt {
        let preview_tint = tint.unwrap_or(Color32::from_rgb(0x18, 0x1A, 0x24));
        ui.horizontal(|ui| {
            theme::text(ui, "Tint overlay", theme::medium(12.0), p.secondary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tint.is_some() && mini_pill_button(ui, p, "Clear", false).clicked() {
                    *tint = None;
                    if *swatch == Some(Slot::WallpaperTint) {
                        *swatch = None;
                        *hex_slot = None;
                    }
                    out.discrete();
                }
            });
        });
        let label = if tint.is_some() { "Tint" } else { "Tint (off)" };
        let items = [(Slot::WallpaperTint, label, preview_tint)];
        swatch_card_grid(ui, p, &items, swatch, hex_slot);
        if *swatch == Some(Slot::WallpaperTint)
            && let Some((col, cont)) = draw_inline_color_editor(
                ui,
                p,
                Slot::WallpaperTint,
                preview_tint,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                now,
            )
        {
            *tint = Some(col);
            if cont {
                out.continuous_change();
            } else {
                out.discrete();
            }
        }
    }

    // Dim + Blur slim sliders
    if let Some(dim) = dim_opt {
        let mut dp = (*dim * 100.0).clamp(0.0, 90.0);
        let lbl = format!("{dp:.0}%");
        let r = slim_slider(ui, p, "Dim", &lbl, &mut dp, 0.0..=90.0, 35.0, true);
        if r.changed {
            *dim = (dp / 100.0).clamp(0.0, 0.9);
            out.merge(r);
        }
    } else if let Some(opacity) = op_opt {
        let mut dp = ((1.0 - *opacity) * 100.0).clamp(0.0, 90.0);
        let lbl = format!("{dp:.0}%");
        let r = slim_slider(ui, p, "Dim", &lbl, &mut dp, 0.0..=90.0, 35.0, true);
        if r.changed {
            *opacity = (1.0 - dp / 100.0).clamp(0.1, 1.0);
            out.merge(r);
        }
    }

    let mut bp = blur_px.clamp(0.0, MAX_BLUR_PX);
    let blbl = format!("{bp:.0} px");
    let r_b = slim_slider(ui, p, "Blur", &blbl, &mut bp, 0.0..=MAX_BLUR_PX, 0.0, true);
    if r_b.changed {
        *blur_px = bp;
        out.merge(r_b);
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn draw_layout_tab(
    ui: &mut Ui,
    p: &Palette,
    base_pal: &Palette,
    v: &mut ThemeVariant,
    glass_target: &mut GlassTarget,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    now: Instant,
) -> EditOutcome {
    let mut out = EditOutcome::default();

    // Region-targeted Glass section
    theme::text(ui, "Glass", theme::semibold(13.0), p.text);
    draw_glass_target_selector(ui, p, glass_target);

    let (cur_blur, cur_op) = read_glass_target(v, *glass_target);
    let cur_preset = detect_glass_preset(cur_blur, cur_op);
    if let Some(picked) = draw_glass_presets(ui, p, cur_preset) {
        apply_glass_preset(v, base_pal, *glass_target, picked);
        out.discrete();
    }

    let mut blur = cur_blur.clamp(0.0, MAX_BLUR_PX);
    let b_lbl = format!("{blur:.0} px");
    let r_b = slim_slider(
        ui,
        p,
        "Blur",
        &b_lbl,
        &mut blur,
        0.0..=MAX_BLUR_PX,
        0.0,
        true,
    );
    if r_b.changed {
        apply_glass_blur(v, base_pal, *glass_target, blur);
        out.merge(r_b);
    }

    let mut op = (cur_op.clamp(0.25, 1.0)) * 100.0;
    let o_lbl = format!("{op:.0}%");
    let r_o = slim_slider(
        ui,
        p,
        "Opacity",
        &o_lbl,
        &mut op,
        25.0..=100.0,
        if cur_blur > 0.25 { 72.0 } else { 100.0 },
        true,
    );
    if r_o.changed {
        apply_glass_opacity(v, base_pal, *glass_target, (op / 100.0).clamp(0.25, 1.0));
        out.merge(r_o);
    }

    ui.add_space(2.0);
    divider(ui, p);
    ui.add_space(2.0);

    // Floating / Docked layout
    theme::text(ui, "Chrome", theme::semibold(13.0), p.text);
    theme::text(ui, "Player bar", theme::medium(12.0), p.secondary);
    let mut bf = matches!(v.player_bar, PlayerBarStyle::Floating { .. });
    if pill_segmented(ui, "bar-style", p, DOCK, &mut bf) {
        v.player_bar = if bf {
            PlayerBarStyle::Floating {
                margin_x: 16.0,
                margin_bottom: 12.0,
                radius: 16,
                shadow: true,
            }
        } else {
            PlayerBarStyle::Docked
        };
        out.discrete();
    }
    if let PlayerBarStyle::Floating {
        margin_x,
        margin_bottom,
        radius,
        shadow,
    } = &mut v.player_bar
    {
        let mx_lbl = format!("{:.0} px", *margin_x);
        out.merge(slim_slider(
            ui,
            p,
            "Side margin",
            &mx_lbl,
            margin_x,
            4.0..=24.0,
            16.0,
            true,
        ));
        let mb_lbl = format!("{:.0} px", *margin_bottom);
        out.merge(slim_slider(
            ui,
            p,
            "Bottom gap",
            &mb_lbl,
            margin_bottom,
            4.0..=18.0,
            12.0,
            true,
        ));
        let mut rad = f32::from(*radius);
        let r_lbl = format!("{rad:.0} px");
        let rr = slim_slider(ui, p, "Radius", &r_lbl, &mut rad, 0.0..=24.0, 16.0, true);
        if rr.changed {
            *radius = rad.round().clamp(0.0, 24.0) as u8;
            out.merge(rr);
        }
        ui.horizontal(|ui| {
            theme::text(ui, "Shadow", theme::medium(12.0), p.secondary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_pair(ui, "bar-shadow", p, ON_OFF, shadow) {
                    out.discrete();
                }
            });
        });
    }

    theme::text(ui, "Sidebar", theme::medium(12.0), p.secondary);
    let mut sf = matches!(v.sidebar, SidebarStyle::Floating { .. });
    if pill_segmented(ui, "side-style", p, DOCK, &mut sf) {
        v.sidebar = if sf {
            SidebarStyle::Floating {
                margin: 10.0,
                radius: 14,
                shadow: true,
            }
        } else {
            SidebarStyle::Docked
        };
        out.discrete();
    }
    if let SidebarStyle::Floating {
        margin,
        radius,
        shadow,
    } = &mut v.sidebar
    {
        let m_lbl = format!("{:.0} px", *margin);
        out.merge(slim_slider(
            ui,
            p,
            "Margin",
            &m_lbl,
            margin,
            4.0..=16.0,
            10.0,
            true,
        ));
        let mut rad = f32::from(*radius);
        let r_lbl = format!("{rad:.0} px");
        let rr = slim_slider(ui, p, "Radius", &r_lbl, &mut rad, 0.0..=24.0, 14.0, true);
        if rr.changed {
            *radius = rad.round().clamp(0.0, 24.0) as u8;
            out.merge(rr);
        }
        ui.horizontal(|ui| {
            theme::text(ui, "Shadow", theme::medium(12.0), p.secondary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_pair(ui, "side-shadow", p, ON_OFF, shadow) {
                    out.discrete();
                }
            });
        });
    }

    theme::text(ui, "Corners", theme::semibold(13.0), p.text);
    let cn = [
        (Cs::Sharp, "Sharp"),
        (Cs::Subtle, "Subtle"),
        (Cs::Default, "Default"),
        (Cs::Rounded, "Rounded"),
    ];
    if pill_segmented(ui, "corners", p, &cn, &mut v.corners) {
        out.discrete();
    }

    theme::text(ui, "Borders", theme::semibold(13.0), p.text);
    let mut b_idx = match v.border {
        Bs::None => 0u8,
        Bs::Subtle => 1,
        Bs::Crisp => 2,
        Bs::Accent { .. } => 3,
    };
    let bd = [(0, "Off"), (1, "Subtle"), (2, "Crisp"), (3, "Accent")];
    if pill_segmented(ui, "borders", p, &bd, &mut b_idx) {
        v.border = match b_idx {
            0 => Bs::None,
            1 => Bs::Subtle,
            2 => Bs::Crisp,
            _ => Bs::Accent {
                width: 1.0,
                color: None,
            },
        };
        out.discrete();
    }
    if let Bs::Accent { width, .. } = &mut v.border {
        let w_lbl = format!("{:.1} px", *width);
        out.merge(slim_slider(
            ui,
            p,
            "Width",
            &w_lbl,
            width,
            0.5..=2.0,
            1.0,
            true,
        ));
    }

    theme::text(ui, "Scrollbar", theme::semibold(13.0), p.text);
    let mut sb_mode = match v.scrollbar.width {
        Some(w) if w <= 0.1 => 2u8,
        Some(w) if w <= 6.0 => 1,
        _ => 0,
    };
    if pill_segmented(ui, "scrollbar", p, SCROLLBARS, &mut sb_mode) {
        let prev_thumb = v.scrollbar.thumb;
        let prev_always = v.scrollbar.always_visible;
        v.scrollbar = match sb_mode {
            1 => ScrollbarSpec {
                width: Some(5.0),
                radius: Some(3),
                thumb: prev_thumb,
                always_visible: prev_always,
                ..ScrollbarSpec::default()
            },
            2 => ScrollbarSpec {
                width: Some(0.0),
                ..ScrollbarSpec::default()
            },
            _ => ScrollbarSpec {
                thumb: prev_thumb,
                always_visible: prev_always,
                ..ScrollbarSpec::default()
            },
        };
        out.discrete();
    }
    if sb_mode != 2 {
        ui.horizontal(|ui| {
            theme::text(ui, "Always visible", theme::medium(12.0), p.secondary);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_pair(ui, "sb-always", p, ON_OFF, &mut v.scrollbar.always_visible) {
                    out.discrete();
                }
            });
        });
        let thumb_col = v
            .scrollbar
            .thumb
            .unwrap_or_else(|| p.text.gamma_multiply(0.35));
        let thumb_label = if v.scrollbar.thumb.is_some() {
            "Thumb"
        } else {
            "Thumb (auto)"
        };
        let items = [(Slot::ScrollbarThumb, thumb_label, thumb_col)];
        swatch_card_grid(ui, p, &items, swatch, hex_slot);
        if *swatch == Some(Slot::ScrollbarThumb)
            && let Some((col, cont)) = draw_inline_color_editor(
                ui,
                p,
                Slot::ScrollbarThumb,
                thumb_col,
                swatch,
                hex_buf,
                hex_slot,
                hex_copied_until,
                now,
            )
        {
            v.scrollbar.thumb = Some(col);
            if cont {
                out.continuous_change();
            } else {
                out.discrete();
            }
        }
    }

    theme::text(ui, "Font", theme::semibold(13.0), p.text);
    if pill_segmented(ui, "font-style", p, FONTS, &mut v.font) {
        if v.font != Fs::Custom {
            v.font_family = None;
        }
        out.discrete();
    }
    if v.font == Fs::Custom {
        let mut fam = v.font_family.clone().unwrap_or_default();
        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.hairline()))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                let ed = egui::TextEdit::singleline(&mut fam)
                    .hint_text("Local font name (e.g. Inter, Segoe UI)")
                    .font(theme::regular(12.0))
                    .frame(Frame::NONE)
                    .desired_width(ui.available_width());
                if ui.add(ed).changed() {
                    v.font_family = if fam.trim().is_empty() {
                        None
                    } else {
                        Some(fam.clone())
                    };
                    out.continuous_change();
                }
            });
        if let Some(name) = v.font_family.as_deref().filter(|s| !s.trim().is_empty()) {
            let cache_id = Id::new("ts-font-local-check");
            let found = match ui.ctx().data(|d| d.get_temp::<(String, bool)>(cache_id)) {
                Some((cached, hit)) if cached == name => hit,
                _ => {
                    let hit = crate::native_theme::schema::find_local_font_file(name).is_some();
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(cache_id, (name.to_owned(), hit)));
                    hit
                }
            };
            let (msg, col) = if found {
                ("Installed on this PC", p.secondary)
            } else {
                ("Not found locally (will use default font)", p.dim)
            };
            theme::text(ui, msg, theme::regular(11.0), col);
        }
    }

    out
}

// ----------------------------------------------------------------- Glass helpers

fn read_glass_target(v: &ThemeVariant, target: GlassTarget) -> (f32, f32) {
    match target {
        GlassTarget::AllChrome => (
            v.regions.sidebar.blur_px.max(v.regions.player_bar.blur_px),
            v.regions.sidebar.opacity.min(v.regions.player_bar.opacity),
        ),
        GlassTarget::Sidebar => (v.regions.sidebar.blur_px, v.regions.sidebar.opacity),
        GlassTarget::PlayerBar => (v.regions.player_bar.blur_px, v.regions.player_bar.opacity),
        GlassTarget::Topbar => (v.regions.topbar.blur_px, v.regions.topbar.opacity),
        GlassTarget::Queue => (v.regions.queue.blur_px, v.regions.queue.opacity),
        GlassTarget::Menus => (v.regions.menu.blur_px, v.regions.menu.opacity),
        GlassTarget::Cards => (v.regions.cards.blur_px, v.regions.cards.opacity),
    }
}

fn detect_glass_preset(blur: f32, opacity: f32) -> Option<GlassPreset> {
    if blur <= 0.25 && opacity >= 0.99 {
        Some(GlassPreset::Off)
    } else if (blur - 8.0).abs() <= 2.5 && (opacity - 0.86).abs() <= 0.06 {
        Some(GlassPreset::Subtle)
    } else if (blur - 16.0).abs() <= 3.0 && (opacity - 0.72).abs() <= 0.07 {
        Some(GlassPreset::Frosted)
    } else if blur >= 23.0 && opacity <= 0.64 {
        Some(GlassPreset::Heavy)
    } else {
        None
    }
}

fn region_default_fill(v: &ThemeVariant, base_pal: &Palette, target: GlassTarget) -> Color32 {
    match target {
        GlassTarget::Cards => v
            .palette
            .card
            .or(v.palette.surface)
            .unwrap_or(base_pal.surface),
        GlassTarget::Menus | GlassTarget::Queue => v
            .palette
            .overlay
            .or(v.palette.panel)
            .unwrap_or(base_pal.panel),
        _ => v
            .palette
            .panel
            .or(v.palette.sidebar)
            .or(v.palette.window)
            .unwrap_or(base_pal.panel),
    }
}

fn for_each_glass_target(
    v: &mut ThemeVariant,
    target: GlassTarget,
    mut f: impl FnMut(&mut RegionGlassSpec),
) {
    match target {
        GlassTarget::AllChrome => {
            for reg in [
                &mut v.regions.sidebar,
                &mut v.regions.player_bar,
                &mut v.regions.topbar,
                &mut v.regions.queue,
                &mut v.regions.menu,
                &mut v.regions.titlebar,
            ] {
                f(reg);
            }
        }
        GlassTarget::Sidebar => f(&mut v.regions.sidebar),
        GlassTarget::PlayerBar => f(&mut v.regions.player_bar),
        GlassTarget::Topbar => f(&mut v.regions.topbar),
        GlassTarget::Queue => f(&mut v.regions.queue),
        GlassTarget::Menus => f(&mut v.regions.menu),
        GlassTarget::Cards => f(&mut v.regions.cards),
    }
}

fn apply_glass_preset(
    v: &mut ThemeVariant,
    base_pal: &Palette,
    target: GlassTarget,
    preset: GlassPreset,
) {
    let fill = region_default_fill(v, base_pal, target);
    let (blur, opacity, sat) = match preset {
        GlassPreset::Off => (0.0, 1.0, 1.0),
        GlassPreset::Subtle => (8.0, 0.86, 1.10),
        GlassPreset::Frosted => (16.0, 0.72, 1.20),
        GlassPreset::Heavy => (26.0, 0.56, 1.35),
    };
    for_each_glass_target(v, target, |reg| {
        if preset == GlassPreset::Off {
            *reg = RegionGlassSpec::default();
        } else {
            reg.blur_px = blur;
            reg.opacity = opacity;
            reg.saturate = sat;
            if reg.fill.is_none() {
                reg.fill = Some(fill);
            }
        }
    });
}

fn apply_glass_blur(v: &mut ThemeVariant, base_pal: &Palette, target: GlassTarget, blur: f32) {
    let fill = region_default_fill(v, base_pal, target);
    let t = (blur / MAX_BLUR_PX).clamp(0.0, 1.0);
    for_each_glass_target(v, target, |reg| {
        reg.blur_px = blur;
        reg.saturate = 1.0 + t * 0.35;
        if blur > 0.25 {
            if reg.fill.is_none() {
                reg.fill = Some(fill);
            }
            if reg.opacity >= 0.99 {
                reg.opacity = 0.72;
            }
        }
    });
}

fn apply_glass_opacity(
    v: &mut ThemeVariant,
    base_pal: &Palette,
    target: GlassTarget,
    opacity: f32,
) {
    let fill = region_default_fill(v, base_pal, target);
    for_each_glass_target(v, target, |reg| {
        reg.opacity = opacity;
        if opacity < 0.99 && reg.fill.is_none() {
            reg.fill = Some(fill);
        }
    });
}

// ----------------------------------------------------------------- Background & gradient helpers

fn bg_kind(bg: &BackgroundSpec) -> u8 {
    match bg {
        BackgroundSpec::Solid(_) => 0,
        BackgroundSpec::Wallpaper { .. } => 2,
        BackgroundSpec::Layered { layers, .. }
            if layers
                .iter()
                .any(|l| matches!(l, BackgroundLayer::Wallpaper { .. }))
                && !layers.iter().any(|l| {
                    matches!(
                        l,
                        BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. }
                    )
                }) =>
        {
            2
        }
        _ => 1,
    }
}

fn is_radial_bg(bg: &BackgroundSpec) -> bool {
    matches!(bg, BackgroundSpec::RadialGradient { .. })
        || matches!(
            bg,
            BackgroundSpec::Layered { layers, .. }
                if layers
                    .iter()
                    .find(|l| matches!(
                        l,
                        BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. }
                    ))
                    .is_some_and(|l| matches!(l, BackgroundLayer::Radial { .. }))
        )
}

fn current_wallpaper_url(bg: &BackgroundSpec) -> Option<String> {
    match bg {
        BackgroundSpec::Wallpaper {
            source: WallpaperSource::Url(u),
            ..
        } => Some(u.clone()),
        BackgroundSpec::Layered { layers, .. } => layers.iter().find_map(|l| match l {
            BackgroundLayer::Wallpaper {
                source: WallpaperSource::Url(u),
                ..
            } => Some(u.clone()),
            _ => None,
        }),
        _ => None,
    }
}

fn has_stars(bg: &BackgroundSpec) -> bool {
    matches!(
        bg,
        BackgroundSpec::Layered { layers, .. }
            if layers.iter().any(|l| matches!(l, BackgroundLayer::Dots { .. }))
    )
}

fn default_star_layers(dark: bool) -> [BackgroundLayer; 2] {
    let tint = if dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 190)
    } else {
        Color32::from_rgba_unmultiplied(80, 90, 120, 95)
    };
    let soft = if dark {
        Color32::from_rgba_unmultiplied(210, 225, 255, 110)
    } else {
        Color32::from_rgba_unmultiplied(110, 120, 150, 62)
    };
    [
        BackgroundLayer::Dots {
            spacing: 140.0,
            spacing_y: None,
            radius: 1.2,
            color: tint,
            offset: [18.0, 26.0],
        },
        BackgroundLayer::Dots {
            spacing: 220.0,
            spacing_y: None,
            radius: 0.9,
            color: soft,
            offset: [95.0, 130.0],
        },
    ]
}

fn set_stars(bg: &mut BackgroundSpec, on: bool, base_fallback: Color32, dark: bool) {
    if on {
        if has_stars(bg) {
            return;
        }
        let stars = default_star_layers(dark);
        match std::mem::take(bg) {
            BackgroundSpec::Layered { base, mut layers } => {
                for star in stars {
                    if layers.len() < MAX_BG_LAYERS {
                        layers.push(star);
                    }
                }
                *bg = BackgroundSpec::Layered { base, layers };
            }
            BackgroundSpec::LinearGradient {
                angle_deg,
                stops,
                oklab,
            } => {
                let base = stops.first().map_or(base_fallback, |&(_, c)| c);
                let mut layers = vec![BackgroundLayer::Linear {
                    angle_deg,
                    stops,
                    oklab,
                }];
                layers.extend(stars);
                *bg = BackgroundSpec::Layered { base, layers };
            }
            BackgroundSpec::RadialGradient {
                center,
                radius,
                stops,
            } => {
                let base = stops.first().map_or(base_fallback, |&(_, c)| c);
                let mut layers = vec![BackgroundLayer::Radial {
                    center,
                    radius: [radius, radius],
                    stops,
                    is_circle: false,
                }];
                layers.extend(stars);
                *bg = BackgroundSpec::Layered { base, layers };
            }
            other => {
                *bg = other;
            }
        }
    } else if let BackgroundSpec::Layered { base, mut layers } = std::mem::take(bg) {
        layers.retain(|l| !matches!(l, BackgroundLayer::Dots { .. }));
        *bg = match layers.as_slice() {
            [
                BackgroundLayer::Linear {
                    angle_deg,
                    stops,
                    oklab,
                },
            ] => BackgroundSpec::LinearGradient {
                angle_deg: *angle_deg,
                stops: stops.clone(),
                oklab: *oklab,
            },
            [
                BackgroundLayer::Radial {
                    center,
                    radius,
                    stops,
                    ..
                },
            ] => BackgroundSpec::RadialGradient {
                center: *center,
                radius: radius[0],
                stops: stops.clone(),
            },
            _ => BackgroundSpec::Layered { base, layers },
        };
    }
}

fn stars_density(bg: &BackgroundSpec) -> f32 {
    if let BackgroundSpec::Layered { layers, .. } = bg
        && let Some(BackgroundLayer::Dots { spacing, .. }) = layers
            .iter()
            .find(|l| matches!(l, BackgroundLayer::Dots { .. }))
    {
        return ((260.0 - *spacing) / 200.0).clamp(0.1, 1.0);
    }
    0.6
}

fn set_stars_density(bg: &mut BackgroundSpec, density: f32) {
    let BackgroundSpec::Layered { layers, .. } = bg else {
        return;
    };
    let Some(first_spacing) = layers.iter().find_map(|l| match l {
        BackgroundLayer::Dots { spacing, .. } => Some(*spacing),
        _ => None,
    }) else {
        return;
    };
    let target = (260.0 - density.clamp(0.1, 1.0) * 200.0).clamp(60.0, 260.0);
    let ratio = (target / first_spacing.max(1.0)).clamp(0.2, 5.0);
    for layer in layers.iter_mut() {
        if let BackgroundLayer::Dots {
            spacing, spacing_y, ..
        } = layer
        {
            *spacing = (*spacing * ratio).clamp(36.0, 1024.0);
            if let Some(sy) = spacing_y {
                *sy = (*sy * ratio).clamp(36.0, 1024.0);
            }
        }
    }
}

fn stars_opacity(bg: &BackgroundSpec) -> f32 {
    let BackgroundSpec::Layered { layers, .. } = bg else {
        return 0.75;
    };
    let max_a = layers
        .iter()
        .filter_map(|l| match l {
            BackgroundLayer::Dots { color, .. } => Some(color.a()),
            _ => None,
        })
        .max()
        .unwrap_or(190);
    (f32::from(max_a) / 255.0).clamp(0.15, 1.0)
}

fn set_stars_opacity(bg: &mut BackgroundSpec, opacity: f32) {
    let BackgroundSpec::Layered { layers, .. } = bg else {
        return;
    };
    let max_a = layers
        .iter()
        .filter_map(|l| match l {
            BackgroundLayer::Dots { color, .. } => Some(color.a()),
            _ => None,
        })
        .max()
        .unwrap_or(190)
        .max(1);
    let target = (opacity.clamp(0.15, 1.0) * 255.0).round();
    let ratio = target / f32::from(max_a);
    for layer in layers.iter_mut() {
        if let BackgroundLayer::Dots { color, .. } = layer {
            let [r, g, b, a] = color.to_srgba_unmultiplied();
            let na = (f32::from(a) * ratio).round().clamp(16.0, 255.0) as u8;
            *color = Color32::from_rgba_unmultiplied(r, g, b, na);
        }
    }
}

enum GradEditMut<'a> {
    Linear {
        angle_deg: &'a mut f32,
        stops: &'a mut Vec<(f32, Color32)>,
        oklab: &'a mut bool,
    },
    Radial {
        center: &'a mut [f32; 2],
        radius_x: &'a mut f32,
        radius_y: Option<&'a mut f32>,
        stops: &'a mut Vec<(f32, Color32)>,
    },
}

fn primary_gradient_edit_mut(
    bg: &mut BackgroundSpec,
    fallback_a: Color32,
    fallback_b: Color32,
) -> Option<GradEditMut<'_>> {
    match bg {
        BackgroundSpec::LinearGradient {
            angle_deg,
            stops,
            oklab,
        } => Some(GradEditMut::Linear {
            angle_deg,
            stops,
            oklab,
        }),
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => Some(GradEditMut::Radial {
            center,
            radius_x: radius,
            radius_y: None,
            stops,
        }),
        BackgroundSpec::Layered { base, layers } => {
            let idx = layers
                .iter()
                .position(|l| matches!(l, BackgroundLayer::Linear { .. }))
                .or_else(|| {
                    layers
                        .iter()
                        .position(|l| matches!(l, BackgroundLayer::Radial { .. }))
                });
            let idx = match idx {
                Some(i) => i,
                None => {
                    let a = if base.a() > 0 { *base } else { fallback_a };
                    layers.insert(
                        0,
                        BackgroundLayer::Linear {
                            angle_deg: 135.0,
                            stops: vec![(0.0, a), (1.0, a.lerp_to_gamma(fallback_b, 0.35))],
                            oklab: true,
                        },
                    );
                    0
                }
            };
            match &mut layers[idx] {
                BackgroundLayer::Linear {
                    angle_deg,
                    stops,
                    oklab,
                } => Some(GradEditMut::Linear {
                    angle_deg,
                    stops,
                    oklab,
                }),
                BackgroundLayer::Radial {
                    center,
                    radius,
                    stops,
                    ..
                } => {
                    let (rx, ry) = radius.split_at_mut(1);
                    Some(GradEditMut::Radial {
                        center,
                        radius_x: &mut rx[0],
                        radius_y: Some(&mut ry[0]),
                        stops,
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn switch_gradient_shape(bg: &mut BackgroundSpec, radial: bool) {
    match bg {
        BackgroundSpec::LinearGradient { stops, .. } if radial => {
            let s = stops.clone();
            *bg = BackgroundSpec::RadialGradient {
                center: [0.5, 0.35],
                radius: 0.9,
                stops: s,
            };
        }
        BackgroundSpec::RadialGradient { stops, .. } if !radial => {
            let s = stops.clone();
            *bg = BackgroundSpec::LinearGradient {
                angle_deg: 135.0,
                stops: s,
                oklab: true,
            };
        }
        BackgroundSpec::Layered { layers, .. } => {
            if let Some(i) = layers.iter().position(|l| {
                matches!(
                    l,
                    BackgroundLayer::Linear { .. } | BackgroundLayer::Radial { .. }
                )
            }) {
                let next = match &layers[i] {
                    BackgroundLayer::Linear { stops, .. } if radial => {
                        Some(BackgroundLayer::Radial {
                            center: [0.5, 0.35],
                            radius: [0.9, 0.9],
                            stops: stops.clone(),
                            is_circle: false,
                        })
                    }
                    BackgroundLayer::Radial { stops, .. } if !radial => {
                        Some(BackgroundLayer::Linear {
                            angle_deg: 135.0,
                            stops: stops.clone(),
                            oklab: true,
                        })
                    }
                    _ => None,
                };
                if let Some(layer) = next {
                    layers[i] = layer;
                }
            }
        }
        _ => {}
    }
}

fn add_gradient_stop(stops: &mut Vec<(f32, Color32)>) -> bool {
    if stops.len() >= MAX_EDITOR_STOPS || stops.len() < 2 {
        return false;
    }
    let mut best_idx = 0usize;
    let mut best_gap = -1.0f32;
    for i in 0..stops.len() - 1 {
        let gap = (stops[i + 1].0 - stops[i].0).abs();
        if gap > best_gap {
            best_gap = gap;
            best_idx = i;
        }
    }
    let (p0, c0) = stops[best_idx];
    let (p1, c1) = stops[best_idx + 1];
    let mid_p = ((p0 + p1) * 0.5).clamp(0.0, 1.0);
    let mid_c = c0.lerp_to_gamma(c1, 0.5);
    stops.insert(best_idx + 1, (mid_p, mid_c));
    true
}

fn swap_gradient_stops(stops: &mut [(f32, Color32)]) {
    stops.reverse();
    for (pos, _) in stops.iter_mut() {
        *pos = (1.0 - *pos).clamp(0.0, 1.0);
    }
}

// ----------------------------------------------------------------- Color math & WCAG helpers

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WcagGrade {
    Aaa,
    Aa,
    Low,
}

impl WcagGrade {
    fn tag(self) -> &'static str {
        match self {
            Self::Aaa => "AAA",
            Self::Aa => "AA",
            Self::Low => "Low",
        }
    }
}

fn wcag_grade(fg: Color32, bg: Color32) -> (f32, WcagGrade) {
    let ratio = contrast_ratio(fg, bg);
    let grade = if ratio >= 7.0 {
        WcagGrade::Aaa
    } else if ratio >= 4.5 {
        WcagGrade::Aa
    } else {
        WcagGrade::Low
    };
    (ratio, grade)
}

fn rgb_to_hsv(c: Color32) -> (f32, f32, f32) {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta < 1e-5 {
        0.0
    } else if (max - rf).abs() < 1e-5 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-5 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max < 1e-5 { 0.0 } else { delta / max };
    (h.rem_euclid(360.0), s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Color32 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0).floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgb(
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn accent_harmonies(accent: Color32, dark: bool) -> [(&'static str, Color32); 8] {
    let (h, s, v) = rgb_to_hsv(accent);
    let base_h = if s < 0.12 { 215.0 } else { h };
    let hs = if s < 0.12 { 0.52 } else { s.clamp(0.40, 0.80) };
    let hv = if dark {
        v.clamp(0.74, 0.96)
    } else {
        v.clamp(0.46, 0.72)
    };
    let curated = if dark {
        [
            ("Blue", Color32::from_rgb(0x8A, 0xB0, 0xF5)),
            ("Teal", Color32::from_rgb(0x5E, 0xEA, 0xD4)),
            ("Lavender", Color32::from_rgb(0xC4, 0xB5, 0xFD)),
            ("Rose", Color32::from_rgb(0xFD, 0xA4, 0xAF)),
        ]
    } else {
        [
            ("Blue", Color32::from_rgb(0x3D, 0x6F, 0xD9)),
            ("Teal", Color32::from_rgb(0x0F, 0x76, 0x6E)),
            ("Violet", Color32::from_rgb(0x6D, 0x28, 0xD9)),
            ("Rose", Color32::from_rgb(0xBE, 0x12, 0x3C)),
        ]
    };
    [
        ("Complementary", hsv_to_rgb(base_h + 180.0, hs, hv)),
        ("Analogous warm", hsv_to_rgb(base_h - 30.0, hs, hv)),
        ("Analogous cool", hsv_to_rgb(base_h + 30.0, hs, hv)),
        ("Triadic", hsv_to_rgb(base_h + 120.0, hs, hv)),
        curated[0],
        curated[1],
        curated[2],
        curated[3],
    ]
}

// ----------------------------------------------------------------- UI Widgets

fn history_icon_button(
    ui: &mut Ui,
    p: &Palette,
    is_undo: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
    }
    let col = if !enabled {
        p.dim.gamma_multiply(0.45)
    } else if hovered {
        p.text
    } else {
        p.secondary
    };
    paint_undo_redo_glyph(ui, rect.center(), is_undo, col);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tip));
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    let resp = resp.on_hover_text(tip);
    if !enabled {
        // Ignore clicks while disabled by returning a non-clicked response clone.
        ui.interact(Rect::NOTHING, resp.id.with("disabled"), Sense::hover())
    } else {
        resp
    }
}

fn paint_undo_redo_glyph(ui: &Ui, center: Pos2, is_undo: bool, color: Color32) {
    let dir = if is_undo { -1.0 } else { 1.0 };
    let stroke = Stroke::new(1.5, color);
    // Curved tail from bottom to top-arrow side
    let pts = [
        pos2(center.x - dir * 2.0, center.y + 4.2),
        pos2(center.x - dir * 4.6, center.y + 3.4),
        pos2(center.x - dir * 5.2, center.y + 0.6),
        pos2(center.x - dir * 3.8, center.y - 2.2),
        pos2(center.x + dir * 0.4, center.y - 2.8),
        pos2(center.x + dir * 4.4, center.y - 2.8),
    ];
    ui.painter().add(egui::Shape::line(pts.to_vec(), stroke));
    // Arrowhead at the leading tip
    let tip = pos2(center.x + dir * 4.8, center.y - 2.8);
    ui.painter()
        .line_segment([tip, pos2(tip.x - dir * 3.0, tip.y - 2.7)], stroke);
    ui.painter()
        .line_segment([tip, pos2(tip.x - dir * 3.0, tip.y + 2.7)], stroke);
}

fn swatch_card_grid(
    ui: &mut Ui,
    p: &Palette,
    items: &[(Slot, &str, Color32)],
    swatch: &mut Option<Slot>,
    hex_slot: &mut Option<Slot>,
) {
    let gap = 8.0;
    let col_w = ((ui.available_width() - gap) * 0.5).max(110.0);
    for pair in items.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &(slot, title, col) in pair {
                let sel = *swatch == Some(slot);
                let (rect, resp) = ui.allocate_exact_size(vec2(col_w, 46.0), Sense::click());
                let fill = if sel {
                    p.surface_active
                } else if resp.hovered() {
                    p.surface_hover
                } else {
                    p.surface
                };
                let stroke = Stroke::new(
                    if sel { 1.5 } else { 1.0 },
                    if sel { p.text } else { p.hairline() },
                );
                ui.painter().rect_filled(rect, 8.0, fill);
                ui.painter()
                    .rect_stroke(rect, 8.0, stroke, StrokeKind::Inside);

                let chip = Rect::from_center_size(
                    pos2(rect.left() + 20.0, rect.center().y),
                    vec2(22.0, 22.0),
                );
                ui.painter().rect_filled(chip, 5.0, col);
                ui.painter().rect_stroke(
                    chip,
                    5.0,
                    Stroke::new(1.0, p.hairline()),
                    StrokeKind::Inside,
                );

                let tx = chip.right() + 10.0;
                ui.painter().text(
                    pos2(tx, rect.top() + 8.0),
                    egui::Align2::LEFT_TOP,
                    title,
                    theme::semibold(12.5),
                    p.text,
                );
                ui.painter().text(
                    pos2(tx, rect.bottom() - 8.0),
                    egui::Align2::LEFT_BOTTOM,
                    format_hex_color(col),
                    egui::FontId::monospace(10.5),
                    p.secondary,
                );

                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    *swatch = (!sel).then_some(slot);
                    *hex_slot = None;
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_inline_color_editor(
    ui: &mut Ui,
    p: &Palette,
    slot: Slot,
    mut col: Color32,
    swatch: &mut Option<Slot>,
    hex_buf: &mut String,
    hex_slot: &mut Option<Slot>,
    hex_copied_until: &mut Option<Instant>,
    now: Instant,
) -> Option<(Color32, bool)> {
    if *hex_slot != Some(slot) {
        *hex_buf = format_hex_color(col);
        *hex_slot = Some(slot);
    }
    let mut out = None;

    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                theme::text(ui, slot.label(), theme::semibold(12.5), p.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (close_r, close_resp) =
                        ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                    if close_resp.hovered() {
                        ui.painter().rect_filled(close_r, 5.0, p.surface_hover);
                    }
                    theme::paint_icon(
                        ui,
                        Icon::X,
                        close_r,
                        13.0,
                        if close_resp.hovered() {
                            p.text
                        } else {
                            p.secondary
                        },
                    );
                    if close_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Close picker")
                        .clicked()
                    {
                        *swatch = None;
                        *hex_slot = None;
                    }

                    let copied = hex_copied_until.is_some_and(|u| now < u);
                    let copy_icon = if copied { Icon::Check } else { Icon::Copy };
                    let (cp_r, cp_resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                    if cp_resp.hovered() {
                        ui.painter().rect_filled(cp_r, 5.0, p.surface_hover);
                    }
                    theme::paint_icon(
                        ui,
                        copy_icon,
                        cp_r,
                        13.0,
                        if copied || cp_resp.hovered() {
                            p.text
                        } else {
                            p.secondary
                        },
                    );
                    if cp_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(if copied { "Copied" } else { "Copy hex" })
                        .clicked()
                    {
                        ui.ctx().copy_text(format_hex_color(col));
                        *hex_copied_until = Some(now + Duration::from_millis(1200));
                    }

                    let r = ui.add(
                        egui::TextEdit::singleline(hex_buf)
                            .font(egui::FontId::monospace(12.0))
                            .desired_width(82.0),
                    );
                    if r.changed()
                        && let Some(parsed) = parse_hex_color(hex_buf)
                    {
                        col = parsed;
                        out = Some((col, true));
                    }
                });
            });

            if egui::color_picker::color_picker_color32(
                ui,
                &mut col,
                egui::color_picker::Alpha::Opaque,
            ) {
                *hex_buf = format_hex_color(col);
                out = Some((col, true));
            }
        });

    out
}

fn draw_harmony_bar(
    ui: &mut Ui,
    p: &Palette,
    harmonies: &[(&str, Color32); 8],
    current: Color32,
) -> Option<Color32> {
    let mut picked = None;
    let gap = 6.0;
    let chip_w = ((ui.available_width() - gap * 7.0) / 8.0).max(24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for &(name, col) in harmonies {
            let active = col == current;
            let (rect, resp) = ui.allocate_exact_size(vec2(chip_w, 24.0), Sense::click());
            ui.painter().rect_filled(rect, 6.0, col);
            ui.painter().rect_stroke(
                rect,
                6.0,
                Stroke::new(
                    if active { 2.0 } else { 1.0 },
                    if active { p.text } else { p.hairline() },
                ),
                StrokeKind::Inside,
            );
            let tip = format!("{name} ({})", format_hex_color(col));
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip)
                .clicked()
            {
                picked = Some(col);
            }
        }
    });
    picked
}

fn draw_wcag_strip(ui: &mut Ui, p: &Palette, win: Color32, text: Color32, accent: Color32) {
    let (t_ratio, t_grade) = wcag_grade(text, win);
    let (a_ratio, a_grade) = wcag_grade(accent, win);
    let low_any = t_grade == WcagGrade::Low || a_grade == WcagGrade::Low;

    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(
            1.0,
            if low_any {
                p.warning.gamma_multiply(0.55)
            } else {
                p.hairline()
            },
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                wcag_pill(ui, p, "Text", t_ratio, t_grade);
                wcag_pill(ui, p, "Accent", a_ratio, a_grade);
            });
            if low_any {
                ui.add_space(4.0);
                theme::text(
                    ui,
                    "Contrast under 4.5:1 against Window; resolver boosts readability.",
                    theme::regular(11.0),
                    p.warning,
                );
            }
        });
}

fn wcag_pill(ui: &mut Ui, p: &Palette, name: &str, ratio: f32, grade: WcagGrade) {
    let ok = grade != WcagGrade::Low;
    let dot_col = if ok {
        Color32::from_rgb(0x34, 0xD3, 0x99)
    } else {
        p.warning
    };
    let text_col = if ok { p.text } else { p.warning };
    let label = format!("{name} {ratio:.1}:1 {}", grade.tag());
    let galley = ui
        .painter()
        .layout_no_wrap(label, theme::medium(11.5), text_col);
    let size = vec2(galley.size().x + 20.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        6.0,
        if ok {
            p.surface_hover
        } else {
            p.warning.gamma_multiply(0.14)
        },
    );
    ui.painter()
        .circle_filled(pos2(rect.left() + 8.0, rect.center().y), 3.0, dot_col);
    ui.painter().galley(
        pos2(rect.left() + 15.0, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );
}

fn paint_gradient_strip(ui: &mut Ui, p: &Palette, stops: &[(f32, Color32)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
    if stops.is_empty() {
        ui.painter().rect_filled(rect, 5.0, p.surface);
        return;
    }
    let mut sorted = stops.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let segs = 28usize;
    let step = rect.width() / segs as f32;
    for i in 0..segs {
        let t = (i as f32 + 0.5) / segs as f32;
        let col = sample_stops(&sorted, t);
        let x0 = rect.left() + i as f32 * step;
        let x1 = if i + 1 == segs {
            rect.right()
        } else {
            x0 + step + 0.5
        };
        let cr = if i == 0 {
            CornerRadius {
                nw: 5,
                sw: 5,
                ne: 0,
                se: 0,
            }
        } else if i + 1 == segs {
            CornerRadius {
                nw: 0,
                sw: 0,
                ne: 5,
                se: 5,
            }
        } else {
            CornerRadius::ZERO
        };
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
            cr,
            col,
        );
    }
    ui.painter().rect_stroke(
        rect,
        5.0,
        Stroke::new(1.0, p.hairline()),
        StrokeKind::Inside,
    );
}

fn sample_stops(sorted: &[(f32, Color32)], t: f32) -> Color32 {
    if sorted.len() == 1 || t <= sorted[0].0 {
        return sorted[0].1;
    }
    let last = sorted.len() - 1;
    if t >= sorted[last].0 {
        return sorted[last].1;
    }
    for w in sorted.windows(2) {
        let (p0, c0) = w[0];
        let (p1, c1) = w[1];
        if t <= p1 {
            let span = (p1 - p0).max(1e-4);
            let f = ((t - p0) / span).clamp(0.0, 1.0);
            return c0.lerp_to_gamma(c1, f);
        }
    }
    sorted[last].1
}

fn draw_angle_chips(ui: &mut Ui, p: &Palette, angle_deg: &mut f32) -> bool {
    let mut changed = false;
    let gap = 5.0;
    let chip_w = ((ui.available_width() - gap * 3.0) / 4.0).max(48.0);
    for row in QUICK_ANGLES.chunks(4) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &deg in row {
                let on = (*angle_deg - deg).abs() <= 1.0
                    || (deg == 0.0 && (*angle_deg - 360.0).abs() <= 1.0);
                let fill = if on { p.surface_active } else { p.surface };
                let ink = if on { p.text } else { p.secondary };
                let lbl = format!("{deg:.0}\u{00B0}");
                let b = Button::new(RichText::new(lbl).font(theme::medium(11.5)).color(ink))
                    .fill(fill)
                    .stroke(Stroke::new(
                        1.0,
                        if on {
                            p.text.gamma_multiply(0.3)
                        } else {
                            p.hairline()
                        },
                    ))
                    .corner_radius(6.0)
                    .min_size(vec2(chip_w, 25.0));
                if ui
                    .add(b)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                    && !on
                {
                    *angle_deg = deg;
                    changed = true;
                }
            }
        });
    }
    changed
}

fn draw_glass_target_selector(ui: &mut Ui, p: &Palette, target: &mut GlassTarget) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        for &(val, label) in GLASS_TARGETS {
            let on = *target == val;
            if mini_pill_button(ui, p, label, on).clicked() {
                *target = val;
            }
        }
    });
}

fn draw_glass_presets(
    ui: &mut Ui,
    p: &Palette,
    current: Option<GlassPreset>,
) -> Option<GlassPreset> {
    let mut picked = None;
    let track_fill = p.surface;
    let active_fill = p.surface_active;
    let hover_fill = p.surface_hover;
    let n = GLASS_PRESETS.len() as f32;

    Frame::new()
        .fill(track_fill)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            let inner_w = ui.available_width();
            let gap = 2.0;
            let seg_w = ((inner_w - gap * (n - 1.0)) / n).max(36.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &(preset, label) in GLASS_PRESETS {
                    let on = current == Some(preset);
                    let (rect, resp) = ui.allocate_exact_size(vec2(seg_w, 26.0), Sense::click());
                    if on {
                        ui.painter().rect_filled(rect, 6.0, active_fill);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 6.0, hover_fill);
                    }
                    let ink = if on { p.text } else { p.secondary };
                    let font = if on {
                        theme::semibold(12.0)
                    } else {
                        theme::medium(12.0)
                    };
                    ui.painter()
                        .text(rect.center(), egui::Align2::CENTER_CENTER, label, font, ink);
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        picked = Some(preset);
                    }
                }
            });
        });
    picked
}

/// Equal-width tonal pill segmented control (zero underlines).
fn pill_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    p: &Palette,
    opts: &[(T, &str)],
    val: &mut T,
) -> bool {
    let mut changed = false;
    let n = opts.len().max(1) as f32;
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            let inner_w = ui.available_width();
            let gap = 2.0;
            let seg_w = ((inner_w - gap * (n - 1.0)) / n).max(32.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (i, &(opt, title)) in opts.iter().enumerate() {
                    let on = *val == opt;
                    let (rect, resp) = ui
                        .push_id((salt, i), |ui| {
                            ui.allocate_exact_size(vec2(seg_w, 26.0), Sense::click())
                        })
                        .inner;
                    if on {
                        ui.painter().rect_filled(rect, 6.0, p.surface_active);
                        if !p.dark {
                            ui.painter().rect_stroke(
                                rect,
                                6.0,
                                Stroke::new(1.0, p.hairline()),
                                StrokeKind::Inside,
                            );
                        }
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
                    }
                    let ink = if on { p.text } else { p.secondary };
                    let font = if on {
                        theme::semibold(12.0)
                    } else {
                        theme::medium(12.0)
                    };
                    ui.painter()
                        .text(rect.center(), egui::Align2::CENTER_CENTER, title, font, ink);
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        && !on
                    {
                        *val = opt;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Compact inline 2-option pill switcher sized to its labels.
fn compact_pair<T: Copy + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    p: &Palette,
    opts: &[(T, &str)],
    val: &mut T,
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.hairline()))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, &(opt, title)) in opts.iter().enumerate() {
                    let on = *val == opt;
                    let ink = if on { p.text } else { p.secondary };
                    let font = if on {
                        theme::semibold(11.5)
                    } else {
                        theme::medium(11.5)
                    };
                    let galley = ui.painter().layout_no_wrap(title.to_string(), font, ink);
                    let w = (galley.size().x + 16.0).max(40.0);
                    let (rect, resp) = ui
                        .push_id((salt, i), |ui| {
                            ui.allocate_exact_size(vec2(w, 22.0), Sense::click())
                        })
                        .inner;
                    if on {
                        ui.painter().rect_filled(rect, 5.0, p.surface_active);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 5.0, p.surface_hover);
                    }
                    ui.painter().galley(
                        pos2(
                            rect.center().x - galley.size().x * 0.5,
                            rect.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        ink,
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                        && !on
                    {
                        *val = opt;
                        changed = true;
                    }
                }
            });
        });
    changed
}

fn toggle_chip(ui: &mut Ui, p: &Palette, label: &str, active: bool, tip: &str) -> Response {
    let ink = if active { p.text } else { p.secondary };
    let font = if active {
        theme::semibold(11.5)
    } else {
        theme::medium(11.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let size = vec2(galley.size().x + 16.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if active {
        p.surface_active
    } else if resp.hovered() {
        p.surface_hover
    } else {
        p.surface
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    ui.painter().rect_stroke(
        rect,
        7.0,
        Stroke::new(
            1.0,
            if active {
                p.text.gamma_multiply(0.32)
            } else {
                p.hairline()
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        ink,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

fn mini_pill_button(ui: &mut Ui, p: &Palette, label: &str, active: bool) -> Response {
    let ink = if active { p.text } else { p.secondary };
    let font = if active {
        theme::semibold(11.5)
    } else {
        theme::medium(11.5)
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, ink);
    let size = vec2(galley.size().x + 14.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if active {
        p.surface_active
    } else if resp.hovered() {
        p.surface_hover
    } else {
        p.surface
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    ui.painter().rect_stroke(
        rect,
        6.0,
        Stroke::new(
            1.0,
            if active {
                p.text.gamma_multiply(0.30)
            } else {
                p.hairline()
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        ink,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn subtle_action_row(ui: &mut Ui, p: &Palette, label: &str, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let fill = if resp.hovered() {
        p.surface_hover
    } else {
        p.surface
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    ui.painter().rect_stroke(
        rect,
        7.0,
        Stroke::new(1.0, p.hairline()),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        theme::medium(11.5),
        if resp.hovered() { p.text } else { p.secondary },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
}

fn collapsible_header(ui: &mut Ui, p: &Palette, title: &str, icon: Icon, open: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
    }
    ui.painter().text(
        pos2(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        theme::medium(12.0),
        if open || resp.hovered() {
            p.text
        } else {
            p.secondary
        },
    );
    theme::paint_icon(
        ui,
        icon,
        Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(14.0, 14.0)),
        13.0,
        p.secondary,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn divider(ui: &mut Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.hairline());
}

/// Custom slim tonal slider: 24px hit area, 4px rounded rail, active fill,
/// crisp 14px solid circular thumb, and double-click to reset default.
#[allow(clippy::too_many_arguments)]
fn slim_slider(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    readout: &str,
    val: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    show_header: bool,
) -> EditOutcome {
    if show_header {
        ui.horizontal(|ui| {
            theme::text(ui, title, theme::medium(12.0), p.text);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::text(ui, readout, egui::FontId::monospace(11.5), p.secondary);
            });
        });
    }
    let w = ui.available_width();
    slim_slider_track(
        ui,
        p,
        Id::new(("ts-slider", title)),
        w,
        val,
        range,
        default_val,
    )
}

fn slim_slider_track(
    ui: &mut Ui,
    p: &Palette,
    id: Id,
    width: f32,
    val: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
) -> EditOutcome {
    let mut out = EditOutcome::default();
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-5);
    let (rect, resp) = ui.allocate_exact_size(vec2(width.max(40.0), 24.0), Sense::click_and_drag());
    let pad = 7.0;
    let track_x0 = rect.left() + pad;
    let track_x1 = (rect.right() - pad).max(track_x0 + 1.0);
    let track_w = track_x1 - track_x0;

    if resp.double_clicked() {
        let clamped = default_val.clamp(min, max);
        if (*val - clamped).abs() > 1e-4 {
            *val = clamped;
            out.discrete();
        }
    } else if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let frac = ((pos.x - track_x0) / track_w).clamp(0.0, 1.0);
        let next = min + frac * span;
        if (*val - next).abs() > 1e-4 {
            *val = next;
            if resp.dragged() {
                out.continuous_change();
            } else {
                out.discrete();
            }
        }
    }

    let frac = ((*val - min) / span).clamp(0.0, 1.0);
    let cy = rect.center().y;
    let thumb_x = track_x0 + frac * track_w;

    // 4px rounded rail
    let rail = Rect::from_min_max(pos2(track_x0, cy - 2.0), pos2(track_x1, cy + 2.0));
    ui.painter().rect_filled(rail, 2.0, p.surface_active);

    // Active fill
    let active_col = if p.themed { p.accent } else { p.text };
    let active_rail = Rect::from_min_max(pos2(track_x0, cy - 2.0), pos2(thumb_x, cy + 2.0));
    if active_rail.width() > 0.5 {
        ui.painter().rect_filled(active_rail, 2.0, active_col);
    }

    // Crisp 14px solid circular thumb
    let active_state = resp.hovered() || resp.dragged();
    let r = if active_state { 7.5 } else { 7.0 };
    let center = pos2(thumb_x, cy);
    ui.painter().circle_filled(center, r, p.text);
    ui.painter()
        .circle_stroke(center, r, Stroke::new(1.5, p.panel));

    let _ = id;
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Double-click to reset");
    out
}

fn variant_for_edit_mut(draft: &mut NativeTheme, edit_dark: bool) -> &mut ThemeVariant {
    let slot = if edit_dark {
        &mut draft.dark
    } else {
        &mut draft.light
    };
    slot.get_or_insert_with(|| default_variant(edit_dark))
}

fn default_variant(dark: bool) -> ThemeVariant {
    let base = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    ThemeVariant {
        palette: crate::native_theme::PaletteSpec {
            window: Some(base.window),
            panel: Some(base.panel),
            sidebar: Some(base.panel),
            surface: Some(base.surface),
            card: Some(base.surface),
            accent: Some(base.accent),
            text: Some(base.text),
            hairline: Some(base.outline),
            ..Default::default()
        },
        background: BackgroundSpec::Solid(base.window),
        ..ThemeVariant::default()
    }
}

fn assign_id(theme: &mut NativeTheme, store: &NativeThemeStore) {
    theme.builtin = false;
    if theme.id != DRAFT_ID && (theme.id.starts_with("user:") || theme.id.starts_with("luna:")) {
        return;
    }
    let s: String = theme
        .name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(36)
        .collect();
    let base = format!(
        "user:{}",
        if s.is_empty() {
            "theme".into()
        } else {
            s.to_ascii_lowercase()
        }
    );
    let mut cand = base.clone();
    for n in 2..1000u32 {
        if store.find(&cand).is_none() {
            break;
        }
        cand = format!("{base}-{n}");
    }
    theme.id = cand;
}

fn drawer_width(viewport_w: f32) -> f32 {
    388.0_f32.min((viewport_w - 24.0).max(280.0))
}

/// Computes the right-side docked editor rect, offset below the custom
/// titlebar and stopping cleanly above the docked or floating player bar.
fn drawer_rect(scr: Rect, titlebar_h: f32, player_bar_h: f32, floating_bar: bool) -> Rect {
    let w = drawer_width(scr.width());
    let top = (scr.top() + titlebar_h.max(0.0)).min(scr.bottom());
    let clearance = player_bar_h.max(0.0) + if floating_bar { 8.0 } else { 0.0 };
    let bottom = (scr.bottom() - clearance).max(top + 200.0);
    Rect::from_min_max(pos2(scr.right() - w, top), pos2(scr.right(), bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dark_theme() -> NativeTheme {
        NativeTheme {
            id: "user:sample".into(),
            name: "Sample".into(),
            mode: ThemeMode::Dark,
            dark: Some(default_variant(true)),
            light: None,
            ..NativeTheme::default()
        }
    }

    #[test]
    fn drawer_rect_offsets_below_titlebar_and_above_player_bar() {
        let scr = Rect::from_min_max(pos2(0.0, 0.0), pos2(1280.0, 800.0));
        let docked = drawer_rect(scr, super::super::titlebar::HEIGHT, 88.0, false);
        assert_eq!(docked.top(), super::super::titlebar::HEIGHT);
        assert_eq!(docked.right(), 1280.0);
        assert_eq!(docked.bottom(), 712.0);
        assert_eq!(docked.width(), 388.0);

        let floating = drawer_rect(scr, 0.0, 100.0, true);
        assert_eq!(floating.top(), 0.0);
        assert_eq!(floating.bottom(), 692.0);
    }

    #[test]
    fn preview_dark_tracks_open_state_and_active_edit_variant() {
        let mut st = ThemeStudioState::default();
        assert!(st.preview_dark(true));
        assert!(!st.preview_dark(false));

        // Dark-only theme previews Dark even if system is Light.
        st.open(sample_dark_theme());
        assert!(st.is_open());
        assert!(st.preview_dark(false));
        assert!(st.preview_dark(true));

        // Light-only theme previews Light even if system is Dark.
        let mut light_only = sample_dark_theme();
        light_only.mode = ThemeMode::Light;
        light_only.light = Some(default_variant(false));
        light_only.dark = None;
        st.open(light_only);
        assert!(!st.preview_dark(true));
        assert!(!st.preview_dark(false));

        // Adaptive theme with both sides adopts system polarity until synced, then follows edit_dark.
        let mut adaptive = sample_dark_theme();
        adaptive.mode = ThemeMode::Adaptive;
        adaptive.light = Some(default_variant(false));
        st.open(adaptive);
        assert!(st.preview_dark(true));
        assert!(!st.preview_dark(false));
        st.edit_dark = false;
        st.edit_dark_synced = true;
        assert!(!st.preview_dark(true));
        st.edit_dark = true;
        assert!(st.preview_dark(false));

        st.close();
        assert!(!st.is_open());
        assert!(!st.preview_dark(false));
    }

    #[test]
    fn undo_redo_and_drag_coalescing_work_and_respect_cap() {
        let mut st = ThemeStudioState::default();
        st.open(sample_dark_theme());
        let t0 = Instant::now();

        // Continuous slider drag produces 1 coalesced undo entry after release / idle.
        for step in 1..=5u8 {
            let before = st.draft.clone().unwrap();
            st.draft
                .as_mut()
                .unwrap()
                .dark
                .as_mut()
                .unwrap()
                .palette
                .accent = Some(Color32::from_rgb(step * 40, 100, 200));
            st.record_edit(
                before,
                true,
                t0 + Duration::from_millis(u64::from(step) * 30),
            );
        }
        assert!(st.can_undo());
        assert_eq!(
            st.undo.len(),
            0,
            "drag stays coalesced in drag_base while active"
        );

        // Waiting 400ms idle flushes drag_base into 1 undo entry.
        st.flush_drag_if_idle(false, false, t0 + Duration::from_millis(600));
        assert_eq!(st.undo.len(), 1);
        assert!(st.drag_base.is_none());

        // Undo restores original accent; Redo restores step 5 accent.
        let orig_accent = Palette::dark().accent;
        assert!(st.undo());
        assert_eq!(
            st.draft
                .as_ref()
                .unwrap()
                .dark
                .as_ref()
                .unwrap()
                .palette
                .accent,
            Some(orig_accent)
        );
        assert!(st.can_redo());
        assert!(st.redo());
        assert_eq!(
            st.draft
                .as_ref()
                .unwrap()
                .dark
                .as_ref()
                .unwrap()
                .palette
                .accent,
            Some(Color32::from_rgb(200, 100, 200))
        );

        // Immediate Undo mid-drag also restores pre-drag state cleanly.
        let pre_drag = st.draft.clone().unwrap();
        st.draft.as_mut().unwrap().name = "Mid Drag".into();
        st.record_edit(pre_drag, true, t0 + Duration::from_millis(700));
        assert!(st.undo());
        assert_eq!(st.draft.as_ref().unwrap().name, "Sample");

        // Cap at UNDO_CAP (50).
        for i in 0..70u32 {
            let before = st.draft.clone().unwrap();
            st.draft.as_mut().unwrap().name = format!("Theme {i}");
            st.record_edit(before, false, t0 + Duration::from_secs(2 + u64::from(i)));
        }
        assert_eq!(st.undo.len(), UNDO_CAP);
    }

    #[test]
    fn stashed_bg_preserves_layered_gradients_and_stars_across_solid_switch() {
        let mut v = default_variant(true);
        let win = Color32::from_rgb(0x0B, 0x0D, 0x1A);
        let acc = Color32::from_rgb(0x8A, 0xB0, 0xF5);
        v.background = BackgroundSpec::LinearGradient {
            angle_deg: 210.0,
            stops: vec![
                (0.0, win),
                (0.5, Color32::from_rgb(0x1E, 0x1B, 0x4B)),
                (1.0, acc),
            ],
            oklab: true,
        };
        set_stars(&mut v.background, true, win, true);
        let original = v.background.clone();
        assert!(has_stars(&original));

        let mut stashed_bg = None;
        let mut stashed_wp = None;

        // Switch Layered -> Solid: stashes original layered background.
        switch_background_mode(&mut v, 0, win, acc, &mut stashed_bg, &mut stashed_wp);
        assert!(matches!(v.background, BackgroundSpec::Solid(_)));
        assert_eq!(stashed_bg, Some(original.clone()));

        // Switch Solid -> Gradient: restores exact multi-layer gradient + stars!
        switch_background_mode(&mut v, 1, win, acc, &mut stashed_bg, &mut stashed_wp);
        assert_eq!(v.background, original);
        assert!(has_stars(&v.background));

        // Switch Gradient -> Wallpaper -> Solid -> Wallpaper preserves wallpaper URL & tint.
        switch_background_mode(&mut v, 2, win, acc, &mut stashed_bg, &mut stashed_wp);
        let custom_wp = BackgroundSpec::Wallpaper {
            source: WallpaperSource::Url("https://example.com/bg.webp".into()),
            dim: 0.45,
            tint: Some(Color32::from_rgb(0x10, 0x20, 0x40)),
            blur_px: 6.0,
        };
        v.background = custom_wp.clone();
        switch_background_mode(&mut v, 0, win, acc, &mut stashed_bg, &mut stashed_wp);
        switch_background_mode(&mut v, 2, win, acc, &mut stashed_bg, &mut stashed_wp);
        assert_eq!(v.background, custom_wp);
    }

    #[test]
    fn wcag_contrast_helper_grades_aaa_aa_and_low_correctly() {
        let (r_aaa, g_aaa) = wcag_grade(Color32::WHITE, Color32::BLACK);
        assert!(r_aaa >= 20.9);
        assert_eq!(g_aaa, WcagGrade::Aaa);

        let (r_aa, g_aa) = wcag_grade(
            Color32::from_rgb(0x88, 0x88, 0x88),
            Color32::from_rgb(0x12, 0x12, 0x12),
        );
        assert!((4.5..7.0).contains(&r_aa));
        assert_eq!(g_aa, WcagGrade::Aa);

        let (r_low, g_low) = wcag_grade(
            Color32::from_rgb(0x45, 0x45, 0x45),
            Color32::from_rgb(0x18, 0x18, 0x18),
        );
        assert!(r_low < 4.5);
        assert_eq!(g_low, WcagGrade::Low);
    }

    #[test]
    fn region_targeted_glass_preserves_other_regions() {
        let mut v = default_variant(true);
        let base = Palette::dark();
        v.regions.sidebar = RegionGlassSpec {
            fill: Some(Color32::from_rgb(0x12, 0x12, 0x20)),
            opacity: 0.60,
            blur_px: 20.0,
            saturate: 1.25,
            brightness: 1.0,
        };
        v.regions.cards = RegionGlassSpec::default();

        // Editing PlayerBar alone must NOT alter Sidebar or Cards.
        apply_glass_preset(&mut v, &base, GlassTarget::PlayerBar, GlassPreset::Frosted);
        assert_eq!(v.regions.player_bar.blur_px, 16.0);
        assert_eq!(v.regions.player_bar.opacity, 0.72);
        assert_eq!(v.regions.sidebar.blur_px, 20.0);
        assert_eq!(v.regions.sidebar.opacity, 0.60);
        assert_eq!(v.regions.cards.blur_px, 0.0);

        // Editing Cards alone must NOT alter PlayerBar or Sidebar.
        apply_glass_blur(&mut v, &base, GlassTarget::Cards, 10.0);
        assert_eq!(v.regions.cards.blur_px, 10.0);
        assert_eq!(v.regions.player_bar.blur_px, 16.0);
        assert_eq!(v.regions.sidebar.blur_px, 20.0);

        // Editing AllChrome updates chrome regions but leaves Cards untouched.
        apply_glass_preset(&mut v, &base, GlassTarget::AllChrome, GlassPreset::Subtle);
        assert_eq!(v.regions.sidebar.blur_px, 8.0);
        assert_eq!(v.regions.player_bar.blur_px, 8.0);
        assert_eq!(v.regions.menu.blur_px, 8.0);
        assert_eq!(v.regions.cards.blur_px, 10.0);
    }

    #[test]
    fn layered_background_editing_preserves_stars_and_supports_five_stops() {
        let win = Color32::from_rgb(0x10, 0x10, 0x20);
        let acc = Color32::from_rgb(0x89, 0xB4, 0xFA);
        let mut bg = BackgroundSpec::LinearGradient {
            angle_deg: 135.0,
            stops: vec![(0.0, win), (1.0, acc)],
            oklab: true,
        };
        assert_eq!(bg_kind(&bg), 1);
        assert!(!has_stars(&bg));

        // Add up to 5 stops and reject 6th.
        assert!(add_gradient_stop(match &mut bg {
            BackgroundSpec::LinearGradient { stops, .. } => stops,
            _ => unreachable!(),
        }));
        assert!(add_gradient_stop(match &mut bg {
            BackgroundSpec::LinearGradient { stops, .. } => stops,
            _ => unreachable!(),
        }));
        assert!(add_gradient_stop(match &mut bg {
            BackgroundSpec::LinearGradient { stops, .. } => stops,
            _ => unreachable!(),
        }));
        assert!(!add_gradient_stop(match &mut bg {
            BackgroundSpec::LinearGradient { stops, .. } => stops,
            _ => unreachable!(),
        }));
        if let BackgroundSpec::LinearGradient { stops, .. } = &mut bg {
            assert_eq!(stops.len(), MAX_EDITOR_STOPS);
            let first_c = stops[0].1;
            let last_c = stops[4].1;
            swap_gradient_stops(stops);
            assert_eq!(stops[0].1, last_c);
            assert_eq!(stops[4].1, first_c);
        }

        // Enabling Stars wraps into Layered while preserving gradient, density, and opacity.
        set_stars(&mut bg, true, win, true);
        assert!(has_stars(&bg));
        set_stars_density(&mut bg, 0.9);
        assert!(stars_density(&bg) > 0.85);
        set_stars_opacity(&mut bg, 0.5);
        assert!((stars_opacity(&bg) - 0.5).abs() < 0.03);

        // Converting Layered Linear -> Radial keeps Stars intact.
        switch_gradient_shape(&mut bg, true);
        assert!(has_stars(&bg));
        assert!(is_radial_bg(&bg));

        // Switching back to Linear and turning Stars off unwraps cleanly.
        switch_gradient_shape(&mut bg, false);
        set_stars(&mut bg, false, win, true);
        assert!(!has_stars(&bg));
        assert!(matches!(bg, BackgroundSpec::LinearGradient { .. }));
    }

    #[test]
    fn copy_companion_variant_populates_empty_side_and_sets_adaptive() {
        let mut theme = sample_dark_theme();
        assert!(theme.light.is_none());
        copy_variant_to_companion(&mut theme, true);
        assert_eq!(theme.mode, ThemeMode::Adaptive);
        assert!(theme.light.is_some());
        assert_eq!(theme.light, theme.dark);
    }

    #[test]
    fn dirty_state_and_editing_id_track_unsaved_edits() {
        let mut st = ThemeStudioState::default();
        assert!(!st.is_dirty());
        assert_eq!(st.editing_id(), None);

        st.open(sample_dark_theme());
        assert_eq!(st.editing_id(), Some("user:sample"));
        assert!(!st.is_dirty());

        let before = st.draft.clone().unwrap();
        st.draft.as_mut().unwrap().name = "Edited Sample".into();
        st.record_edit(before, false, Instant::now());
        assert!(st.is_dirty());

        assert!(st.undo());
        assert!(!st.is_dirty());

        st.close();
        assert!(!st.is_dirty());
        assert_eq!(st.editing_id(), None);
    }
}
