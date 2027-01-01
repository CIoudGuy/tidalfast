//! Release notes drawn with calm borderless tonal pills, inline clickable
//! `#PR` and `@handle` links, hanging bullets, nested sub-bullets, and an
//! optional two-column version browser. Used by the What's New modal and
//! update modal.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, CornerRadius, FontId, Id, Sense, Stroke, Vec2};

use crate::settings::UpdateChannel;
use crate::theme::{self, Icon, Palette};
use crate::whats_new::{
    Block, Category, Entry, Span, SpanKind, compare_label, display_date, display_date_long,
    release_channel,
};

/// Sizes of the rendering, shared by the dialog and the update popup.
#[derive(Clone, Copy)]
struct Metrics {
    body: f32,
    line: f32,
    gap: f32,
    bullet_indent: f32,
}

const ROOMY: Metrics = Metrics {
    body: 14.0,
    line: 21.5,
    gap: 8.0,
    bullet_indent: 18.0,
};

const COMPACT: Metrics = Metrics {
    body: 13.0,
    line: 19.5,
    gap: 6.0,
    bullet_indent: 16.0,
};

/// True when a custom Luna/native theme is active (as opposed to stock TIDAL
/// Dark or Light defaults).
#[inline]
fn is_themed(palette: &Palette) -> bool {
    palette.themed || crate::native_theme::is_active()
}

/// Borderless tonal pill fill lifted gently from the modal surface so pills
/// read cleanly over Default Dark, Default Light, and any custom theme without
/// needing 1px outlines.
pub(crate) fn tonal_fill(palette: &Palette, strength: f32) -> Color32 {
    tinted(palette, palette.text, strength)
}

/// The modal surface with `strength` of `tint` in it. A theme's glass has the
/// shade of what lies behind it, so there the tint goes over what shows.
fn tinted(palette: &Palette, tint: Color32, strength: f32) -> Color32 {
    let dialog = crate::native_theme::RegionKind::Dialog;
    if crate::native_theme::active().is_some_and(|nt| nt.region(dialog).has_glass()) {
        tint.gamma_multiply(strength)
    } else {
        palette.overlay.lerp_to_gamma(tint, strength)
    }
}

/// Calm blue accent for links and subtle channel cues on unthemed defaults;
/// honors the active theme's accent when a custom theme is enabled.
pub(crate) fn link_accent(palette: &Palette) -> Color32 {
    if is_themed(palette) {
        palette.accent
    } else if palette.dark {
        Color32::from_rgb(138, 176, 245)
    } else {
        Color32::from_rgb(47, 91, 191)
    }
}

/// Calm, non-neon tonal `(fill, ink)` for a release-notes section tag.
fn category_colors(palette: &Palette, _category: Category) -> (Color32, Color32) {
    let fill = tonal_fill(palette, if palette.dark { 0.065 } else { 0.055 });
    let ink = if palette.dark {
        palette.text.lerp_to_gamma(palette.secondary, 0.15)
    } else {
        palette.text
    };
    (fill, ink)
}

/// Calm, borderless `(fill, ink)` for a release channel tag (`Stable`, `Beta`, `Dev`).
pub fn channel_colors(palette: &Palette, channel: UpdateChannel) -> (Color32, Color32) {
    match channel {
        UpdateChannel::Stable => (
            tonal_fill(palette, if palette.dark { 0.06 } else { 0.05 }),
            palette.secondary,
        ),
        UpdateChannel::Beta => {
            let accent = link_accent(palette);
            let tint = accent.lerp_to_gamma(palette.text, 0.25);
            let fill = tinted(palette, tint, if palette.dark { 0.11 } else { 0.09 });
            (fill, tint)
        }
        UpdateChannel::Dev => {
            let accent = link_accent(palette);
            let fill = tinted(palette, accent, if palette.dark { 0.15 } else { 0.11 });
            (fill, accent)
        }
    }
}

/// Draws a borderless rounded tonal pill (used for versions, channels, categories).
pub fn badge_pill(ui: &mut egui::Ui, text: &str, font_size: f32, fill: Color32, ink: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::semibold(font_size), ink);
    let pad = Vec2::new(8.0, 3.0);
    let size = galley.size() + pad * 2.0;
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        ui.painter().galley(rect.min + pad, galley, ink);
    }
}

/// Draws a borderless channel tag (`Stable`, `Beta`, `Dev`).
pub fn channel_pill(ui: &mut egui::Ui, palette: &Palette, channel: UpdateChannel) {
    let (fill, ink) = channel_colors(palette, channel);
    badge_pill(ui, channel.label(), 11.0, fill, ink);
}

/// Neutral TIDAL accent on unthemed Default Dark/Light; full custom accent when
/// a custom or native theme is active.
pub(crate) fn ui_accent(palette: &Palette) -> Color32 {
    if is_themed(palette) {
        palette.accent
    } else if palette.dark {
        Color32::from_rgb(228, 228, 231)
    } else {
        palette.text
    }
}

/// Draws a borderless version tag (`v1.5.5-alpha.2` or `1.5.4 -> 1.5.5`).
pub fn version_pill(ui: &mut egui::Ui, palette: &Palette, label: &str, accent: bool) {
    let strength = if accent {
        if palette.dark { 0.095 } else { 0.08 }
    } else if palette.dark {
        0.065
    } else {
        0.055
    };
    badge_pill(ui, label, 11.5, tonal_fill(palette, strength), palette.text);
}

fn category_pill(ui: &mut egui::Ui, palette: &Palette, title: &str) {
    let category = Category::from_heading(title);
    let (fill, ink) = category_colors(palette, category);
    badge_pill(ui, title, 11.5, fill, ink);
}

fn format_for(span: &Span, palette: &Palette, metrics: Metrics) -> TextFormat {
    let (font_id, color) = if span.code {
        (FontId::monospace(metrics.body - 1.0), palette.text)
    } else if span.bold {
        (theme::semibold(metrics.body), palette.text)
    } else {
        (theme::regular(metrics.body), palette.secondary)
    };
    TextFormat {
        font_id,
        color,
        italics: span.italic && !span.code,
        line_height: Some(metrics.line),
        ..Default::default()
    }
}

fn job(spans: &[Span], palette: &Palette, metrics: Metrics) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for span in spans {
        job.append(&span.text, 0.0, format_for(span, palette, metrics));
    }
    job
}

/// Clean borderless inline link for `#PR`, `@handle`, or `Compare A...B`.
fn inline_link(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    url: &str,
    kind: SpanKind,
    metrics: Metrics,
) {
    let accent = link_accent(palette);
    let base_color = match kind {
        SpanKind::UserMention => palette.text,
        SpanKind::PrRef | SpanKind::CompareLink | SpanKind::Link | SpanKind::Plain => accent,
    };
    let font = theme::medium(metrics.body);
    let id = ui.make_persistent_id(("rn-link", label, url));
    let hovered_last = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let ink = if hovered_last && kind == SpanKind::UserMention {
        accent
    } else {
        base_color
    };
    let mut rich = egui::RichText::new(label)
        .font(font)
        .color(ink)
        .line_height(Some(metrics.line));
    if hovered_last {
        rich = rich.underline();
    }
    let response = ui
        .add(
            egui::Label::new(rich)
                .sense(Sense::click())
                .selectable(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url);
    ui.ctx().data_mut(|d| d.insert_temp(id, response.hovered()));
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

/// Splits plain text into word-sized tokens so `horizontal_wrapped` wraps
/// smoothly at word boundaries instead of pushing whole clauses to a new line.
fn word_tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (idx, ch) in text.char_indices() {
        let is_space = ch.is_whitespace();
        if idx > start && in_space && !is_space {
            out.push(&text[start..idx]);
            start = idx;
        }
        in_space = is_space;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// One paragraph or bullet's text. Lines without links render as one wrapped
/// `LayoutJob`; lines with links/PR refs/mentions wrap token-by-token so
/// interactive pills flow naturally inline.
fn line(ui: &mut egui::Ui, palette: &Palette, spans: &[Span], metrics: Metrics) {
    if spans.iter().all(|span| span.link.is_none()) {
        ui.add(
            egui::Label::new(job(spans, palette, metrics))
                .wrap()
                .selectable(false),
        );
        return;
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal_wrapped(|ui| {
            for span in spans {
                match (&span.link, span.kind) {
                    (Some(address), SpanKind::PrRef | SpanKind::UserMention) => {
                        inline_link(ui, palette, &span.text, address, span.kind, metrics);
                    }
                    (Some(address), SpanKind::CompareLink) => {
                        let label = compare_label(address).unwrap_or_else(|| span.text.clone());
                        inline_link(ui, palette, &label, address, SpanKind::CompareLink, metrics);
                    }
                    (Some(address), _) => {
                        let mut text = egui::RichText::new(&span.text)
                            .font(if span.bold {
                                theme::semibold(metrics.body)
                            } else {
                                theme::regular(metrics.body)
                            })
                            .color(link_accent(palette))
                            .line_height(Some(metrics.line))
                            .underline();
                        if span.italic {
                            text = text.italics();
                        }
                        let response = ui
                            .add(egui::Label::new(text).sense(Sense::click()).wrap())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(address.as_str());
                        if response.clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(address));
                        }
                    }
                    (None, _) => {
                        if span.code {
                            let run = job(std::slice::from_ref(span), palette, metrics);
                            ui.add(egui::Label::new(run).selectable(false));
                        } else {
                            let fmt = format_for(span, palette, metrics);
                            for token in word_tokens(&span.text) {
                                let mut token_job = LayoutJob::default();
                                token_job.append(token, 0.0, fmt.clone());
                                ui.add(egui::Label::new(token_job).selectable(false));
                            }
                        }
                    }
                }
            }
        });
    });
}

fn blocks(ui: &mut egui::Ui, palette: &Palette, blocks: &[Block], metrics: Metrics) {
    for (index, block) in blocks.iter().enumerate() {
        match block {
            Block::Heading(title) => {
                ui.add_space(if index == 0 { 0.0 } else { metrics.gap + 8.0 });
                category_pill(ui, palette, title);
                ui.add_space(metrics.gap);
            }
            Block::Paragraph(spans) => {
                line(ui, palette, spans, metrics);
                ui.add_space(metrics.gap);
            }
            Block::Bullet(spans) => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let (dot, _) = ui.allocate_exact_size(
                        Vec2::new(metrics.bullet_indent, metrics.line),
                        Sense::hover(),
                    );
                    ui.painter().circle_filled(
                        dot.left_center() + Vec2::new(5.0, 0.0),
                        2.6,
                        palette.secondary,
                    );
                    ui.vertical(|ui| line(ui, palette, spans, metrics));
                });
                ui.add_space(metrics.gap);
            }
            Block::SubBullet(spans) => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(metrics.bullet_indent);
                    let (dot, _) = ui.allocate_exact_size(
                        Vec2::new(metrics.bullet_indent, metrics.line),
                        Sense::hover(),
                    );
                    ui.painter().circle_stroke(
                        dot.left_center() + Vec2::new(5.0, 0.0),
                        2.3,
                        Stroke::new(1.2, palette.secondary),
                    );
                    ui.vertical(|ui| line(ui, palette, spans, metrics));
                });
                ui.add_space((metrics.gap - 2.0).max(4.0));
            }
        }
    }
}

/// One release's notes, roomy sizing.
pub fn show_blocks(ui: &mut egui::Ui, palette: &Palette, notes: &[Block]) {
    blocks(ui, palette, notes, ROOMY);
}

/// One release's notes, compact sizing (for nested changelog inside Update modal).
pub fn show_blocks_compact(ui: &mut egui::Ui, palette: &Palette, notes: &[Block]) {
    blocks(ui, palette, notes, COMPACT);
}

/// Two-column What's New version browser: scrollable left version rail with
/// active selection pill, vertical hairline, and right scrollable release body.
/// Gracefully stacks to a horizontal chip strip on narrow viewports.
pub fn show_version_browser(
    ui: &mut egui::Ui,
    palette: &Palette,
    entries: &[&Entry],
    selected_version: &mut String,
    max_height: f32,
) {
    if entries.is_empty() {
        return;
    }
    if !entries.iter().any(|e| e.version == *selected_version) {
        *selected_version = entries[0].version.clone();
    }
    let active = entries
        .iter()
        .copied()
        .find(|e| e.version == *selected_version)
        .unwrap_or(entries[0]);

    let avail_w = ui.available_width();
    let two_column = avail_w >= 460.0;

    if !two_column {
        // Compact horizontal version selector strip on narrow screens.
        egui::ScrollArea::horizontal()
            .id_salt("whats-new-narrow-rail")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for entry in entries {
                        let is_selected = entry.version == *selected_version;
                        let label = format!("v{}", entry.version);
                        let fill = if is_selected {
                            tonal_fill(palette, if palette.dark { 0.11 } else { 0.09 })
                        } else {
                            tonal_fill(palette, if palette.dark { 0.045 } else { 0.04 })
                        };
                        let ink = if is_selected {
                            palette.text
                        } else {
                            palette.secondary
                        };
                        let galley = ui
                            .painter()
                            .layout_no_wrap(label, theme::semibold(12.0), ink);
                        let pad = Vec2::new(10.0, 5.0);
                        let (rect, resp) =
                            ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::click());
                        ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
                        ui.painter().galley(rect.min + pad, galley, ink);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            *selected_version = entry.version.clone();
                        }
                    }
                });
            });
        ui.add_space(10.0);
        crate::autoscroll::show(
            ui,
            egui::ScrollArea::vertical()
                .id_salt(("whats-new-body", &active.version))
                .max_height((max_height - 40.0).max(120.0))
                .auto_shrink([false, false]),
            egui::Vec2b::new(false, true),
            |ui| {
                show_blocks(ui, palette, &active.blocks);
            },
        );
        return;
    }

    let rail_width = 176.0;
    let body_width = (avail_w - rail_width - 25.0).max(200.0);
    let height = max_height.max(180.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        // Left version rail
        ui.allocate_ui_with_layout(
            Vec2::new(rail_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("whats-new-version-rail")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let item_w = (rail_width - 10.0).max(100.0);
                        for entry in entries {
                            let is_selected = entry.version == *selected_version;
                            let row_h = if entry.date.is_some() { 44.0 } else { 32.0 };
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(item_w, row_h), Sense::click());
                            let hovered = resp.hovered();
                            if ui.is_rect_visible(rect) {
                                let fill = if is_selected {
                                    tonal_fill(palette, if palette.dark { 0.09 } else { 0.075 })
                                } else if hovered {
                                    tonal_fill(palette, if palette.dark { 0.045 } else { 0.04 })
                                } else {
                                    Color32::TRANSPARENT
                                };
                                ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                                // Subtle channel dot for prereleases
                                let ch = release_channel(&entry.version);
                                let title_x = rect.left() + 10.0;
                                let ver_ink = if is_selected {
                                    palette.text
                                } else {
                                    palette.secondary
                                };
                                let ver_font = if is_selected {
                                    theme::semibold(13.0)
                                } else {
                                    theme::medium(13.0)
                                };
                                let ver_galley = ui.painter().layout_no_wrap(
                                    format!("v{}", entry.version),
                                    ver_font,
                                    ver_ink,
                                );
                                let top_y = if entry.date.is_some() {
                                    rect.top() + 7.0
                                } else {
                                    rect.center().y - ver_galley.size().y * 0.5
                                };
                                ui.painter().galley(
                                    egui::pos2(title_x, top_y),
                                    ver_galley,
                                    ver_ink,
                                );
                                if ch != UpdateChannel::Stable {
                                    let (_, dot_ink) = channel_colors(palette, ch);
                                    ui.painter().circle_filled(
                                        egui::pos2(rect.right() - 10.0, top_y + 7.5),
                                        3.0,
                                        dot_ink,
                                    );
                                }
                                if let Some(date) =
                                    entry.date.as_deref().and_then(display_date_long)
                                {
                                    let date_galley = ui.painter().layout_no_wrap(
                                        date,
                                        theme::regular(11.0),
                                        palette.secondary.gamma_multiply(0.85),
                                    );
                                    ui.painter().galley(
                                        egui::pos2(title_x, rect.bottom() - 17.0),
                                        date_galley,
                                        palette.secondary.gamma_multiply(0.85),
                                    );
                                }
                            }
                            if hovered {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                *selected_version = entry.version.clone();
                            }
                        }
                    });
            },
        );

        ui.add_space(10.0);
        let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(1.0, height), Sense::hover());
        ui.painter()
            .rect_filled(sep_rect, 0.0, palette.outline.gamma_multiply(0.65));
        ui.add_space(14.0);

        // Right release notes body
        ui.allocate_ui_with_layout(
            Vec2::new(body_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                crate::autoscroll::show(
                    ui,
                    egui::ScrollArea::vertical()
                        .id_salt(("whats-new-body", &active.version))
                        .max_height(height)
                        .auto_shrink([false, false]),
                    egui::Vec2b::new(false, true),
                    |ui| {
                        ui.set_width((body_width - 10.0).max(160.0));
                        show_blocks(ui, palette, &active.blocks);
                    },
                );
            },
        );
    });
}

/// Every release, newest first: the newest open (all of them with
/// `all_open`, for the releases a person missed), older ones folded under a
/// chevron.
pub fn show_entries(ui: &mut egui::Ui, palette: &Palette, entries: &[Entry], all_open: bool) {
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            ui.add_space(14.0);
            let (line, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter()
                .rect_filled(line, 0.0, palette.outline.gamma_multiply(0.7));
            ui.add_space(14.0);
        }
        let id = Id::new(("whats-new-open", &entry.version));
        // Only a click is remembered; until then the default decides.
        let open = ui
            .data(|data| data.get_temp::<bool>(id))
            .unwrap_or(all_open || index == 0);
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            theme::paint_icon(
                ui,
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                rect,
                16.0,
                palette.secondary,
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("v{}", entry.version))
                        .font(theme::bold(20.0))
                        .color(palette.text),
                )
                .selectable(false),
            );
            if let Some(date) = entry.date.as_deref().and_then(display_date) {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(date)
                            .font(theme::regular(13.0))
                            .color(palette.secondary),
                    )
                    .selectable(false),
                );
            }
        });
        let click = ui.interact(row.response.rect, id.with("toggle"), Sense::click());
        if click.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if click.clicked() {
            ui.data_mut(|data| data.insert_temp(id, !open));
        }
        if open {
            ui.add_space(12.0);
            blocks(ui, palette, &entry.blocks, ROOMY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whats_new::parse;

    /// The pills of a dialog were mixed for the fill of a theme's glass, and
    /// were gone where the page behind gave the glass that very shade.
    #[test]
    fn a_dialogs_pills_show_over_glass_of_any_shade() {
        let candy = crate::native_theme::presets::by_id("builtin:cotton-candy").unwrap();
        let theme = crate::native_theme::resolve(candy, false, 1).unwrap();
        let palette = theme.palette;
        crate::native_theme::set(Some(std::sync::Arc::new(theme)));
        let stable = channel_colors(&palette, UpdateChannel::Stable).0;
        let dev = channel_colors(&palette, UpdateChannel::Dev).0;
        for shade in 190..=255u8 {
            let glass = Color32::from_gray(shade);
            for fill in [tonal_fill(&palette, 0.06), stable, dev] {
                let seen = glass.blend(fill);
                let step = glass.g().abs_diff(seen.g());
                assert!(step >= 6, "{fill:?} on {shade}: {seen:?}");
            }
        }
        crate::native_theme::clear();
        let plain = Palette::light();
        let flat = plain.overlay.lerp_to_gamma(plain.text, 0.06);
        assert_eq!(tonal_fill(&plain, 0.06), flat);
    }

    fn entry(version: &str, notes: &str) -> Entry {
        Entry {
            version: version.into(),
            date: Some("2026-10-14".into()),
            blocks: parse(notes).blocks,
        }
    }

    fn height(ctx: &egui::Context, palette: &Palette, entries: &[Entry], all_open: bool) -> f32 {
        let mut used = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(560.0, 1400.0),
                )),
                ..Default::default()
            },
            |ui| {
                theme::apply_local(ui, palette);
                ui.set_width(540.0);
                let top = ui.cursor().top();
                show_entries(ui, palette, entries, all_open);
                used = ui.min_rect().bottom() - top;
            },
        );
        output.textures_delta.clear();
        used
    }

    /// The newest release shows its notes, an older one stays folded until
    /// opened, in both themes.
    #[test]
    fn the_newest_release_is_open_and_older_ones_are_folded() {
        let notes = "Intro.\n\n**New**\n- **Videos.** Play them, with a long enough line to need wrapping at five hundred and forty points wide, so it takes two lines.\n";
        let entries = [entry("2.0.0", notes), entry("1.0.0", notes)];
        for palette in [Palette::dark(), Palette::light()] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            theme::apply(&ctx, &palette);
            let one = height(&ctx, &palette, &entries[..1], false);
            let folded = height(&ctx, &palette, &entries, false);
            assert!(folded > one && folded < one * 1.4, "{folded} vs {one}");

            ctx.data_mut(|data| data.insert_temp(Id::new(("whats-new-open", "1.0.0")), true));
            let open = height(&ctx, &palette, &entries, false);
            assert!(open > folded + 80.0, "{open} vs {folded}");
        }
    }

    /// Showing only the missed releases opens every one of them.
    #[test]
    fn missed_releases_are_all_expanded() {
        let notes = "**New**
- **Videos.** Play them.
";
        let entries = [entry("2.0.0", notes), entry("1.0.0", notes)];
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &palette);
        let folded = height(&ctx, &palette, &entries, false);
        let all = height(&ctx, &palette, &entries, true);
        assert!(all > folded + 40.0, "{all} vs {folded}");
        // A click on a header still folds it.
        ctx.data_mut(|data| data.insert_temp(Id::new(("whats-new-open", "1.0.0")), false));
        assert!(height(&ctx, &palette, &entries, true) < all);
    }

    /// Text and empty space keep the arrow; only the header shows the hand.
    #[test]
    fn the_hand_shows_over_a_header_only() {
        let notes = "Intro paragraph here.

**New**
- **Videos.** Play them.
";
        let entries = [entry("2.0.0", notes)];
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &palette);
        let cursor_at = |y: f32, x: f32| {
            let mut last = egui::CursorIcon::Default;
            for _ in 0..3 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560.0, 600.0),
                    )),
                    ..Default::default()
                };
                input
                    .events
                    .push(egui::Event::PointerMoved(egui::pos2(x, y)));
                let mut output = ctx.run_ui(input, |ui| {
                    theme::apply_local(ui, &palette);
                    ui.set_width(540.0);
                    show_entries(ui, &palette, &entries, false);
                    super::super::cursor::apply(ui.ctx());
                });
                output.textures_delta.clear();
                last = output.platform_output.cursor_icon;
            }
            last
        };
        // Header row at the top, intro text a little below, empty space far down.
        assert_eq!(cursor_at(14.0, 40.0), egui::CursorIcon::PointingHand);
        assert_eq!(cursor_at(65.0, 30.0), egui::CursorIcon::Default);
        assert_eq!(cursor_at(110.0, 40.0), egui::CursorIcon::Default);
        assert_eq!(cursor_at(500.0, 300.0), egui::CursorIcon::Default);
    }

    /// A link in the notes opens its address when clicked, and the notes
    /// end with the last release: no affiliation line under them.
    #[test]
    fn a_link_in_the_notes_opens_its_address() {
        let entries = [entry(
            "2.0.0",
            "**Full changelog:** https://github.com/o/r/compare/v1.0.0...v2.0.0
",
        )];
        let palette = Palette::dark();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &palette);
        let frame = |events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    theme::apply_local(ui, &palette);
                    ui.set_width(540.0);
                    show_entries(ui, &palette, &entries, false);
                },
            );
            output.textures_delta.clear();
            output.platform_output
        };
        frame(vec![]);
        let mut opened = None;
        'probe: for x in [180.0_f32, 230.0, 330.0] {
            for y in (36..120).step_by(4) {
                let pos = egui::pos2(x, y as f32);
                for pressed in [true, false] {
                    let out = frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    for command in out.commands {
                        if let egui::OutputCommand::OpenUrl(open) = command {
                            opened = Some(open.url);
                            break 'probe;
                        }
                    }
                }
            }
        }
        assert_eq!(
            opened.as_deref(),
            Some("https://github.com/o/r/compare/v1.0.0...v2.0.0")
        );
    }
}
