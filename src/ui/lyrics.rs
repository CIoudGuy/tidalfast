//! The words of the playing track, in a side panel that follows the song.

use egui::{Align, Frame, Layout, Margin, Sense};

use crate::app::App;
use crate::i18n::gettext;
use crate::luna::dom::Position;
use crate::luna::dom_anchors::keys;
use crate::model::{Action, Loadable};
use crate::theme::{self, Icon};

use super::lyrics_follow;
use super::skeleton;
use super::widgets;

const LINE_SIZE: f32 = 19.0;
const LINE_GAP: f32 = 10.0;
/// Where the line being sung sits, as a fraction of the visible lyrics from
/// the top (TIDAL: a quarter).
const SUNG_LINE_AT: f32 = super::lyrics_follow::LINE_REST_AT;

/// A drag over lyric lines a plugin made selectable (`user-select: text`,
/// copy-lyrics): line and character where it was pressed, and where the
/// pointer is now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Selecting {
    anchor: (usize, usize),
    focus: (usize, usize),
}

impl Selecting {
    /// The selected characters of line `index` (`len` characters long).
    fn range(&self, index: usize, len: usize) -> Option<(usize, usize)> {
        let (a, b) = if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        };
        if index < a.0 || index > b.0 {
            return None;
        }
        let from = if index == a.0 { a.1 } else { 0 };
        let to = if index == b.0 { b.1 } else { len };
        (to > from).then_some((from, to))
    }
}

/// The UTF-16 offset (the DOM's) of character `chars` in `text`.
fn utf16_at(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

/// The highlight behind characters `from..to` of `galley` drawn at `at`,
/// one box per row, as a browser paints `::selection`; `xf` is the line's
/// scale.
fn selection_shapes(
    galley: &egui::Galley,
    at: egui::Pos2,
    (from, to): (usize, usize),
    fill: egui::Color32,
    xf: Option<egui::emath::TSTransform>,
) -> Vec<egui::Shape> {
    use egui::epaint::text::CharIndex;
    let mut out = Vec::new();
    let mut start = 0;
    for row in &galley.rows {
        let len = row.char_count_excluding_newline().0;
        let (a, b) = (from.max(start), to.min(start + len));
        if b > a {
            let x0 = row.pos.x + row.x_offset(CharIndex(a - start));
            let x1 = row.pos.x + row.x_offset(CharIndex(b - start));
            let rect =
                egui::Rect::from_x_y_ranges(x0.min(x1)..=x0.max(x1), row.min_y()..=row.max_y())
                    .translate(at.to_vec2());
            let mut shape = egui::Shape::rect_filled(rect, 0.0, fill);
            if let Some(xf) = xf {
                shape.transform(xf);
            }
            out.push(shape);
        }
        start += row.char_count_including_newline().0;
    }
    out
}

fn blend(from: egui::Color32, to: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    egui::Color32::from(egui::Rgba::from(from) * (1.0 - t) + egui::Rgba::from(to) * t)
}

#[derive(Clone, Debug, PartialEq)]
struct LyricsCacheKey {
    uri: String,
    synced: bool,
    line_count: usize,
    width_q: u32,
    font_q: u32,
    ppp_bits: u32,
    fonts: super::font_stamp::FontStamp,
}

#[derive(Clone)]
struct CachedLyricLine {
    text_hash: u64,
    text_len: usize,
    galley: std::sync::Arc<egui::Galley>,
    rtl: bool,
}

/// Per-view cache of wrapped lyric line galleys laid out with
/// [`egui::Color32::PLACEHOLDER`] so color and opacity animations paint
/// without re-shaping text every frame.
#[derive(Clone, Default)]
pub(super) struct LyricsGalleyCache {
    key: Option<LyricsCacheKey>,
    lines: Vec<Option<CachedLyricLine>>,
}

#[cfg(test)]
thread_local! {
    static TEST_LYRICS_SHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn hash_lyric_text(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl LyricsGalleyCache {
    pub(super) fn take(ctx: &egui::Context, id: egui::Id) -> Self {
        ctx.data_mut(|d| d.remove_temp::<Self>(id).unwrap_or_default())
    }

    pub(super) fn store(self, ctx: &egui::Context, id: egui::Id) {
        ctx.data_mut(|d| d.insert_temp(id, self));
    }

    pub(super) fn prepare(
        &mut self,
        ctx: &egui::Context,
        uri: &str,
        synced: bool,
        line_count: usize,
        wrap_width: f32,
        font: &egui::FontId,
    ) {
        let width_q = (wrap_width * 4.0).round().max(0.0) as u32;
        let font_q = (font.size * 100.0).round().max(0.0) as u32;
        let ppp_bits = ctx.pixels_per_point().to_bits();
        let fonts = super::font_stamp::FontStamp::current(ctx);
        let matches = self.key.as_ref().is_some_and(|k| {
            k.uri == uri
                && k.synced == synced
                && k.line_count == line_count
                && k.width_q == width_q
                && k.font_q == font_q
                && k.ppp_bits == ppp_bits
                && k.fonts == fonts
        });
        if !matches {
            self.key = Some(LyricsCacheKey {
                uri: uri.to_string(),
                synced,
                line_count,
                width_q,
                font_q,
                ppp_bits,
                fonts,
            });
            self.lines.clear();
            self.lines.resize(line_count, None);
        }
    }

    fn ensure_line(
        &mut self,
        painter: &egui::Painter,
        index: usize,
        text: &str,
        font: &egui::FontId,
        wrap_width: f32,
    ) -> &CachedLyricLine {
        if index >= self.lines.len() {
            self.lines.resize(index + 1, None);
        }
        let text_hash = hash_lyric_text(text);
        let text_len = text.len();
        let hit = self.lines[index]
            .as_ref()
            .is_some_and(|c| c.text_hash == text_hash && c.text_len == text_len);
        if !hit {
            #[cfg(test)]
            TEST_LYRICS_SHAPES.with(|c| c.set(c.get() + 1));
            let rtl = crate::bidi::is_rtl(text);
            let galley = crate::bidi::layout(
                painter,
                text,
                font.clone(),
                egui::Color32::PLACEHOLDER,
                wrap_width,
                usize::MAX,
                None,
            );
            self.lines[index] = Some(CachedLyricLine {
                text_hash,
                text_len,
                galley,
                rtl,
            });
        }
        self.lines[index].as_ref().expect("lyric galley populated")
    }

    pub(super) fn line(
        &mut self,
        painter: &egui::Painter,
        index: usize,
        text: &str,
        font: &egui::FontId,
        wrap_width: f32,
    ) -> (std::sync::Arc<egui::Galley>, bool) {
        let slot = self.ensure_line(painter, index, text, font, wrap_width);
        (std::sync::Arc::clone(&slot.galley), slot.rtl)
    }

    pub(super) fn ensure_height(
        &mut self,
        painter: &egui::Painter,
        index: usize,
        text: &str,
        font: &egui::FontId,
        wrap_width: f32,
    ) -> f32 {
        self.ensure_line(painter, index, text, font, wrap_width)
            .galley
            .size()
            .y
    }

    pub(super) fn get(&self, index: usize) -> Option<&std::sync::Arc<egui::Galley>> {
        self.lines
            .get(index)
            .and_then(|slot| slot.as_ref())
            .map(|slot| &slot.galley)
    }
}

/// Draws a cached placeholder-colored lyric `galley` at `rect` with `color`,
/// scaled by `style` around the middle of the reading start edge and faded by
/// `style.opacity * extra`.
fn paint_line_colored(
    ui: &egui::Ui,
    rect: egui::Rect,
    galley: std::sync::Arc<egui::Galley>,
    color: egui::Color32,
    style: lyrics_follow::LineStyle,
    rtl: bool,
    extra: f32,
) {
    let origin = egui::pos2(
        if rtl { rect.right() } else { rect.left() },
        rect.center().y,
    );
    let mut shape = egui::Shape::Text(
        egui::epaint::TextShape::new(crate::bidi::galley_pos(rect, &galley), galley, color)
            .with_opacity_factor((style.opacity * extra).clamp(0.0, 1.0)),
    );
    if style.scale != 1.0 {
        shape.transform(egui::emath::TSTransform::new(
            origin.to_vec2() * (1.0 - style.scale),
            style.scale,
        ));
    }
    ui.painter().add(shape);
}

pub fn side_panel(app: &mut App, ui: &mut egui::Ui) {
    let on = super::on_region::beside_page(&app.palette);
    super::on_region::with(app, ui, on, beside);
}

fn beside(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let fit = super::yielding_panel(
        ui.ctx(),
        "lyrics-panel",
        theme::SIDE_PANEL_MIN_WIDTH..=640.0,
        app.settings.lyrics_width,
        ui.available_width() - super::topbar::least_width(ui.ctx()),
    );
    let native = crate::native_theme::active();
    let frame_fill = if let Some(nt) = native.as_deref() {
        let reg = nt.region(crate::native_theme::RegionKind::Queue);
        if reg.has_fill || reg.has_glass() {
            egui::Color32::TRANSPARENT
        } else {
            palette.panel
        }
    } else {
        palette.panel
    };
    let margin = Margin::symmetric(12, 12);
    let mut native_painted = false;
    let panel = egui::Panel::right("lyrics-panel")
        .resizable(true)
        .default_size(app.settings.lyrics_width)
        .size_range(fit.range.clone())
        .show_separator_line(false)
        .frame(Frame::new().fill(frame_fill).inner_margin(margin));
    let response = panel.show(ui, |ui| {
        if let Some(nt) = native.as_deref() {
            let full = ui.max_rect() + margin;
            native_painted = crate::native_theme::paint::paint_region_bg(
                ui,
                full,
                egui::CornerRadius::ZERO,
                crate::native_theme::RegionKind::Queue,
                nt,
            );
        }
        let window_controls = super::window_controls_reservation(
            ui.ctx(),
            false,
            app.show_lyrics_panel,
            ui.available_width(),
        );
        ui.add_space(window_controls.lyrics_top);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            theme::text(
                ui,
                gettext(app.locale, "Lyrics"),
                theme::bold(18.0),
                palette.text,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::icon_button(
                    ui,
                    Icon::X,
                    18.0,
                    palette.secondary,
                    palette.text,
                    &gettext(app.locale, "Close"),
                )
                .clicked()
                {
                    app.actions.push(Action::ToggleLyricsPanel);
                }
                if theme::icon_button(
                    ui,
                    Icon::Expand,
                    18.0,
                    palette.secondary,
                    palette.text,
                    &gettext(app.locale, "Full screen lyrics"),
                )
                .clicked()
                {
                    app.actions.push(Action::SetLyricsFullscreen(true));
                }
            });
        });
        ui.add_space(8.0);
        contents(app, ui);
    });
    let edge = response.response.rect;
    if let Some(nt) = native.as_deref() {
        let queue = crate::native_theme::RegionKind::Queue;
        let edged = nt.edge_of(queue).is_said();
        if !(native_painted && edged) {
            let own = egui::Stroke::new(1.0, palette.hairline());
            let stroke = nt.edge_of(queue).stroke(own);
            ui.painter()
                .vline(edge.left() + stroke.width * 0.5, edge.y_range(), stroke);
        }
    }
    let current_width = edge.width();
    if (app.settings.lyrics_width - current_width).abs() > 1.0
        && super::panel_width_chosen(ui.ctx(), "lyrics-panel", &fit)
    {
        app.settings.lyrics_width = current_width;
        app.actions.push(Action::SettingsChanged);
    }
}

fn contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a track to see its lyrics."),
        );
        return;
    };
    let heard = app.lyrics_position_ms(&now);
    let following = app.lyrics_following;
    let lyrics = match app.shown_lyrics() {
        Loadable::NotLoaded | Loadable::Loading => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Tidalfast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                skeleton::lines(ui, &palette, 8, 44.0, 24.0, false);
            }
            return;
        }
        Loadable::Failed(error) => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Tidalfast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            let message = failure_message(app.locale, error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.secondary);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.request_lyrics();
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics,
    };

    let active = lyrics.active_line(heard);
    if now.playing {
        wake_for_next_line(ui.ctx(), lyrics, heard);
    }
    let scope = egui::Id::new(("lyrics-panel-follow", &now.uri));
    let height = ui.available_height();
    let mut target = None;
    let mut seek = None;
    let synced = lyrics.synced;
    // The line being sung is in the full text colour (white in the dark
    // theme, as in TIDAL) at full size; every other line is quieter and a
    // little smaller, easing between the two as in TIDAL.
    let quiet = palette.text.gamma_multiply(0.7);
    let mut scroll_area = egui::ScrollArea::vertical()
        .id_salt("lyrics-scroll")
        .auto_shrink([false, false]);
    if let Some(offset) = lyrics_follow::offset(ui.ctx(), scope) {
        scroll_area = scroll_area.vertical_scroll_offset(offset);
    }
    let prev_scroll_style = super::apply_scrollbar_theme(ui);
    let scroll = crate::autoscroll::show(ui, scroll_area, egui::Vec2b::new(false, true), |ui| {
        if let Some(prev) = &prev_scroll_style {
            *ui.style_mut() = (**prev).clone();
        }
        let origin = ui.cursor().top();
        let wrap_width = ui.available_width();
        let font = theme::semibold(LINE_SIZE);
        let cache_id = egui::Id::new("lyrics-galley-cache-panel");
        let mut cache = LyricsGalleyCache::take(ui.ctx(), cache_id);
        cache.prepare(
            ui.ctx(),
            &now.uri,
            lyrics.synced,
            lyrics.lines.len(),
            wrap_width,
            &font,
        );
        ui.add_space(12.0);
        for (index, line) in lyrics.lines.iter().enumerate() {
            let is_active = active == Some(index);
            let style = if lyrics.synced {
                lyrics_follow::line_style(ui.ctx(), scope, index, is_active)
            } else {
                lyrics_follow::LineStyle::settled(true)
            };
            let dim = if lyrics.synced {
                lyrics_follow::blur_dimming(ui.ctx(), scope, index, active, following)
            } else {
                1.0
            };
            let color = if lyrics.synced {
                blend(quiet, palette.text, style.lit())
            } else {
                quiet
            };
            // A timed line with no words is the band playing on.
            let text = if line.text.is_empty() && lyrics.synced {
                "\u{266a}"
            } else {
                line.text.as_str()
            };
            let sense = if lyrics.synced {
                Sense::click()
            } else {
                Sense::hover()
            };
            let (galley, rtl) = cache.line(ui.painter(), index, text, &font, wrap_width);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(wrap_width, galley.size().y), sense);
            if ui.is_rect_visible(rect) {
                paint_line_colored(ui, rect, galley, color, style, rtl, dim);
            }
            crate::autoscroll::row(ui, &response);
            if lyrics.synced
                && response.clicked()
                && let Some(at_ms) = line.at_ms
            {
                seek = Some(at_ms);
            }
            if is_active {
                target = Some(rect.top() - origin - height * SUNG_LINE_AT);
            }
            ui.add_space(LINE_GAP);
        }
        cache.store(ui.ctx(), cache_id);
        // Before the first line there is nothing to highlight, so the
        // panel sits at the top rather than wherever it was left.
        if lyrics.synced && active.is_none() {
            target = Some(0.0);
        }
        // Words without timing can only be followed by the clock: sit
        // at the part of the text the song is probably at.
        if !lyrics.synced && now.duration_ms > 0 {
            let fraction =
                (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
            let content = ui.min_rect();
            target = Some(content.height() * fraction as f32 - height / 2.0);
        }
        // Room for the last line to rise to where a sung line sits.
        ui.add_space((height * (1.0 - SUNG_LINE_AT)).max(60.0));
    });
    if let Some(prev) = prev_scroll_style {
        *ui.style_mut() = (*prev).clone();
    }
    if let Some(at_ms) = seek {
        app.actions.push(Action::Seek(at_ms));
        app.lyrics_following = true;
    }
    crate::autoscroll::lyrics(ui, scroll.id);
    // Scrolling by hand means the reader wants to look elsewhere; the Sync
    // Lyrics button picks the song back up.
    let pointer_scrolling = ui.rect_contains_pointer(scroll.inner_rect)
        && ui.input(|input| input.smooth_scroll_delta.y != 0.0);
    if pointer_scrolling {
        app.lyrics_following = false;
    }
    let max = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
    let verdict = lyrics_follow::after(
        ui.ctx(),
        scope,
        scroll.id,
        app.lyrics_following,
        scroll.state.offset.y,
        target,
        max,
    );
    if verdict.paused_by_hand {
        app.lyrics_following = false;
    }
    if lyrics_follow::sync_button(
        ui,
        scroll.inner_rect,
        &gettext(app.locale, "Sync Lyrics"),
        synced && !app.lyrics_following,
    ) {
        app.lyrics_following = true;
    }
}

/// The words beside the cover in the now-playing view's Lyrics tab: big
/// bold lines, the sung one white and the rest faded, scrolling smoothly.
pub(super) fn fullscreen_contents(app: &mut App, ui: &mut egui::Ui) {
    let palette = super::now_playing::ink(ui.ctx()).palette;
    let Some(now) = app.now_playing() else {
        widgets::empty_state(
            ui,
            &palette,
            Icon::Mic,
            &gettext(app.locale, "Nothing playing"),
            &gettext(app.locale, "Play a track to see its lyrics."),
        );
        return;
    };
    let heard = app.lyrics_position_ms(&now);
    let lyrics_following = app.lyrics_following;
    let lyrics = match app.shown_lyrics() {
        Loadable::NotLoaded | Loadable::Loading => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Tidalfast will reconnect automatically when your connection returns.",
                    ),
                );
            } else {
                skeleton::lines(ui, &palette, 8, 56.0, 36.0, true);
            }
            return;
        }
        Loadable::Failed(error) => {
            if !app.network_reachable {
                widgets::empty_state(
                    ui,
                    &palette,
                    Icon::WifiOff,
                    &gettext(app.locale, "You're offline"),
                    &gettext(
                        app.locale,
                        "Tidalfast will reconnect automatically when your connection returns.",
                    ),
                );
                return;
            }
            let message = failure_message(app.locale, error);
            ui.add_space(8.0);
            theme::text(ui, message, theme::regular(13.0), palette.text);
            ui.add_space(8.0);
            if theme::pill_button(ui, &palette, &gettext(app.locale, "Try again"), false).clicked()
            {
                app.actions.push(Action::RetryLyrics);
            }
            return;
        }
        Loadable::Loaded(None) => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Mic,
                &gettext(app.locale, "No lyrics"),
                &gettext(app.locale, "No lyrics found for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) if lyrics.instrumental => {
            widgets::empty_state(
                ui,
                &palette,
                Icon::Music,
                &gettext(app.locale, "Instrumental"),
                &gettext(app.locale, "No timed lyrics for this track."),
            );
            return;
        }
        Loadable::Loaded(Some(lyrics)) => lyrics,
    };

    let active = lyrics.active_line(heard);
    let synced = lyrics.synced;
    let viewport = ui.available_rect_before_wrap();
    let scope = egui::Id::new(("fullscreen-lyrics-follow", &now.uri));
    // A drag selecting text is not a scroll by hand.
    let selecting_text = ui
        .data(|d| d.get_temp::<Option<Selecting>>(scope.with("selecting")))
        .flatten()
        .is_some();
    let manual_scroll = ui.rect_contains_pointer(viewport)
        && ui.input(|input| {
            input.smooth_scroll_delta.y != 0.0
                || (input.pointer.primary_down()
                    && input.pointer.delta().y != 0.0
                    && !selecting_text)
        });
    let following = lyrics_following && !manual_scroll;
    let mut target = None;
    let mut seek = None;
    // TIDAL: 40 points across a 740-point column.
    let size = (ui.available_width() * 0.054).clamp(28.0, 42.0);
    // All lines keep the same font metrics so highlighting cannot rewrap the
    // words; the current one is drawn full size and opaque, the rest a
    // little smaller and fainter, easing between the two (see
    // `lyrics_follow`).
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let mut scroll_area = egui::ScrollArea::vertical()
        .id_salt(("fullscreen-lyrics-scroll", &now.uri))
        .auto_shrink([false, false]);
    if let Some(offset) = lyrics_follow::offset(ui.ctx(), scope) {
        scroll_area = scroll_area.vertical_scroll_offset(offset);
    }
    // A plugin scrolled the lyrics box (`scrollTo` on
    // `[data-test=now-playing-lyrics]`, as lyrics plugins that place the sung
    // line themselves do): the view goes there, and that is not the reader
    // scrolling by hand.
    let plugin_top = super::plugin_dom::take_scroll_top(keys::LYRICS);
    if let Some(top) = plugin_top {
        scroll_area = scroll_area.vertical_scroll_offset(top);
    }
    // A plugin's `mask-image` on the lyrics box fades what it holds.
    let mask = super::plugin_dom::on()
        .then(|| super::plugin_dom::mask_image(keys::LYRICS))
        .flatten()
        .map(|m| {
            (
                m,
                ui.ctx()
                    .graphics_mut(|g| g.entry(ui.layer_id()).next_idx().0),
            )
        });
    let scroll = scroll_area.show(ui, |ui| {
        let origin = ui.cursor().top();
        let wrap_width = ui.available_width();
        let font = theme::bold(size);
        let cache_id = egui::Id::new("lyrics-galley-cache-fullscreen");
        let mut cache = LyricsGalleyCache::take(ui.ctx(), cache_id);
        cache.prepare(
            ui.ctx(),
            &now.uri,
            lyrics.synced,
            lyrics.lines.len(),
            wrap_width,
            &font,
        );
        // Room for the first line to sit where a sung line sits, and for
        // the last to rise to it.
        let (padding, below) = if lyrics.synced {
            (
                (viewport.height() * SUNG_LINE_AT).max(12.0),
                viewport.height() * (1.0 - SUNG_LINE_AT),
            )
        } else {
            (12.0, 60.0)
        };
        ui.add_space(padding);
        // A drag selecting lines a plugin made selectable.
        let selecting_id = scope.with("selecting");
        let mut selecting: Option<Selecting> = ui.data(|d| d.get_temp(selecting_id)).flatten();
        let (pointer, pressed, down, released) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
            )
        });
        // The selectable lines drawn: index, rect, key, text, length.
        let mut selectable_lines: Vec<(usize, egui::Rect, String, String, usize)> = Vec::new();
        // Luna: lyrics plugins (radiant-lyrics) may hide TIDAL's lines and
        // draw their own in the container.
        let luna = super::plugin_dom::on();
        let native_hidden = luna && super::plugin_dom::hidden(keys::LYRICS);
        if luna {
            super::plugin_slots::inline(ui, keys::LYRICS_CONTAINER, Position::Prepend);
            super::plugin_slots::inline(ui, keys::LYRICS, Position::Prepend);
            super::plugin_slots::inline(ui, keys::LYRICS_VIEWPORT, Position::Prepend);
            super::plugin_slots::inline(ui, keys::LYRICS_CONTENT, Position::Prepend);
            super::plugin_slots::inline(ui, keys::LYRICS_LINES, Position::Prepend);
        }
        for (index, line) in lyrics.lines.iter().enumerate() {
            let line_key = luna.then(|| keys::lyric(index));
            let is_active = active == Some(index);
            // A line a plugin hides (or whose box it hides) is not drawn but
            // stays in the document, as in a browser: dropped, the rule that
            // hides it would stop matching and it would be back next frame.
            if native_hidden || line_key.as_deref().is_some_and(super::plugin_dom::hidden) {
                super::plugin_dom::note(|f| {
                    if let Some(np) = f.now_playing.as_mut() {
                        np.lines.push(crate::luna::dom_anchors::LyricLine {
                            text: line.text.clone(),
                            current: is_active,
                            rect: None,
                        });
                    }
                });
                continue;
            }
            let style = if lyrics.synced {
                lyrics_follow::line_style(ui.ctx(), scope, index, is_active)
            } else {
                lyrics_follow::LineStyle::settled(true)
            };
            let dim = if lyrics.synced {
                lyrics_follow::blur_dimming(ui.ctx(), scope, index, active, following)
            } else {
                1.0
            };
            let color = palette.text;
            // A timed line with no words is the band playing on.
            let text = if line.text.is_empty() && lyrics.synced {
                "\u{266a}"
            } else {
                line.text.as_str()
            };
            let selectable = line_key
                .as_deref()
                .is_some_and(super::plugin_dom::selectable);
            // A selectable line takes the drag (it selects, not scrolls).
            let sense = match (lyrics.synced, selectable) {
                (_, true) => Sense::click_and_drag(),
                (true, false) => Sense::click(),
                (false, false) => Sense::hover(),
            };
            // Translators and romanizers rewrite a line's text.
            let text = match &line_key {
                Some(key) => super::plugin_dom::text(key, text),
                None => std::borrow::Cow::Borrowed(text),
            };
            let color = line_key
                .as_deref()
                .and_then(super::plugin_dom::color)
                .unwrap_or(color);
            let (galley, rtl) = cache.line(ui.painter(), index, text.as_ref(), &font, wrap_width);
            let center = ui.cursor().top() + galley.size().y * 0.5;
            let edge = ((center - viewport.top()).min(viewport.bottom() - center) / (size * 2.0))
                .clamp(0.0, 1.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(wrap_width, galley.size().y), sense);
            if let Some(key) = line_key.as_deref().filter(|_| selectable) {
                let at = crate::bidi::galley_pos(rect, &galley);
                let anchor_x = if rtl { rect.right() } else { rect.left() };
                let origin = egui::pos2(anchor_x, rect.center().y);
                let len = galley
                    .rows
                    .iter()
                    .map(|r| r.char_count_including_newline().0)
                    .sum::<usize>();
                // Where in the text a point is: the line's scale undone.
                let char_at = |p: egui::Pos2| {
                    let p = origin + (p - origin) / style.scale.max(0.01);
                    galley.cursor_from_pos(p - at).index.0.min(len)
                };
                // The line and the gap under it: a press or drag there
                // lands in this line's text, nearest the pointer.
                let band = |p: egui::Pos2| {
                    p.y >= rect.top() && p.y < rect.bottom() + lyrics_follow::LINE_GAP
                };
                if let Some(p) = pointer {
                    let below = egui::pos2(rect.right(), rect.bottom() + lyrics_follow::LINE_GAP);
                    if pressed
                        && ui.rect_contains_pointer(egui::Rect::from_min_max(rect.min, below))
                    {
                        let c = char_at(p);
                        selecting = Some(Selecting {
                            anchor: (index, c),
                            focus: (index, c),
                        });
                        super::plugin_dom::text_point(key, utf16_at(text.as_ref(), c));
                    } else if let Some(sel) = selecting.as_mut()
                        && band(p)
                    {
                        sel.focus = (index, char_at(p));
                    }
                }
                if let Some(range) = selecting.and_then(|s| s.range(index, len)) {
                    let (fill, _) = super::plugin_dom::selection_colors(key);
                    let fill = fill.unwrap_or(ui.visuals().selection.bg_fill);
                    let opacity =
                        (style.opacity * dim * edge * edge * (3.0 - 2.0 * edge)).clamp(0.0, 1.0);
                    let xf = (style.scale != 1.0).then(|| {
                        egui::emath::TSTransform::new(
                            origin.to_vec2() * (1.0 - style.scale),
                            style.scale,
                        )
                    });
                    ui.painter().extend(selection_shapes(
                        &galley,
                        at,
                        range,
                        fill.gamma_multiply(opacity),
                        xf,
                    ));
                }
                selectable_lines.push((index, rect, key.to_string(), text.to_string(), len));
            }
            if ui.is_rect_visible(rect) {
                paint_line_colored(
                    ui,
                    rect,
                    galley,
                    color,
                    style,
                    rtl,
                    dim * edge * edge * (3.0 - 2.0 * edge),
                );
            }
            if lyrics.synced
                && response.clicked()
                && let Some(at_ms) = line.at_ms
            {
                seek = Some(at_ms);
            }
            if is_active {
                target = Some(rect.top() - origin - viewport.height() * SUNG_LINE_AT);
            }
            if let Some(key) = &line_key {
                let shown = ui.clip_rect().intersects(rect);
                super::plugin_dom::note(|f| {
                    if let Some(np) = f.now_playing.as_mut() {
                        np.lines.push(crate::luna::dom_anchors::LyricLine {
                            text: line.text.clone(),
                            current: is_active,
                            rect: shown.then(|| super::plugin_dom::rect(rect)).flatten(),
                        });
                    }
                });
                super::plugin_dom::host_clicks(ui, key, &response);
                super::plugin_slots::inline(ui, key, Position::Append);
                super::plugin_slots::inline(ui, key, Position::After);
            }
            ui.add_space(lyrics_follow::LINE_GAP);
        }
        cache.store(ui.ctx(), cache_id);
        // Past the first or last selectable line the drag reaches its
        // start or end, as in a browser.
        if let (Some(sel), Some(p)) = (selecting.as_mut(), pointer)
            && let (Some(first), Some(last)) = (selectable_lines.first(), selectable_lines.last())
        {
            if p.y < first.1.top() {
                sel.focus = (first.0, 0);
            } else if p.y >= last.1.bottom() + lyrics_follow::LINE_GAP {
                sel.focus = (last.0, last.4);
            }
        }
        if let Some(sel) = selecting {
            if released {
                // The release tells plugins where the drag ended.
                if let Some((_, _, key, text, _)) =
                    selectable_lines.iter().find(|l| l.0 == sel.focus.0)
                {
                    super::plugin_dom::text_point(key, utf16_at(text, sel.focus.1));
                }
            }
            if down {
                ui.ctx().request_repaint();
            }
        }
        // The highlight shows while the button is held.
        let keep = selecting.filter(|_| down && !selectable_lines.is_empty());
        ui.data_mut(|d| d.insert_temp(selecting_id, keep));
        // Before the first line there is nothing to highlight, so the
        // panel sits at the top rather than wherever it was left.
        if lyrics.synced && active.is_none() {
            target = Some(0.0);
        }
        if luna {
            super::plugin_dom::note(|f| {
                if let Some(np) = f.now_playing.as_mut() {
                    np.lyrics_rect = super::plugin_dom::rect(viewport);
                    np.synced = lyrics.synced;
                }
            });
            super::plugin_slots::inline(ui, keys::LYRICS_LINES, Position::Append);
            super::plugin_slots::inline(ui, keys::LYRICS_CONTENT, Position::Append);
            super::plugin_slots::inline(ui, keys::LYRICS_VIEWPORT, Position::Append);
            super::plugin_slots::inline(ui, keys::LYRICS, Position::Append);
            super::plugin_slots::inline(ui, keys::LYRICS_CONTAINER, Position::Append);
        }
        // Words without timing can only be followed by the clock: sit
        // at the part of the text the song is probably at.
        if !lyrics.synced && now.duration_ms > 0 {
            let fraction =
                (f64::from(now.position_ms) / f64::from(now.duration_ms)).clamp(0.0, 1.0);
            let content = ui.min_rect();
            target = Some(content.height() * fraction as f32 - viewport.height() / 2.0);
        }
        ui.add_space(below.max(60.0));
    });
    if now.playing {
        wake_for_next_line(ui.ctx(), lyrics, heard);
    }
    if let Some(at_ms) = seek {
        app.actions.push(Action::Seek(at_ms));
        app.actions.push(Action::FollowLyrics);
    }
    // Scrolling by hand means the reader wants to look elsewhere; the Sync
    // Lyrics button picks the song back up.
    let max = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
    super::plugin_dom::note(|f| {
        if let Some(np) = f.now_playing.as_mut() {
            np.lyrics_scroll = Some([
                scroll.state.offset.y,
                scroll.content_size.y.max(scroll.inner_rect.height()),
            ]);
        }
    });
    if let Some((mask, from)) = mask {
        super::plugin_slots::apply_mask(ui.ctx(), ui.layer_id(), from, viewport, &mask);
    }
    let verdict = lyrics_follow::after(
        ui.ctx(),
        scope,
        scroll.id,
        following && plugin_top.is_none(),
        scroll.state.offset.y,
        target,
        max,
    );
    if (manual_scroll || verdict.paused_by_hand) && app.lyrics_following {
        app.actions.push(Action::PauseLyricsFollow);
    }
    let wide_enough = ui.ctx().content_rect().width() >= lyrics_follow::SYNC_MIN_WIDTH;
    let sync_shown = synced && !app.lyrics_following && wide_enough;
    let mut sync_clicked = lyrics_follow::sync_button(
        ui,
        viewport,
        &gettext(app.locale, "Sync Lyrics"),
        sync_shown,
    );
    // Luna: `button[data-test=lyrics-sync-button]`, its rect and clicks both
    // ways.
    if super::plugin_dom::on() {
        let sync_rect = sync_shown
            .then(|| {
                ui.ctx()
                    .read_response(egui::Id::new("lyrics-sync-button").with("hit"))
            })
            .flatten()
            .and_then(|response| super::plugin_dom::rect(response.rect));
        super::plugin_dom::note(|f| {
            if let Some(np) = f.now_playing.as_mut() {
                np.sync_rect = sync_rect;
            }
        });
        if sync_clicked {
            super::plugin_dom::send(
                crate::luna::dom::DomTarget::Host(keys::LYRICS_SYNC.into()),
                "click",
                serde_json::json!({}),
            );
        }
        sync_clicked |= super::plugin_dom::take_click(keys::LYRICS_SYNC);
    }
    if sync_clicked {
        app.actions.push(Action::FollowLyrics);
    }
}

/// Wakes the interface just after the next line starts, so the highlight
/// moves at the line's own time and not at the next clock tick.
pub(super) fn wake_for_next_line(ctx: &egui::Context, lyrics: &crate::lyrics::Lyrics, heard: u32) {
    if crate::theme::unseen(ctx) {
        return;
    }
    if let Some(wait) = lyrics.until_next_line(heard) {
        // egui takes a frame off a timed request: this puts it back, or the
        // frames in between would all ask again.
        crate::theme::repaint_after(ctx, std::time::Duration::from_millis(u64::from(wait) + 2));
    }
}

/// What a failed lookup says: a plain sentence for a busy or unreachable
/// lyrics service, the technical detail only for anything else.
pub(crate) fn failure_message(locale: crate::i18n::Locale, error: &str) -> String {
    if error == crate::lyrics::BUSY {
        gettext(
            locale,
            "The lyrics service is busy right now. Try again in a moment.",
        )
        .into_owned()
    } else if error == crate::lyrics::UNREACHABLE {
        gettext(
            locale,
            "Couldn't reach the lyrics service. Check your connection and try again.",
        )
        .into_owned()
    } else {
        gettext(
            locale,
            // Translators: Keep {error} unchanged. It is the original failure detail.
            "Couldn't fetch the lyrics: {error}",
        )
        .replace("{error}", error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass for the next line comes when it starts, not a frame early,
    /// which would only ask for another.
    #[test]
    fn the_next_line_is_not_woken_for_early() {
        let lyrics = crate::lyrics::Lyrics {
            synced: true,
            lines: vec![crate::lyrics::Line {
                at_ms: Some(5_000),
                text: "Next".into(),
            }],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut due = std::time::Duration::ZERO;
        // egui asks for a frame of its own after the first.
        for _ in 0..3 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                wake_for_next_line(ui.ctx(), &lyrics, 4_000);
            });
            due = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            output.textures_delta.clear();
        }
        assert!(due >= std::time::Duration::from_millis(1_000), "{due:?}");
    }

    /// A drag from line 1 into line 3 selects the end of line 1, all of
    /// line 2 and the start of line 3, whichever way it went.
    #[test]
    fn a_drag_selects_from_the_press_to_the_pointer_across_lines() {
        let down = Selecting {
            anchor: (1, 4),
            focus: (3, 2),
        };
        let up = Selecting {
            anchor: (3, 2),
            focus: (1, 4),
        };
        for sel in [down, up] {
            assert_eq!(sel.range(0, 10), None);
            assert_eq!(sel.range(1, 10), Some((4, 10)));
            assert_eq!(sel.range(2, 7), Some((0, 7)));
            assert_eq!(sel.range(3, 9), Some((0, 2)));
            assert_eq!(sel.range(4, 9), None);
        }
        // Pressed and not moved: nothing.
        let still = Selecting {
            anchor: (2, 3),
            focus: (2, 3),
        };
        assert_eq!(still.range(2, 9), None);
        // The DOM counts UTF-16 units.
        assert_eq!(utf16_at("a\u{1F600}b", 2), 3);
    }

    /// The highlight is a box behind the selected characters of each row of
    /// a wrapped line, in the `::selection` colour.
    #[test]
    fn the_highlight_covers_the_selected_characters_of_each_row() {
        let ctx = egui::Context::default();
        let mut count = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.painter().layout(
                "Some flowers never get to bloom".into(),
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
                130.0,
            );
            assert!(galley.rows.len() >= 2, "wraps");
            let first = galley.rows[0].char_count_including_newline().0;
            let fill = egui::Color32::from_rgb(0x48, 0x00, 0x3c);
            let shapes =
                selection_shapes(&galley, egui::pos2(10.0, 20.0), (2, first + 3), fill, None);
            let rects: Vec<egui::Rect> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                    _ => None,
                })
                .collect();
            assert_eq!(rects.len(), 2, "{rects:?}");
            let row0 = &galley.rows[0];
            let x2 = 10.0 + row0.pos.x + row0.x_offset(egui::epaint::text::CharIndex(2));
            assert!((rects[0].left() - x2).abs() < 0.5, "{rects:?}");
            assert!(rects[1].top() >= rects[0].bottom() - 0.5, "{rects:?}");
            assert!((rects[1].left() - 10.0).abs() < 0.5, "{rects:?}");
            count = rects.len();
        });
        out.textures_delta.clear();
        assert_eq!(count, 2);
    }

    #[test]
    fn fullscreen_lyrics_shows_offline_state_when_unloaded_offline() {
        let root = crate::paths::unique_test_dir("lyrics-fullscreen-offline");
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
        app.settings.offline_mode = true;
        app.network_reachable = false;
        app.local.track = Some(crate::tidal_engine::LocalTrack {
            uri: "tidal:track:99".into(),
            title: "Song".into(),
            artists: Vec::new(),
            album: String::new(),
            album_artist: None,
            art_url: None,
            art_small_url: None,
            duration_ms: 180_000,
            album_uri: None,
            isrc: None,
            track_number: None,
            disc_number: None,
        });
        app.local.playback = crate::tidal_engine::Playback::Playing;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| fullscreen_contents(&mut app, ui),
        );
        out.textures_delta.clear();
        let has_offline = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t) => t.galley.text() == "You're offline",
            _ => false,
        });
        assert!(
            has_offline,
            "expected offline state in fullscreen lyrics when unloaded offline"
        );
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An app playing a song with three timed lines.
    fn app_with_lyrics(root: &std::path::Path) -> App {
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
        app.palette = theme::Palette::light();
        app.local.track = Some(crate::tidal_engine::LocalTrack {
            uri: "tidal:track:101".into(),
            title: "Song".into(),
            artists: Vec::new(),
            album: String::new(),
            album_artist: None,
            art_url: None,
            art_small_url: None,
            duration_ms: 180_000,
            album_uri: None,
            isrc: None,
            track_number: None,
            disc_number: None,
        });
        app.local.playback = crate::tidal_engine::Playback::Playing;
        app.lyrics_uri = Some("tidal:track:101".into());
        app.lyrics = Loadable::Loaded(Some(crate::lyrics::Lyrics {
            synced: true,
            lines: vec![
                crate::lyrics::Line {
                    at_ms: Some(0),
                    text: "First line of the song".into(),
                },
                crate::lyrics::Line {
                    at_ms: Some(4_000),
                    text: "Second line of the song".into(),
                },
                crate::lyrics::Line {
                    at_ms: Some(8_000),
                    text: "Third line of the song".into(),
                },
            ],
            ..Default::default()
        }));
        app
    }

    /// The lyrics laid out once are laid out again when the font texture is
    /// made anew: after a switch from dark to light, and once so many
    /// letters were drawn that egui starts it over. They kept pointing at
    /// where their letters had been, and other letters showed in their
    /// place until the next song.
    #[test]
    fn lyrics_show_their_own_letters_once_the_font_texture_is_new() {
        let root = crate::paths::unique_test_dir("lyrics-own-letters");
        let mut app = app_with_lyrics(&root);
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &theme::Palette::dark());
        let places = |galley: &egui::Galley| -> Vec<egui::Pos2> {
            galley
                .rows
                .iter()
                .flat_map(|row| row.visuals.mesh.vertices.iter().map(|v| v.uv))
                .collect()
        };
        let mut frame = |what: &str| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(420.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    // The rest of the app draws other letters first, so the
                    // lyrics' lie elsewhere in each texture.
                    ui.label(what);
                    contents(&mut app, ui);
                },
            );
            out.textures_delta.clear();
            let lines: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text().contains("line of the song") => {
                        Some(std::sync::Arc::clone(&t.galley))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(lines.len(), 3, "{what}");
            for line in lines {
                let now = ctx.fonts_mut(|f| f.layout_job((*line.job).clone()));
                assert_eq!(places(&line), places(&now), "{what}: {}", line.text());
            }
        };
        for _ in 0..3 {
            frame("dark");
        }
        theme::apply(&ctx, &theme::Palette::light());
        for _ in 0..3 {
            frame("light");
        }
        let mut size = 200.0;
        while ctx.fonts(|f| f.font_atlas_fill_ratio()) <= 0.8 {
            ctx.fonts_mut(|f| {
                let all = ('!'..='~').collect();
                f.layout_no_wrap(all, egui::FontId::proportional(size), egui::Color32::WHITE)
            });
            size += 1.0;
        }
        for _ in 0..3 {
            frame("a full texture");
        }
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lyrics_galley_cache_reuses_galleys_and_respects_colors() {
        let root = crate::paths::unique_test_dir("lyrics-galley-cache");
        let mut app = app_with_lyrics(&root);
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let run_panel = |app: &mut App, width: f32| {
            TEST_LYRICS_SHAPES.with(|c| c.set(0));
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(width, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| contents(app, ui),
            );
            out.textures_delta.clear();
            (TEST_LYRICS_SHAPES.with(std::cell::Cell::get), out.shapes)
        };

        let (first_shapes, shapes) = run_panel(&mut app, 420.0);
        assert_eq!(first_shapes, 3);
        let painted_lines: Vec<_> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("line of the song") => {
                    Some(t.fallback_color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(painted_lines.len(), 3);
        for color in painted_lines {
            assert_ne!(color, egui::Color32::PLACEHOLDER);
            assert_ne!(color, egui::Color32::WHITE);
        }

        // Settle ScrollArea if its scrollbar changed width on frame 2, then
        // verify repeated steady-state frames do zero reshaping.
        let _ = run_panel(&mut app, 420.0);
        let (steady_shapes, _) = run_panel(&mut app, 420.0);
        assert_eq!(steady_shapes, 0);

        // Changing width invalidates and reshapes once, then hits cache again.
        let (resized_shapes, _) = run_panel(&mut app, 320.0);
        assert_eq!(resized_shapes, 3);
        let _ = run_panel(&mut app, 320.0);
        let (after_resize_shapes, _) = run_panel(&mut app, 320.0);
        assert_eq!(after_resize_shapes, 0);

        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(&root);
    }
}
