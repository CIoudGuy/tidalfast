//! Navigation arrows, search, and the account menu above every page.

use std::sync::Arc;

use egui::{Align, CornerRadius, Galley, Layout, Sense, Vec2, pos2, vec2};

use crate::api::models::pick_image;
use crate::app::App;
use crate::i18n::gettext;
use crate::luna::dom::Position;
use crate::luna::dom_anchors::keys;
use crate::model::{Action, BackgroundActivity, Page};
use crate::theme::{self, Icon, Palette};

/// The gap the bar keeps between everything it lays out.
/// The field's widening on focus: quicker than a tab switch.
const SEARCH_GROW_SECONDS: f32 = 0.1;
const ITEM_SPACING: f32 = 8.0;
/// The top-right settings gear chip (`36x36` in TIDAL 2.49.0), and the icon in
/// each of the controls beside it.
const AVATAR_SIZE: f32 = 36.0;
const ICON_BUTTON_ICON: f32 = 19.0;
/// `theme::icon_button` pads its icon by 12 px.
const ICON_BUTTON_SIZE: f32 = ICON_BUTTON_ICON + 12.0;
const SPINNER_SIZE: f32 = 15.0;
/// A badge is as tall as its text plus this, and as wide as its text plus
/// the padding its own label needs.
const BADGE_PADDING_Y: f32 = 12.0;
/// The text starts 24 px in; leave 8 px after it to match the space before
/// the icon.
const UPDATE_BADGE_PADDING: f32 = 32.0;
/// The width the search field aims for, the most it ever takes, and the
/// least it shrinks to before the badges give up their labels instead.
const SEARCH_IDEAL: f32 = 280.0;
const SEARCH_MAX: f32 = 280.0;
/// How much wider the field grows while it has focus (TIDAL: 280 to 400).
const SEARCH_FOCUS_GROWTH: f32 = 120.0;
/// TIDAL's header padding: 16 on the left, 12 on the right, 16 between
/// the search field and the avatar.
const HEADER_LEFT: f32 = 16.0;
const HEADER_RIGHT: f32 = 12.0;
const HEADER_GAP: f32 = 16.0;
const SEARCH_FLOOR: f32 = 130.0;
// After the badges collapse, a right panel can leave less than 130 points.
// Keep the original 80-point minimum inside the page's own toolbar.
const SEARCH_MIN: f32 = 80.0;
/// Everything at the right end whose width never changes: the page padding,
/// the avatar, the gap the account menu leaves, the three icon buttons, and
/// the spacing between them. The cursor stops at the left edge of the last
/// button, so this counts three gaps, not four. The spinner and the badges
/// are measured on top of it because they come and go.
const RIGHT_CONTROLS_WIDTH: f32 = HEADER_RIGHT + AVATAR_SIZE + HEADER_GAP;

/// Where TIDAL's own menu sends people, and the colours of its Log out and
/// TidaLuna's Luna Settings rows.
const ACCOUNT_URL: &str = "https://account.tidal.com";
const SUPPORT_URL: &str = "https://tidal.com/help";
const TERMS_URL: &str = "https://tidal.com/terms";
const PRIVACY_URL: &str = "https://tidal.com/privacy";
const MARKETPLACE_URL: &str = "https://tidal.com/terms-marketplace";
const LOG_OUT_COLOR: egui::Color32 = egui::Color32::from_rgb(0xff, 0x42, 0x42);
const LUNA_COLOR: egui::Color32 = egui::Color32::from_rgb(0x33, 0xff, 0xee);

/// What precedes the field until the bar has drawn once: the page padding,
/// the back and forward buttons and the gaps after them.
const LEAD_GUESS: f32 = HEADER_LEFT + 70.0 + ITEM_SPACING;
/// A badge collapsed to its icon: a square as tall as its 12.5 pt label.
const BADGE_CHIP: f32 = 15.0 + BADGE_PADDING_Y;

fn lead_id() -> egui::Id {
    egui::Id::new("topbar-lead")
}

/// The narrowest the bar, and so the page under it, can be before its
/// controls run into each other: the narrowest field, with the spinner and
/// both badges as icons. Counting them even while they are away keeps the
/// panels and the window from changing width as they come and go.
pub fn least_width(ctx: &egui::Context) -> f32 {
    let lead = ctx
        .data(|data| data.get_temp(lead_id()))
        .unwrap_or(LEAD_GUESS);
    least_width_after(lead)
}

fn least_width_after(lead: f32) -> f32 {
    lead + SEARCH_MIN
        + RIGHT_CONTROLS_WIDTH
        + SPINNER_SIZE
        + ITEM_SPACING
        + 2.0 * (ITEM_SPACING + BADGE_CHIP)
}

/// How the top bar divides itself for one window width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TopbarFit {
    /// How wide the search field may be.
    search: f32,
    /// Whether the badges have the room to spell themselves out.
    labels: bool,
}

/// Divide the bar. The search field keeps the half it has always had, but
/// never so much that the right end has to reach over it, and the badges
/// fall back to their icons before the field shrinks past reading size.
///
/// `labelled` and `icons` are what the badges ask for with and without their
/// text, each already including the spacing that precedes it.
fn topbar_fit(room: f32, controls: f32, labelled: f32, icons: f32) -> TopbarFit {
    // SEARCH_IDEAL is above SEARCH_FLOOR, so the clamp below is well ordered.
    let ideal = (room * 0.5).clamp(SEARCH_IDEAL, SEARCH_MAX);
    let labels = room - controls - labelled >= SEARCH_FLOOR;
    let badges = if labels { labelled } else { icons };
    TopbarFit {
        search: (room - controls - badges).clamp(SEARCH_MIN, ideal),
        labels,
    }
}

/// What a badge asks of the bar, including the spacing before it.
fn badge_width(galley: Option<&Arc<Galley>>, padding: f32, labels: bool) -> f32 {
    galley.map_or(0.0, |galley| {
        ITEM_SPACING
            + if labels {
                galley.size().x + padding
            } else {
                galley.size().y + BADGE_PADDING_Y
            }
    })
}

/// A pill at the right end of the bar: an icon with its label, or the icon
/// alone once the bar is too narrow to spare the room for words.
fn badge(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    galley: Arc<Galley>,
    padding: f32,
    labels: bool,
) -> egui::Response {
    let height = galley.size().y + BADGE_PADDING_Y;
    let size = if labels {
        vec2(galley.size().x + padding, height)
    } else {
        Vec2::splat(height)
    };
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // Collapsed to its icon the badge has no text on screen, so its label
    // reaches a screen reader as the widget's name.
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), galley.text())
    });
    let accent = super::release_notes::ui_accent(palette);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(14), accent.gamma_multiply(0.16));
    let icon_center = if labels {
        pos2(rect.left() + 14.0, rect.center().y)
    } else {
        rect.center()
    };
    icon.image(accent, 13.0).paint_at(
        ui,
        egui::Rect::from_center_size(icon_center, Vec2::splat(13.0)),
    );
    if labels {
        ui.painter().galley(
            pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0),
            galley,
            accent,
        );
    }
    response
}

const TOPBAR: crate::native_theme::RegionKind = crate::native_theme::RegionKind::Topbar;

pub fn show(app: &mut App, ui: &mut egui::Ui) -> Option<super::theme_layout::HeaderTab> {
    let width = ui.available_width();
    // A collapsed sidebar stays as the icon rail, so the window's left
    // controls still sit over it, not over this bar.
    let window_controls =
        super::window_controls_reservation(ui.ctx(), false, app.show_lyrics_panel, width);
    // Where the titlebar used to be: the bar grows upwards into that space and
    // its empty parts drag the window.
    let inset = theme::titlebar_inset(ui.ctx());
    let content_height = theme::top_bar_height() + inset;
    // A theme's header tab over the page (Snusehunden, Lunallena): only the
    // window controls' row stays here; [`show_tab`] draws the tab over the
    // page once it is drawn.
    if let Some(tab) = header_tab(ui.ctx(), &window_controls) {
        // TIDAL's header lies over the page (`position: fixed`), and `#main`
        // keeps its room whatever a theme makes of the header.
        let spacing = ui.spacing().item_spacing.y;
        ui.add_space(window_controls.topbar_top + content_height + spacing);
        return Some(tab);
    }
    if crate::window::custom_titlebar() && !super::titlebar::visible(ui.ctx()) {
        super::titlebar_drag(
            ui,
            egui::Rect::from_min_size(
                ui.cursor().min,
                vec2(width, content_height + window_controls.topbar_top),
            ),
        );
    }
    // Balance the visible Windows header, including the gap below the
    // control row.
    let top_padding = 0.0;
    ui.add_space(window_controls.topbar_top + top_padding);
    // TIDAL's header: 56 tall, padding 14 12 10 16, so the 36-point
    // controls centre 30 points down.
    ui.add_space(4.0);
    // The bar keeps its height whatever plugins put in it: TIDAL's header
    // is 56 tall and a taller element (the audio-visualizer's 48-point
    // panel) overflows it rather than pushing the page down.
    let size = vec2(width, content_height - top_padding - 4.0);
    let bar = egui::Rect::from_min_size(ui.cursor().min, size);
    // A theme's margins and paddings move the header's controls off
    // TIDAL's place (the cotton candy family's `#mainHeader > * {
    // margin-top: 2em }`, Blur's padded content area). TIDAL's header lies
    // over the page (`position: fixed`), so the moved controls are drawn
    // over it, and the page keeps the header's room.
    // A page a theme lays under the header (Tidalify's) is drawn after
    // the header: the header goes over it, as when it is moved.
    let native = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Topbar);
    let native_glass = native.as_ref().is_some_and(|nt| nt.region.has_glass());
    let flow = if native.is_some() {
        None
    } else {
        super::plugin_dom::theme_layout(ui.ctx()).map(|l| l.flow)
    };
    let shift = flow.map_or(0.0, |f| f.header);
    let page_under = flow.is_some_and(|f| f.page_under_header(f32::INFINITY) > 0.0);
    let has_glass =
        native_glass || (native.is_none() && super::plugin_dom::has_backdrop(keys::HEADER));
    if shift == 0.0 && !page_under && !has_glass {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(Layout::left_to_right(Align::Center)),
        );
        super::on_region::show(app, &mut child, TOPBAR, |app, ui| {
            bar_contents(app, ui, width, &window_controls, None);
        });
    } else {
        let moved = bar.translate(vec2(0.0, shift));
        let mut clip = ui.clip_rect();
        if shift < 0.0 {
            clip.min.y = clip
                .min
                .y
                .min(header_box(moved).top())
                .max(ui.ctx().content_rect().top());
        }
        egui::Area::new(egui::Id::new("theme-header-moved"))
            .order(egui::Order::Middle)
            .fixed_pos(moved.min)
            .constrain(false)
            .show(&ui.ctx().clone(), |area| {
                area.set_clip_rect(clip);
                let mut child = area.new_child(
                    egui::UiBuilder::new()
                        .max_rect(moved)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                super::on_region::show(app, &mut child, TOPBAR, |app, ui| {
                    bar_contents(app, ui, width, &window_controls, None);
                });
            });
    }
    ui.advance_cursor_after_rect(bar);
    None
}

/// TIDAL's header is 56 tall from the top of the page: the 4 points the
/// controls are pushed down are part of its box, so a theme's fill for it
/// leaves no strip of the page's portrait above the bar.
pub(crate) fn header_box(controls: egui::Rect) -> egui::Rect {
    let mut bar = controls;
    bar.min.y -= 4.0;
    bar
}

/// The bar's controls in `ui`: navigation, search, account, badges.
/// `width` is the whole bar's.
fn bar_contents(
    app: &mut App,
    ui: &mut egui::Ui,
    width: f32,
    window_controls: &super::WindowControlsReservation,
    header: Option<egui::Rect>,
) {
    let palette = app.palette;
    let locale = app.locale;
    // In a theme's tab the tab is the header's box, painted by the tab.
    super::plugin_dom::note(|f| {
        f.shell.header = super::plugin_dom::rect(header.unwrap_or(ui.max_rect()));
    });
    if header.is_none() {
        if let Some(nt) = super::plugin_dom::native_shell(crate::native_theme::RegionKind::Topbar) {
            let boxed = header_box(ui.max_rect());
            let painted = crate::native_theme::paint::paint_region(
                ui,
                boxed,
                CornerRadius::ZERO,
                crate::native_theme::RegionKind::Topbar,
                &nt.region,
                nt.edge,
            );
            // A line the theme gives this bar is there without a fill too.
            let own_line = crate::native_theme::active()
                .and_then(|t| t.edges)
                .is_some_and(|e| e.topbar.is_some());
            if !painted && own_line {
                nt.edge.paint(ui.painter(), boxed, CornerRadius::ZERO);
            } else if !painted && nt.region.has_glass() {
                let stroke = nt.edge.stroke(egui::Stroke::NONE);
                ui.painter()
                    .hline(boxed.x_range(), boxed.bottom() - stroke.width * 0.5, stroke);
            }
            super::plugin_dom::paint_over_native(ui, keys::HEADER, boxed, CornerRadius::ZERO);
        } else {
            // `#mainHeader` as a theme draws it over the page's top: its own
            // background (Giorgeous' dark glass band, TidalCustomTheme's pink,
            // spinny-cover's 30 % over its layer behind the page) over its
            // backdrop filter, its `::before` (Blur's glass band) and borders.
            // Its first box's top margin moved the controls, not the box (the
            // cotton candy family's `#mainHeader > * { margin-top: 2em }`), and
            // a height of its own is the box's (Cotton Candy Nights' `2em`).
            let mut boxed = header_box(ui.max_rect());
            let inner = super::plugin_dom::margins(keys::HEADER_BAR)[0].unwrap_or(0.0);
            boxed = boxed.translate(Vec2::new(0.0, -inner));
            if let Some(height) = super::plugin_dom::own_height(keys::HEADER) {
                boxed.max.y = boxed.min.y + height;
            }
            super::plugin_dom::paint_part(
                ui,
                keys::HEADER,
                boxed,
                CornerRadius::ZERO,
                egui::Color32::TRANSPARENT,
            );
        }
    }
    ui.add_space(HEADER_LEFT);
    ui.spacing_mut().item_spacing.x = ITEM_SPACING;
    let arrows_left = ui.cursor().left();
    // Arrows a plugin hid are left out or keep their room empty, as in
    // TIDAL.
    // A theme's `transform: translate()` on the pill moves it and keeps its
    // room (the cotton candy family lifts it out of the window).
    let shift = super::plugin_dom::anchor_look(keys::NAV_ARROWS).map_or(Vec2::ZERO, |l| l.moved());
    let (back, forward) = super::plugin_dom::anchored(ui, keys::NAV_ARROWS, |ui| {
        moved(ui, shift, |ui| {
            nav_arrows(
                ui,
                &palette,
                app.can_go_back(),
                app.can_go_forward(),
                &gettext(locale, "Back"),
                &gettext(locale, "Forward"),
            )
        })
    })
    .unwrap_or_default();
    if back {
        app.actions.push(Action::Back);
    }
    if forward {
        app.actions.push(Action::Forward);
    }
    if super::plugin_dom::on() {
        let arrows = egui::Rect::from_x_y_ranges(
            arrows_left..=ui.cursor().left(),
            ui.max_rect().center().y - 18.0..=ui.max_rect().center().y + 18.0,
        );
        super::plugin_dom::note(|f| f.shell.nav_arrows = super::plugin_dom::rect(arrows));
        // TIDAL's arrows have `margin-right: auto`: what plugins put after
        // them sits at the bar's right end, beside the search field
        // (below), unless an element's own auto margin keeps it here.
        let split = super::plugin_slots::auto_margin_split(keys::NAV_ARROWS, Position::After);
        super::plugin_slots::inline_range(ui, keys::NAV_ARROWS, Position::After, 0..split);
    }

    // The badges sit at the right end but grow with their text, so
    // measure them here, before the search field takes its share.
    let update = app.update.clone().filter(|u| {
        !app.is_update_skipped(&u.version)
            || !matches!(app.update_download, crate::updates::DownloadState::Idle)
    });
    let update_galley = update.as_ref().map(|update| {
        let label = match &app.update_download {
            crate::updates::DownloadState::Ready(_) => gettext(locale, "Update ready").into_owned(),
            crate::updates::DownloadState::Downloading { received, total } => {
                if *total > 0 {
                    let pct = ((*received as f64 / *total as f64) * 100.0).clamp(0.0, 100.0);
                    format!("Downloading {pct:.0}%")
                } else {
                    gettext(locale, "Downloading update…").into_owned()
                }
            }
            crate::updates::DownloadState::Failed(_) => "Update failed".to_owned(),
            _ => {
                // Translators: {version} is a version number such as 1.2.0.
                gettext(locale, "Update to {version}").replace("{version}", &update.version)
            }
        };
        let accent = super::release_notes::ui_accent(&palette);
        ui.painter()
            .layout_no_wrap(label, theme::medium(12.5), accent)
    });
    // Ask once, so the bar reserves room for exactly the spinner it
    // then draws.
    let activity = app.background_activity();
    let busy = activity.is_some();
    let badges = |labels: bool| badge_width(update_galley.as_ref(), UPDATE_BADGE_PADDING, labels);
    let controls = RIGHT_CONTROLS_WIDTH
        + if !app.network_reachable {
            ICON_BUTTON_SIZE + 4.0
        } else {
            0.0
        }
        + if busy {
            SPINNER_SIZE + ITEM_SPACING
        } else {
            0.0
        };

    let search_room = (ui.available_width() - window_controls.topbar_width).max(0.0);
    // What sits before the field: the page padding, the navigation
    // buttons, and any window buttons. The panels beside the page
    // keep room for it (`least_width`).
    let lead = width - ui.available_width() + window_controls.topbar_width;
    ui.ctx().data_mut(|data| data.insert_temp(lead_id(), lead));
    let fit = topbar_fit(search_room, controls, badges(true), badges(false));
    let id = egui::Id::new("global-search");
    // TIDAL's field widens from 280 to 400 while it has focus.
    // A press in the dropdown (a right-click that opens a menu)
    // takes the focus off the field, but the dropdown, as wide as
    // the field, stays as it was while it is open.
    let focused = ui.memory(|memory| memory.has_focus(id)) || app.search.dropdown;
    let grow = ui.ctx().animate_bool_with_time(
        id.with("grow"),
        focused,
        crate::motion::seconds(ui.ctx(), SEARCH_GROW_SECONDS),
    );
    let search_width = egui::lerp(
        fit.search..=(fit.search + SEARCH_FOCUS_GROWTH).min(search_room - controls),
        grow,
    )
    .max(fit.search);

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(window_controls.topbar_width);
        ui.add_space(HEADER_RIGHT);
        // The account button a plugin hid is left out or keeps its room
        // empty, as in TIDAL.
        // A theme's `transform: translate()` on the account button or its
        // box moves it and keeps its room (the cotton candy family's
        // `translateX(var(--profbuff))`).
        let shift = shell_shift(&[keys::PROFILE_CONTAINER, keys::PROFILE]);
        super::plugin_dom::anchored(ui, keys::PROFILE, |ui| {
            moved(ui, shift, |ui| account_button(app, ui))
        });
        super::plugin_slots::inline(ui, keys::HEADER, Position::Append);
        ui.add_space(HEADER_GAP - ITEM_SPACING);
        let before = app.search.query.clone();
        let selected = egui::TextEdit::load_state(ui.ctx(), id)
            .and_then(|state| state.cursor.char_range())
            .is_some_and(|range| !range.is_empty());
        super::search::navigate(app, ui.ctx(), ui.memory(|memory| memory.has_focus(id)));
        // A search field a plugin hid is left out or keeps its room empty,
        // as in TIDAL.
        let search_shown = super::plugin_dom::shown(keys::SEARCH_FIELD);
        let field = |ui: &mut egui::Ui| {
            super::widgets::header_search_field(
                ui,
                &palette,
                app.locale,
                id,
                &mut app.search.query,
                &gettext(locale, "Search"),
                search_width,
            )
        };
        // A theme's `transform: translate()` on the field or its wrapper
        // moves it and keeps its room (the cotton candy family's
        // `translateX(var(--searchbuf))`, 70 points left in a 2137-point
        // window).
        let shift = shell_shift(&[keys::SEARCH, keys::SEARCH_FIELD]);
        let response = match search_shown {
            super::plugin_dom::Shown::Drawn => moved(ui, shift, field),
            super::plugin_dom::Shown::Invisible => {
                ui.scope(|ui| {
                    ui.set_invisible();
                    moved(ui, shift, field)
                })
                .inner
            }
            super::plugin_dom::Shown::Gone => ui.allocate_exact_size(Vec2::ZERO, Sense::hover()).1,
        };
        if search_shown != super::plugin_dom::Shown::Gone {
            super::plugin_dom::note_focus_widget(id, keys::SEARCH_INPUT, true);
        }
        // The field's box is its pill (TIDAL's `div._container_f1be359`,
        // 280 x 36), not the text box inside it.
        let pill = super::widgets::search_pill(ui.ctx(), id).unwrap_or(response.rect);
        super::plugin_dom::note(|f| {
            f.shell.search = (search_shown != super::plugin_dom::Shown::Gone)
                .then_some(pill)
                .and_then(super::plugin_dom::rect);
            f.shell.search_text.clone_from(&app.search.query);
        });
        if app.search.focus_requested {
            app.search.focus_requested = false;
            response.request_focus();
            let chars = app.search.query.chars().count();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(chars),
                )));
            state.store(ui.ctx(), id);
            ui.ctx().request_repaint();
        }
        // As TIDAL's: typing shows suggestions in a dropdown over the
        // page; only Enter (or a pick from the dropdown) leaves it.
        if app.search.query != before {
            // Typing over a selection, or emptying the field, starts a
            // new query rather than editing the last one.
            if selected || app.search.query.is_empty() {
                app.actions.push(Action::EndSearchRun);
            }
            app.search.typed_at = Some(std::time::Instant::now());
            app.search.dropdown = true;
            app.search.highlight = None;
        }
        app.search.enter_taken = false;
        super::search::dropdown(app, ui, &response);
        if response.lost_focus()
            && !app.search.enter_taken
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
        {
            let query = app.search.query.clone();
            app.actions.push(Action::Search(query));
        }
        if response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            response.surrender_focus();
        }
        // What plugins put between the arrows and the field, on the
        // field's side of the free space (the audio-visualizer's panel).
        if super::plugin_dom::on() {
            let split = super::plugin_slots::auto_margin_split(keys::NAV_ARROWS, Position::After);
            super::plugin_slots::inline_range(
                ui,
                keys::NAV_ARROWS,
                Position::After,
                split..usize::MAX,
            );
        }
        if !app.network_reachable {
            ui.add_space(4.0);
            let (rect, response) =
                ui.allocate_exact_size(Vec2::splat(ICON_BUTTON_SIZE), Sense::hover());
            if ui.is_rect_visible(rect) {
                let fill = if response.hovered() {
                    if palette.dark {
                        egui::Color32::from_rgb(38, 110, 205)
                    } else {
                        egui::Color32::from_rgb(66, 133, 244)
                    }
                } else if palette.dark {
                    egui::Color32::from_rgb(28, 92, 178)
                } else {
                    egui::Color32::from_rgb(41, 121, 255)
                };
                ui.painter().circle_filled(rect.center(), 14.5, fill);
                theme::paint_icon(
                    ui,
                    Icon::WifiOff,
                    rect,
                    ICON_BUTTON_ICON,
                    egui::Color32::WHITE,
                );
            }
            response.on_hover_text(if app.settings.offline_mode {
                gettext(
                    locale,
                    "Offline mode is on. Turn it off in Settings or with Go online.",
                )
            } else {
                gettext(
                    locale,
                    "Tidalfast is offline. Reconnecting automatically when connection returns.",
                )
            });
        }
        // A quiet spinner once the app has been at something in the
        // background for a while, long enough that fast requests
        // never flash it.
        if let Some(activity) = activity {
            let hint = match activity {
                BackgroundActivity::Library => gettext(locale, "Updating My Collection…"),
                BackgroundActivity::Updates => gettext(locale, "Checking for updates…"),
                BackgroundActivity::Tidal => gettext(locale, "Waiting for TIDAL…"),
            };
            theme::spinner(ui, SPINNER_SIZE, palette.secondary).on_hover_text(hint.as_ref());
        }
        // A newer release. Most people never visit a releases page,
        // so the app says so, quietly, until they do.
        if let (Some(galley), Some(update)) = (update_galley, update) {
            let (badge_icon, hover) = match &app.update_download {
                crate::updates::DownloadState::Ready(_) => (
                    Icon::CircleCheck,
                    format!(
                        "Tidalfast {} is ready. Click to restart and install.",
                        update.version
                    ),
                ),
                crate::updates::DownloadState::Downloading { received, total } => {
                    let msg = if *total > 0 {
                        let mb_done = *received as f64 / 1_000_000.0;
                        let mb_all = *total as f64 / 1_000_000.0;
                        format!(
                            "Downloading v{} ({mb_done:.1} / {mb_all:.1} MB)",
                            update.version
                        )
                    } else {
                        format!("Downloading Tidalfast {}...", update.version)
                    };
                    (Icon::Download, msg)
                }
                crate::updates::DownloadState::Failed(_) => (
                    Icon::CircleAlert,
                    "Update download failed. Click to retry.".to_owned(),
                ),
                _ => (
                    Icon::Download,
                    // Translators: {version} is a version number such as 1.2.0.
                    gettext(locale, "Version {version} is available.")
                        .replace("{version}", &update.version),
                ),
            };
            if badge(
                ui,
                &palette,
                badge_icon,
                galley,
                UPDATE_BADGE_PADDING,
                fit.labels,
            )
            .on_hover_text(hover)
            .clicked()
            {
                app.actions.push(Action::ShowUpdate);
            }
        }
    });
}

/// The header tab a theme asks for, where Tidalfast can draw one: with
/// the window's own title bar (no controls or drag strip in the bar).
fn header_tab(
    ctx: &egui::Context,
    window_controls: &super::WindowControlsReservation,
) -> Option<super::theme_layout::HeaderTab> {
    if crate::native_theme::is_active()
        || window_controls.topbar_width > 0.0
        || theme::titlebar_inset(ctx) > 0.0
        || (crate::window::custom_titlebar() && !super::titlebar::visible(ctx))
    {
        return None;
    }
    super::plugin_dom::theme_layout(ctx)?.header
}

/// How far the tab is pulled up now: the theme's `margin-top`, eased over
/// 0.4 s as both themes write when their `:hover` rule changes it.
fn tab_margin(ctx: &egui::Context, tab: &super::theme_layout::HeaderTab) -> f32 {
    ctx.animate_value_with_time(
        egui::Id::new("theme-header-tab").with("margin"),
        tab.margin_top,
        crate::motion::seconds(ctx, 0.4),
    )
}

/// A theme's header tab over the top of `page`, drawn after the page: its
/// glass and border, the controls inside it at the opacity the theme gives
/// them, and only its part below the page's top. The theme's `:hover`
/// rules slide it down and show the controls under the pointer; the move
/// and the fade are eased (0.4 s and 0.3 s, as both themes write).
pub fn show_tab(
    app: &mut App,
    ui: &mut egui::Ui,
    tab: super::theme_layout::HeaderTab,
    page: egui::Rect,
) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new("theme-header-tab");
    let margin = tab_margin(&ctx, &tab);
    // The header's box (`#mainHeader > *`, Lunallena's `opacity: 0`) or
    // the controls in it.
    let shown = super::plugin_dom::opacity(keys::HEADER_BAR)
        .or_else(|| super::plugin_dom::opacity(keys::SEARCH))
        .or_else(|| super::plugin_dom::opacity(keys::NAV_ARROWS))
        .unwrap_or(1.0);
    let shown =
        ctx.animate_value_with_time(id.with("shown"), shown, crate::motion::seconds(&ctx, 0.3));
    // TIDAL's header box holds its 32-point bar (`._container_cb5cbe4`)
    // inside a theme's border round its padding.
    let [border_top, border_right, border_bottom, border_left] =
        super::plugin_dom::box_border(keys::HEADER).map_or([0.0; 4], |(sides, ..)| sides);
    let content = super::theme_layout::HEADER_BAR_HEIGHT + border_top + border_bottom;
    let rect = super::theme_layout::HeaderTab {
        margin_top: margin,
        ..tab
    }
    .rect(page, ctx.content_rect(), content);
    let visible = rect.intersect(page);
    if visible.height() <= 0.0 || visible.width() <= 0.0 {
        return;
    }
    // Over the page, under menus and popups.
    egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(&ctx, |ui| {
            ui.set_clip_rect(visible);
            ui.set_min_size(rect.size());
            let key = keys::HEADER;
            super::plugin_dom::paint_part(ui, key, rect, tab.radius, egui::Color32::TRANSPARENT);
            super::plugin_dom::float_host(key, visible);
            let inner = tab.content(rect);
            let inner = egui::Rect::from_min_max(
                inner.min + egui::vec2(border_left, border_top),
                inner.max - egui::vec2(border_right, border_bottom),
            );
            let mut bar = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            bar.set_clip_rect(visible);
            bar.multiply_opacity(shown);
            if shown < 0.05 {
                bar.disable();
            }
            let none = super::WindowControlsReservation {
                topbar_width: 0.0,
                topbar_top: 0.0,
                queue_top: 0.0,
                lyrics_top: 0.0,
            };
            bar_contents(app, &mut bar, inner.width(), &none, Some(visible));
        });
}

/// Lays `add` out where it sits and draws it moved by `shift` (a theme's
/// `transform: translate()`): the room it takes stays where it was, as a
/// browser keeps a moved box's room, and the clicks follow it.
/// How far a theme's `transform: translate()` on the boxes `keys` (one
/// inside the other) moves what they hold.
fn shell_shift(keys: &[&str]) -> Vec2 {
    if crate::native_theme::is_active() {
        return Vec2::ZERO;
    }
    keys.iter()
        .filter_map(|key| super::plugin_dom::anchor_look(key))
        .map(|look| look.moved())
        .fold(Vec2::ZERO, |a, b| a + b)
}

pub(crate) fn moved<R>(ui: &mut egui::Ui, shift: Vec2, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if shift == Vec2::ZERO {
        return add(ui);
    }
    let at = ui.available_rect_before_wrap();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(at.translate(shift))
            .layout(*ui.layout()),
    );
    let out = add(&mut child);
    ui.advance_cursor_after_rect(child.min_rect().translate(-shift));
    out
}

/// TIDAL's back/forward pill: 70 x 36, two 32-point round buttons 2 apart
/// on the frosted chip, chevrons white at 15 % while there is nowhere to go.
fn nav_arrows(
    ui: &mut egui::Ui,
    palette: &Palette,
    can_back: bool,
    can_forward: bool,
    back_label: &str,
    forward_label: &str,
) -> (bool, bool) {
    // TIDAL's chip: 2 points round and between its 32-point buttons; a
    // button a plugin left out (`display: none`) takes no room in it, one
    // it hid (`visibility: hidden`) keeps its room empty.
    let shown = [keys::NAV_BACK, keys::NAV_FORWARD].map(super::plugin_dom::shown);
    let room = shown
        .iter()
        .filter(|s| **s != super::plugin_dom::Shown::Gone)
        .count();
    let (rect, _) = ui.allocate_exact_size(vec2(2.0 + 34.0 * room as f32, 36.0), Sense::hover());
    if room > 0 {
        // A theme's box for TIDAL's chip, or its clearing of it.
        super::plugin_dom::paint_part(
            ui,
            keys::NAV_ARROWS,
            rect,
            CornerRadius::same(18),
            super::plugin_dom::frosted_chip(palette),
        );
    }
    super::plugin_dom::note(|f| f.shell.nav_disabled = [!can_back, !can_forward]);
    let mut clicked = [false; 2];
    let mut slot = 0;
    for (index, (icon, enabled, label, key, icon_key)) in [
        (
            Icon::ChevronLeft,
            can_back,
            back_label,
            keys::NAV_BACK,
            keys::NAV_BACK_ICON,
        ),
        (
            Icon::ChevronRight,
            can_forward,
            forward_label,
            keys::NAV_FORWARD,
            keys::NAV_FORWARD_ICON,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if shown[index] == super::plugin_dom::Shown::Gone {
            continue;
        }
        let button = egui::Rect::from_min_size(
            pos2(rect.left() + 2.0 + slot as f32 * 34.0, rect.top() + 2.0),
            Vec2::splat(32.0),
        );
        slot += 1;
        if shown[index] == super::plugin_dom::Shown::Invisible {
            continue;
        }
        let response = ui.interact(
            button,
            ui.id().with(("nav-arrow", index)),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
        super::plugin_dom::note_focus_widget(response.id, key, false);
        // TIDAL's back/forward buttons: `background-color .2s, color .2s`.
        let hover = crate::motion::progress(
            ui.ctx(),
            response.id.with("hover"),
            enabled && response.hovered(),
            crate::motion::tidal::HOVER,
        );
        // A theme's box for the button (Abyss Neptune's light squares), with
        // the theme's colour for its chevron. A colour alone (a catch-all
        // `* { color }`, Black Glow's `a, button`) leaves TIDAL's, whose
        // class rule it does not beat.
        let themed =
            super::plugin_dom::nav_style(key).filter(|s| s.fill.is_some_and(|f| f.a() > 0));
        if let Some(fill) = themed.and_then(|s| s.fill) {
            let radius = themed.and_then(|s| s.radius).unwrap_or(16.0);
            ui.painter().rect_filled(
                button,
                CornerRadius::same(radius.clamp(0.0, 255.0).round() as u8),
                fill,
            );
        } else if hover > 0.0 {
            let wash = if palette.dark {
                egui::Color32::from_white_alpha(20)
            } else {
                egui::Color32::from_black_alpha(14)
            };
            ui.painter()
                .circle_filled(button.center(), 16.0, wash.gamma_multiply(hover));
        }
        let color = match themed.and_then(|s| s.color) {
            Some(ink) => ink,
            None if enabled => palette.text,
            None => palette.text.gamma_multiply(0.15),
        };
        if super::plugin_dom::shown(icon_key) == super::plugin_dom::Shown::Drawn {
            super::plugin_dom::paint_themed_icon(ui, icon_key, icon, button, 16.0, color);
        }
        if enabled {
            clicked[index] = response.on_hover_text(label).clicked();
        }
    }
    (clicked[0], clicked[1])
}

/// The 36-point circular settings gear button at the right end, and TIDAL 2.49.0's
/// top-right account/settings menu.
fn account_button(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let label = gettext(app.locale, "Account");
    let avatar = app
        .user
        .as_ref()
        .and_then(|user| pick_image(&user.images, app.art_px(AVATAR_SIZE)).map(str::to_string));
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(AVATAR_SIZE), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    // Luna: TIDAL's top-right settings gear (`button[data-test=header-settings-menu-button]`).
    super::plugin_dom::profile(rect, avatar.as_deref());
    super::plugin_dom::note(|f| f.shell.settings_menu_button = true);
    super::plugin_dom::host_clicks(ui, keys::PROFILE, &response);
    super::plugin_dom::note_focus_widget(response.id, keys::PROFILE, false);
    let inner = super::plugin_dom::shown(keys::PROFILE_IMG) == super::plugin_dom::Shown::Drawn;
    let background = super::plugin_dom::background_url(keys::PROFILE);
    let plugin_img = if inner {
        super::plugin_dom::picture(|| keys::PROFILE_IMG).or(background)
    } else {
        background
    };
    if ui.is_rect_visible(rect) {
        if let Some(img_url) = plugin_img.as_deref() {
            super::widgets::paint_cover(
                ui,
                &palette,
                Some(img_url),
                rect,
                AVATAR_SIZE / 2.0,
                Icon::Settings,
                Some(app.backend.art()),
            );
        } else {
            // The back and forward arrows' chip, as TIDAL gives both.
            let chip = super::plugin_dom::frosted_chip(&palette);
            ui.painter()
                .circle_filled(rect.center(), AVATAR_SIZE / 2.0, chip);
            super::plugin_dom::paint_themed_icon(
                ui,
                keys::PROFILE,
                Icon::Settings,
                rect,
                18.0,
                palette.text,
            );
        }
        let hover = crate::motion::progress(
            ui.ctx(),
            response.id.with("hover"),
            response.hovered(),
            crate::motion::tidal::HOVER,
        );
        if hover > 0.0 {
            let wash = if palette.dark {
                egui::Color32::from_white_alpha(25)
            } else {
                egui::Color32::from_black_alpha(20)
            };
            ui.painter().circle_filled(
                rect.center(),
                AVATAR_SIZE / 2.0,
                wash.gamma_multiply(hover),
            );
        }
    }
    let response = response.on_hover_text(label.as_ref());
    crate::ui::widgets::menu_popup(&response)
        .frame(super::widgets::menu_frame(&palette))
        .align(egui::RectAlign::BOTTOM_END)
        // TIDAL's menu hangs from the bar's lower edge, 8 under the 36px button.
        .gap(8.0)
        .show(|ui| {
            account_menu(app, ui);
        });
}

/// A link row in the account menu: opens `url` in the browser.
fn menu_link(app: &mut App, ui: &mut egui::Ui, label: &str, url: &str) {
    if super::widgets::menu_item(ui, &app.palette, None, label) {
        app.actions.push(Action::OpenUrl(url.to_string()));
    }
}

/// TIDAL 2.49.0's top-right settings menu (240 wide): Manage subscription,
/// Settings, My Activity, TidaLuna plugins (when Luna is on), Help and Legal
/// submenus, and red Log out.
fn account_menu(app: &mut App, ui: &mut egui::Ui) {
    let palette = super::widgets::menu_palette(&app.palette);
    let locale = app.locale;
    ui.set_width(232.0);
    // Its rows follow one another, 42 apart.
    ui.spacing_mut().item_spacing.y = 0.0;
    menu_link(
        app,
        ui,
        &gettext(locale, "Manage subscription"),
        ACCOUNT_URL,
    );
    if super::widgets::menu_item(ui, &palette, None, &gettext(locale, "Settings")) {
        app.actions.push(Action::Open(Page::Settings));
    }
    if app.user_id().is_some()
        && super::widgets::menu_item(ui, &palette, None, &gettext(locale, "My Activity"))
    {
        app.actions.push(Action::Open(Page::MyActivity));
    }
    if app.settings.plugins.luna_enabled
        && super::widgets::menu_row_tinted(
            ui,
            &palette,
            None,
            "TidaLuna plugins",
            true,
            false,
            true,
            Some(if crate::native_theme::is_active() {
                palette.accent
            } else {
                LUNA_COLOR
            }),
        )
        .1
    {
        app.actions.push(Action::Open(Page::Plugins));
    }
    super::widgets::menu_submenu(ui, &palette, None, &gettext(locale, "Help"), |ui| {
        if super::widgets::menu_item(ui, &palette, None, &gettext(locale, "Check for updates")) {
            app.actions.push(Action::CheckForUpdates);
        }
        if super::widgets::menu_item(ui, &palette, None, &gettext(locale, "Keyboard shortcuts")) {
            app.actions
                .push(Action::ShowDialog(crate::model::Dialog::Shortcuts));
        }
        menu_link(app, ui, &gettext(locale, "Get Support"), SUPPORT_URL);
    });
    super::widgets::menu_submenu(ui, &palette, None, &gettext(locale, "Legal"), |ui| {
        menu_link(app, ui, &gettext(locale, "Terms and Conditions"), TERMS_URL);
        menu_link(app, ui, &gettext(locale, "Privacy Notice"), PRIVACY_URL);
        menu_link(
            app,
            ui,
            &gettext(locale, "Marketplace Terms and Conditions"),
            MARKETPLACE_URL,
        );
    });
    if super::widgets::menu_row_tinted(
        ui,
        &palette,
        None,
        &gettext(locale, "Log out"),
        true,
        false,
        true,
        Some(if crate::native_theme::is_active() {
            palette.danger
        } else {
            LOG_OUT_COLOR
        }),
    )
    .1
    {
        app.actions
            .push(Action::ShowDialog(crate::model::Dialog::ConfirmSignOut));
    }
    super::menus::plugin_entries(ui, app, Some(crate::luna::ContextTarget::UserProfile));
}

#[cfg(test)]
mod topbar_fit_tests {
    use super::*;

    // What the badges measure on a bar showing "Playing on MacBook de Luis"
    // and "Update to 0.7.1", each including the spacing before it.
    const DEVICE: f32 = ITEM_SPACING + 176.0;
    const UPDATE: f32 = ITEM_SPACING + 152.0;
    // Collapsed, a badge is a square chip as tall as its text.
    const CHIP: f32 = ITEM_SPACING + 15.0 + BADGE_PADDING_Y;

    /// The narrowest bar the app can produce: a 760 px window, its sidebar,
    /// and the navigation buttons all taken out.
    const NARROWEST_BAR: f32 = 330.0;

    /// A moved pill (the theme's `translate`) is drawn moved, and what
    /// follows it in the bar keeps its place.
    #[test]
    fn a_moved_part_is_drawn_moved_and_keeps_its_room() {
        let ctx = egui::Context::default();
        let mut drawn = None;
        let mut after = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| {
                let start = ui.cursor().min;
                drawn = Some(moved(ui, vec2(0.0, -70.0), |ui| {
                    ui.allocate_exact_size(vec2(70.0, 36.0), Sense::hover()).0
                }));
                after = Some(ui.cursor().min.x - start.x);
            });
        });
        out.textures_delta.clear();
        let drawn = drawn.expect("the pill");
        assert_eq!(drawn.size(), vec2(70.0, 36.0));
        assert!(drawn.top() < -30.0, "drawn 70 up: {drawn:?}");
        assert!(after.expect("the cursor") >= 70.0, "its room stays");
    }

    #[test]
    fn the_headers_box_covers_the_points_above_its_controls() {
        let controls = egui::Rect::from_min_max(pos2(240.0, 4.0), pos2(1400.0, 56.0));
        let bar = header_box(controls);
        assert_eq!((bar.top(), bar.bottom(), bar.left()), (0.0, 56.0, 240.0));
    }

    fn right_end(room: f32, labelled: f32, icons: f32) -> f32 {
        let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, labelled, icons);
        let badges = if fit.labels { labelled } else { icons };
        RIGHT_CONTROLS_WIDTH + badges - (room - fit.search)
    }

    #[test]
    fn a_wide_bar_keeps_the_field_it_always_had() {
        let fit = topbar_fit(2000.0, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
        assert_eq!(fit.search, SEARCH_MAX);
        assert!(fit.labels);
        // TIDAL's fixed 280-point field while it fits.
        let fit = topbar_fit(700.0, RIGHT_CONTROLS_WIDTH, 0.0, 0.0);
        assert_eq!(fit.search, SEARCH_IDEAL);
    }

    #[test]
    fn the_right_end_never_reaches_over_the_search_field() {
        let mut room = NARROWEST_BAR;
        while room <= 2400.0 {
            for (labelled, icons) in [
                (0.0, 0.0),
                (DEVICE, CHIP),
                (UPDATE, CHIP),
                (DEVICE + UPDATE, CHIP * 2.0),
            ] {
                let over = right_end(room, labelled, icons);
                assert!(
                    over <= 0.0,
                    "badges overlap the field by {over} px on a {room} px bar"
                );
            }
            room += 1.0;
        }
    }

    #[test]
    fn a_right_panel_can_narrow_search_after_the_badges_collapse() {
        let room = RIGHT_CONTROLS_WIDTH + CHIP * 2.0 + 100.0;
        let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
        assert!(!fit.labels);
        assert_eq!(fit.search, 100.0);
        assert_eq!(right_end(room, DEVICE + UPDATE, CHIP * 2.0), 0.0);
    }

    #[test]
    fn a_narrow_bar_trades_the_badge_labels_for_their_icons() {
        assert!(topbar_fit(1400.0, RIGHT_CONTROLS_WIDTH, DEVICE, CHIP).labels);
        // The 1080 px window of the report that started this.
        assert!(topbar_fit(952.0, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0).labels);
        assert!(!topbar_fit(NARROWEST_BAR, RIGHT_CONTROLS_WIDTH, DEVICE, CHIP).labels);
    }

    /// At the least width the panels leave it, the bar still holds the
    /// spinner and both badges beside the narrowest field (#624).
    #[test]
    fn the_least_width_holds_every_control_beside_the_field() {
        let lead = LEAD_GUESS;
        let room = least_width_after(lead) - lead;
        let controls = RIGHT_CONTROLS_WIDTH + SPINNER_SIZE + ITEM_SPACING;
        let fit = topbar_fit(room, controls, DEVICE + UPDATE, CHIP * 2.0);
        assert!(!fit.labels);
        assert_eq!(fit.search, SEARCH_MIN);
        assert!(controls + CHIP * 2.0 + fit.search <= room);
    }

    #[test]
    fn the_field_stays_readable_however_tight_the_bar_gets() {
        let mut room = NARROWEST_BAR;
        while room <= 2400.0 {
            let fit = topbar_fit(room, RIGHT_CONTROLS_WIDTH, DEVICE + UPDATE, CHIP * 2.0);
            assert!(fit.search >= SEARCH_FLOOR, "field is {} px", fit.search);
            assert!(fit.search <= SEARCH_MAX);
            room += 1.0;
        }
    }

    fn test_app(name: &str) -> App {
        let root = crate::paths::unique_test_dir(&format!("topbar-{name}"));
        let _ = std::fs::remove_dir_all(&root);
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
        app.backend.set_offline(true);
        app
    }

    #[test]
    fn light_mode_nav_and_avatar_hover_use_dark_alpha() {
        let mut app = test_app("light-hover");
        app.palette = theme::Palette::light();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);

        let mut nav_rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| {
                    let start = ui.cursor().min;
                    nav_arrows(ui, &app.palette, true, true, "Back", "Forward");
                    nav_rect = egui::Rect::from_min_size(
                        start + egui::vec2(2.0, 2.0),
                        egui::vec2(32.0, 32.0),
                    );
                });
            },
        );
        out.textures_delta.clear();
        let hover_pos = nav_rect.center();
        let mut hovered_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 100.0),
                )),
                events: vec![egui::Event::PointerMoved(hover_pos)],
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| {
                    nav_arrows(ui, &app.palette, true, true, "Back", "Forward");
                });
            },
        );
        hovered_out.textures_delta.clear();
        let hover_circle = hovered_out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Circle(c) if (c.radius - 16.0).abs() < 0.5 && c.fill.a() > 0 => {
                    Some(c.fill)
                }
                _ => None,
            })
            .expect("hovered Light-mode nav arrow must paint a hover circle");
        assert_eq!(
            (hover_circle.r(), hover_circle.g(), hover_circle.b()),
            (0, 0, 0),
            "Light-mode nav hover circle must use dark alpha, got {hover_circle:?}"
        );

        // Avatar hover in Light mode also uses dark alpha.
        let mut avatar_rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                let start = ui.cursor().min;
                account_button(&mut app, ui);
                avatar_rect = egui::Rect::from_min_size(start, Vec2::splat(AVATAR_SIZE));
            },
        );
        out.textures_delta.clear();
        let mut avatar_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 100.0),
                )),
                events: vec![egui::Event::PointerMoved(avatar_rect.center())],
                ..Default::default()
            },
            |ui| {
                account_button(&mut app, ui);
            },
        );
        avatar_out.textures_delta.clear();
        let avatar_wash = avatar_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Circle(c)
                    if (c.radius - AVATAR_SIZE / 2.0).abs() < 0.5
                        && c.fill != super::super::plugin_dom::frosted_chip(&app.palette)
                        && c.fill.a() > 0 =>
                {
                    Some(c.fill)
                }
                _ => None,
            })
            .next_back()
            .expect("hovered Light-mode avatar must paint a hover wash");
        assert_eq!(
            (avatar_wash.r(), avatar_wash.g(), avatar_wash.b()),
            (0, 0, 0),
            "Light-mode avatar hover wash must use dark alpha, got {avatar_wash:?}"
        );
        app.backend.shutdown();
    }

    #[test]
    fn account_menu_emits_user_profile_context_menu_and_dom_slot() {
        use crate::luna::dom::{DomOverlay, Injected, Position, VNode};
        let mut app = test_app("account-luna");
        app.settings.plugins.luna_enabled = true;
        app.plugins.start_luna(app.dirs.config.clone());
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: keys::CONTEXT_MENU.into(),
                position: Position::Append,
                nodes: vec![VNode {
                    id: 1,
                    tag: "button".into(),
                    children: vec![VNode {
                        id: 2,
                        tag: "#text".into(),
                        text: Some("Profile Plugin Entry".into()),
                        ..VNode::default()
                    }],
                    ..VNode::default()
                }],
            }],
            ..DomOverlay::default()
        }));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(400.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                crate::ui::widgets::menu_frame(&app.palette).show(ui, |ui| {
                    account_menu(&mut app, ui);
                });
            },
        );
        out.textures_delta.clear();
        crate::ui::plugin_dom::test_overlay(None);
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::OpenLunaMenu(crate::luna::ContextTarget::UserProfile)
            )),
            "account_menu must request ContextTarget::UserProfile, got {:?}",
            app.actions
        );
        let has_injected = out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text() == "Profile Plugin Entry",
            _ => false,
        });
        assert!(
            has_injected,
            "account_menu must render plugin entries appended to [data-test=contextmenu]"
        );
        app.plugins.stop_luna();
        app.backend.shutdown();
    }

    #[test]
    fn show_tab_paints_header_borders_via_paint_part() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let mut app = test_app("show-tab");
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            keys::HEADER.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgba(20, 30, 40, 0.6)".into()),
                    border: Some("2px solid rgb(12, 200, 180)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let tab = crate::ui::theme_layout::HeaderTab {
            width: 480.0,
            left_fraction: 0.5,
            left: 0.0,
            shift_fraction: -0.5,
            shift: 0.0,
            margin_top: 0.0,
            radius: CornerRadius::same(12),
            padding: [0.0; 4],
            fixed: false,
        };
        let page = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(page),
                    events: vec![egui::Event::PointerMoved(egui::pos2(400.0, 10.0))],
                    ..Default::default()
                },
                |ui| {
                    show_tab(&mut app, ui, tab, page);
                },
            );
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        crate::ui::plugin_dom::test_overlay(None);
        let teal = egui::Color32::from_rgb(12, 200, 180);
        fn has_color(shape: &egui::Shape, target: egui::Color32) -> bool {
            match shape {
                egui::Shape::LineSegment { stroke, .. } => stroke.color == target,
                egui::Shape::Rect(r) => r.stroke.color == target || r.fill == target,
                egui::Shape::Path(p) => {
                    p.stroke.color == egui::epaint::ColorMode::Solid(target) || p.fill == target
                }
                egui::Shape::Vec(v) => v.iter().any(|s| has_color(s, target)),
                _ => false,
            }
        }
        let has_border = shapes.iter().any(|s| has_color(&s.shape, teal));
        assert!(
            has_border,
            "show_tab must paint themed header borders through paint_part"
        );
        app.backend.shutdown();
    }

    #[test]
    fn nav_arrows_hide_native_chevron_when_theme_hides_svg() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let palette = theme::Palette::dark();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        crate::motion::apply(&ctx, true);
        let run = |o: Option<DomOverlay>| -> usize {
            crate::ui::plugin_dom::test_overlay(o);
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(200.0, 60.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        nav_arrows(ui, &palette, true, true, "Back", "Forward");
                    });
                },
            );
            out.textures_delta.clear();
            crate::ui::plugin_dom::test_overlay(None);
            fn count_icons(s: &egui::Shape) -> usize {
                match s {
                    egui::Shape::Rect(r)
                        if (r.rect.width() - 16.0).abs() < 0.5
                            && (r.rect.height() - 16.0).abs() < 0.5 =>
                    {
                        1
                    }
                    egui::Shape::Mesh(_) => 1,
                    egui::Shape::Vec(v) => v.iter().map(count_icons).sum(),
                    _ => 0,
                }
            }
            out.shapes.iter().map(|cs| count_icons(&cs.shape)).sum()
        };
        let visible_icons = run(None);
        assert_eq!(
            visible_icons, 2,
            "unthemed nav_arrows must paint 2 chevrons"
        );
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        for key in [keys::NAV_BACK_ICON, keys::NAV_FORWARD_ICON] {
            o.hosts.insert(
                key.to_string(),
                HostOverride {
                    style: Style {
                        display: Some("none".into()),
                        ..Style::default()
                    },
                    ..HostOverride::default()
                },
            );
        }
        let hidden_icons = run(Some(o));
        assert_eq!(
            hidden_icons, 0,
            "hiding nav arrow svg icons with display: none must omit native chevrons"
        );
    }
}
