//! Full-window TIDAL 2.49.0 audio recording overlay.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::CursorIcon::PointingHand;
use egui::{Align, Color32, FontId, Id, Layout, Rect, RichText, Sense, pos2, vec2};

use crate::studio_record::{MAX_RECORDING_SECS, MicDevice, WavRecorder, list_microphones};
use crate::theme::{self, Icon, Palette};

use super::widgets;

const MAX_SECS: f32 = MAX_RECORDING_SECS as f32;
const RED: Color32 = Color32::from_rgb(0xe5, 0x39, 0x35);
const RED_H: Color32 = Color32::from_rgb(0xf0, 0x4c, 0x48);
const MUTED: Color32 = Color32::from_rgb(0x8e, 0x8e, 0x93);
const CARD: Color32 = Color32::from_rgb(0x12, 0x12, 0x14);
const SURF: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x20);
const PILL_H: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2e);
const WHITE_H: Color32 = Color32::from_rgb(0xe5, 0xe5, 0xe5);
const DARK_BTN: PillStyle = (Color32::from_rgb(0x1c, 0x1c, 0x1e), PILL_H, Color32::WHITE);
const WHITE_BTN: PillStyle = (Color32::WHITE, WHITE_H, Color32::BLACK);
const RED_BTN: PillStyle = (RED, RED_H, Color32::WHITE);

type PillStyle = (Color32, Color32, Color32);
type Pill = (&'static str, PillStyle);
type Res = RecordOverlayResult;

/// State for the full-window microphone recording overlay.
#[derive(Default)]
pub struct RecordOverlayState {
    open: bool,
    scanning: bool,
    scan_rx: Option<Receiver<Vec<MicDevice>>>,
    devices: Vec<MicDevice>,
    selected: Option<String>,
    recorder: Option<WavRecorder>,
    error: Option<String>,
    peak: f32,
}

impl RecordOverlayState {
    pub fn open(&mut self) {
        self.close();
        self.open = true;
        self.start_scan();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        (self.open, self.scanning, self.scan_rx) = (false, false, None);
        (self.recorder, self.error, self.peak) = (None, None, 0.0);
    }

    fn start_scan(&mut self) {
        (self.scanning, self.error) = (true, None);
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(list_microphones());
        });
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.scan_rx else { return };
        match rx.try_recv() {
            Ok(devs) => {
                (self.scanning, self.scan_rx) = (false, None);
                let sel = self.selected.as_deref();
                if !sel.is_some_and(|s| devs.iter().any(|d| d.name == s)) {
                    let pick = devs.iter().find(|d| d.is_default).or_else(|| devs.first());
                    self.selected = pick.map(|d| d.name.clone());
                }
                self.devices = devs;
            }
            Err(TryRecvError::Empty) => theme::repaint_after(ctx, Duration::from_millis(60)),
            Err(TryRecvError::Disconnected) => (self.scanning, self.scan_rx) = (false, None),
        }
    }

    fn finish(&mut self) -> Option<Res> {
        match self.recorder.take()?.stop_to_temp_wav() {
            Ok(path) => {
                self.close();
                Some(Res::Recorded(path))
            }
            Err(err) => {
                self.error = Some(err);
                None
            }
        }
    }
}

/// Outcome returned by [`draw_record_overlay`] on each frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordOverlayResult {
    None,
    Closed,
    Recorded(PathBuf),
}

/// Draws the full-window `#000000` recording overlay when `state.is_open()`.
pub fn draw_record_overlay(
    ctx: &egui::Context,
    state: &mut RecordOverlayState,
) -> RecordOverlayResult {
    if !state.open {
        return Res::None;
    }
    state.poll_scan(ctx);
    let mut auto_finish = false;
    if let Some(rec) = &state.recorder {
        theme::repaint_after(ctx, Duration::from_millis(33));
        state.peak = (state.peak * 0.86).max(rec.peak_level().clamp(0.0, 1.0));
        auto_finish = rec.elapsed_secs() >= MAX_SECS || rec.has_error();
    }
    if auto_finish && let Some(res) = state.finish() {
        return res;
    }
    if !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.close();
        return Res::Closed;
    }

    let screen = ctx.content_rect();
    let mut res = Res::None;
    let area = egui::Area::new(Id::new("studio-record-overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .fade_in(false);
    area.show(ctx, |ui| {
        ui.set_clip_rect(screen);
        let (bg, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        ui.painter().rect_filled(bg, 0.0, Color32::BLACK);
        let xp = pos2(screen.right() - 40.0, screen.top() + 12.0);
        let xr = Rect::from_min_size(xp, vec2(28.0, 28.0));
        let x = ui
            .interact(xr, Id::new("studio-record-close"), Sense::click())
            .on_hover_cursor(PointingHand);
        let xc = [Color32::from_white_alpha(190), Color32::WHITE][usize::from(x.hovered())];
        theme::paint_icon(ui, Icon::X, xr, 15.0, xc);
        if x.clicked() {
            state.close();
            res = Res::Closed;
            return;
        }
        if state.scanning {
            let r = Rect::from_center_size(screen.center(), vec2(260.0, 96.0));
            center_col(ui, r, |ui| {
                theme::spinner(ui, 22.0, Color32::WHITE);
                ui.add_space(14.0);
                let msg = "Looking for microphones...";
                lbl(ui, msg, theme::regular(13.5), MUTED);
            });
        } else if state.devices.is_empty() {
            let r = Rect::from_center_size(screen.center(), vec2(320.0, 160.0));
            center_col(ui, r, |ui| {
                lbl(ui, "No microphone found", theme::bold(16.0), Color32::WHITE);
                ui.add_space(8.0);
                let msg = "Connect a microphone or audio interface and it will show up here.";
                lbl(ui, msg, theme::regular(13.0), MUTED);
                ui.add_space(22.0);
                let (close, retry) = pill_row(ui, ("Close", DARK_BTN), ("Try again", WHITE_BTN));
                if close {
                    state.close();
                    res = Res::Closed;
                } else if retry {
                    state.start_scan();
                }
            });
        } else {
            res = draw_recorder(ui, screen, state);
        }
    });
    res
}

fn draw_recorder(ui: &mut egui::Ui, screen: Rect, state: &mut RecordOverlayState) -> Res {
    let mut res = Res::None;
    let cw = (screen.width() - 48.0).clamp(300.0, 440.0);
    let card = Rect::from_center_size(screen.center(), vec2(cw, 332.0));
    ui.painter().rect_filled(card, 16.0, CARD);
    let inner = card.shrink2(vec2(28.0, 24.0));
    let (w, rec) = (inner.width(), state.recorder.is_some());
    let rec_ref = state.recorder.as_ref();
    let secs = rec_ref.map_or(0.0, WavRecorder::elapsed_secs);

    center_col(ui, inner, |ui| {
        lbl(ui, "Record audio", theme::bold(18.0), Color32::WHITE);
        ui.add_space(16.0);
        draw_device_picker(ui, w, state, !rec);
        ui.add_space(22.0);
        let (tr, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
        let p = ui.painter();
        let g = p.layout_no_wrap(format_elapsed(secs), theme::bold(32.0), Color32::WHITE);
        let (c, gs, dx) = (tr.center(), g.size(), if rec { 10.0 } else { 0.0 });
        let tp = pos2(c.x - gs.x / 2.0 + dx, c.y - gs.y / 2.0);
        if rec {
            p.circle_filled(pos2(tp.x - 14.0, c.y), 5.0, RED);
        }
        p.galley(tp, g, Color32::WHITE);
        lbl(ui, "Max 30:00 · 16-bit WAV", theme::regular(12.0), MUTED);
        ui.add_space(18.0);
        let sw = ((w - 92.0) / 24.0).max(4.0);
        let (mr, _) = ui.allocate_exact_size(vec2(w, 14.0), Sense::hover());
        let lvl = if rec { state.peak } else { 0.0 };
        let lit = (lvl.clamp(0.0, 1.0) * 24.0).round() as usize;
        for i in 0..24 {
            let x = mr.left() + i as f32 * (sw + 4.0);
            let seg = Rect::from_min_size(pos2(x, mr.top()), vec2(sw, mr.height()));
            let fill = match i {
                n if n >= lit => SURF,
                21.. => RED,
                17.. => theme::YELLOW,
                _ => theme::TEAL,
            };
            ui.painter().rect_filled(seg, 3.0, fill);
        }
        if let Some(err) = state.error.clone() {
            ui.add_space(10.0);
            lbl(ui, &err, theme::regular(12.0), RED_H);
        }
        ui.add_space(22.0);
        let lb = (["Close", "Cancel"][usize::from(rec)], DARK_BTN);
        let rb = [("Start recording", RED_BTN), ("Save & Upload", WHITE_BTN)][usize::from(rec)];
        let (left, right) = pill_row(ui, lb, rb);
        if left && rec {
            (state.recorder, state.peak, state.error) = (None, 0.0, None);
        } else if left {
            state.close();
            res = Res::Closed;
        } else if right && rec {
            res = state.finish().unwrap_or(Res::None);
        } else if right {
            state.error = None;
            match WavRecorder::start(state.selected.as_deref()) {
                Ok(r) => state.recorder = Some(r),
                Err(err) => state.error = Some(err),
            }
        }
    });
    res
}

fn draw_device_picker(ui: &mut egui::Ui, w: f32, state: &mut RecordOverlayState, enabled: bool) {
    let sense = [Sense::hover(), Sense::click()][usize::from(enabled)];
    let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0), sense);
    let id = Id::new("studio-record-mic-popup");
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let fill = [SURF, PILL_H][usize::from(resp.hovered() && enabled)];
    let fg = [MUTED, Color32::WHITE][usize::from(enabled)];
    ui.painter().rect_filled(r, 10.0, fill);
    let (iy, sz) = (r.top() + 11.0, vec2(18.0, 18.0));
    let lr = Rect::from_min_size(pos2(r.left() + 10.0, iy), sz);
    let rr = Rect::from_min_size(pos2(r.right() - 28.0, iy), sz);
    theme::paint_icon(ui, Icon::Mic, lr, 16.0, fg);
    let sel = state.selected.as_deref().unwrap_or("Default microphone");
    let g = widgets::ellipsized(ui, sel, theme::semibold(13.0), fg, (w - 68.0).max(40.0), 1);
    let tp = pos2(r.left() + 36.0, r.center().y - g.size().y / 2.0);
    ui.painter().galley(tp, g, fg);
    let chev = [Icon::ChevronDown, Icon::ChevronUp][usize::from(open)];
    theme::paint_icon(ui, chev, rr, 16.0, fg);
    if !enabled {
        return;
    }
    let dark = Palette::dark();
    let resp = resp.on_hover_cursor(PointingHand);
    let pop = widgets::menu_popup(&resp).id(id).width(w);
    pop.frame(widgets::menu_frame(&dark)).show(|ui| {
        ui.set_width(w - 8.0);
        for dev in &state.devices {
            let def = dev.is_default.then(|| format!("{} (Default)", dev.name));
            if widgets::menu_item(ui, &dark, None, def.as_deref().unwrap_or(&dev.name)) {
                state.selected = Some(dev.name.clone());
            }
        }
    });
}

fn center_col(ui: &mut egui::Ui, rect: Rect, add: impl FnOnce(&mut egui::Ui)) {
    let layout = Layout::top_down(Align::Center);
    add(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)));
}

fn lbl(ui: &mut egui::Ui, s: &str, font: FontId, color: Color32) {
    ui.add(egui::Label::new(RichText::new(s).font(font).color(color)).wrap());
}

fn pill_row(ui: &mut egui::Ui, l: Pill, r: Pill) -> (bool, bool) {
    let f = theme::semibold(13.0);
    let gl = ui.painter().layout_no_wrap(l.0.into(), f.clone(), l.1.2);
    let gr = ui.painter().layout_no_wrap(r.0.into(), f, r.1.2);
    let w = gl.size().x + gr.size().x + 82.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
    let layout = Layout::left_to_right(Align::Center);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    row.spacing_mut().item_spacing.x = 10.0;
    let mut draw = |(label, (base, hov, fg)): Pill, g: std::sync::Arc<egui::Galley>| {
        let (r, resp) = row.allocate_exact_size(vec2(g.size().x + 36.0, 36.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        if row.is_rect_visible(r) {
            let fill = [base, hov][usize::from(resp.hovered())];
            let (p, c, gs) = (row.painter(), r.center(), g.size());
            p.rect_filled(r, r.height() / 2.0, fill);
            p.galley(pos2(c.x - gs.x / 2.0, c.y - gs.y / 2.0), g, fg);
        }
        theme::focus_ring(&row, &resp);
        resp.on_hover_cursor(PointingHand).clicked()
    };
    (draw(l, gl), draw(r, gr))
}

fn format_elapsed(secs: f32) -> String {
    let total = secs.max(0.0).floor() as u32;
    format!("{:02}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_timer_formats_mm_ss() {
        assert_eq!(format_elapsed(-1.0), "00:00");
        assert_eq!(format_elapsed(65.9), "01:05");
        assert_eq!(format_elapsed(1800.0), "30:00");
    }

    #[test]
    fn overlay_state_opens_and_closes_cleanly() {
        let mut s = RecordOverlayState::default();
        assert!(!s.is_open());
        s.open();
        assert!(s.is_open());
        s.close();
        assert!(!s.is_open());
    }
}
