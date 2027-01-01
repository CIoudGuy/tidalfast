//! Right-side `Plugin Settings` slide-over drawer for inspecting and
//! configuring an installed TidaLuna plugin (`Settings`, `Permissions`,
//! `Logs`, `Reset`, `Uninstall`) without expanding inline cards.

use egui::{
    Align, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, Rect, RichText, Sense, Stroke,
    Ui, UiBuilder, pos2, vec2,
};

use super::*;
use crate::luna::author::{self, AuthorId};
use crate::luna::{Access, LogLevel, LogLine, Permission};

/// Active sub-view inside the right-side plugin drawer.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum DrawerView {
    #[default]
    Settings,
    Permissions,
    Logs,
}

/// Temp data key storing the pass number when a plugin page drawer was open, so
/// global `keys::handle` yields `Escape` to the drawer without double-dismissing
/// background panels (Play Queue / Fullscreen).
pub(super) const DRAWER_OPEN_PASS_KEY: &str = "luna-plugin-drawer-open-pass";

/// Computes the right-side slide-over drawer rect, offset below the custom
/// titlebar and ending cleanly above the docked or floating player bar.
pub(super) fn drawer_rect(
    scr: Rect,
    titlebar_h: f32,
    player_bar_h: f32,
    floating_bar: bool,
) -> Rect {
    let w = 432.0_f32.min((scr.width() - 24.0).max(280.0));
    let top = (scr.top() + titlebar_h.max(0.0)).min(scr.bottom());
    let clearance = player_bar_h.max(0.0) + if floating_bar { 8.0 } else { 0.0 };
    let bottom = (scr.bottom() - clearance).max(top + 160.0);
    Rect::from_min_max(pos2(scr.right() - w, top), pos2(scr.right(), bottom))
}

/// Returns whether a [`Permission`] represents an observed passive sandbox
/// capability rather than an explicitly granted/denied managed permission.
pub(super) fn is_observed_capability(perm: Permission) -> bool {
    matches!(
        perm,
        Permission::Dom
            | Permission::Network
            | Permission::PluginFiles
            | Permission::LocalIpc
            | Permission::LocalServer
            | Permission::NativeCode
    )
}

/// Number of managed grants (persisted + session-only) + active session denials
/// that light up the `Permissions` dot (0 on normal plugins using only passive
/// capabilities).
pub(super) fn managed_permission_count(info: &PluginInfo, snapshot: &LunaSnapshot) -> usize {
    let extra_once_programs = snapshot
        .once_programs_for(&info.name)
        .iter()
        .filter(|prog| !info.programs.iter().any(|p| p == *prog))
        .count();
    let extra_once_grants = snapshot
        .once_grants_for(&info.name)
        .iter()
        .filter(|access| !info.grants.contains(access))
        .count();
    let writes = usize::from(info.account_writes || snapshot.once_account_writes_for(&info.name));
    let denied = snapshot.denied_for(&info.name).len()
        + snapshot.denied_programs_for(&info.name).len()
        + usize::from(snapshot.denied_account_writes_for(&info.name));
    info.programs.len()
        + extra_once_programs
        + info.grants.len()
        + extra_once_grants
        + writes
        + denied
}

/// Renders the right-side slide-over drawer for `page.drawer_plugin`, if open.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ctx: &egui::Context,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    creators: &creators::CreatorIndex,
    page: &mut PageState,
    art: Option<&crate::images::ArtLoader>,
    higher_modal_open: bool,
    out: &mut Vec<Do>,
) {
    let Some(plugin_name) = page.drawer_plugin.clone() else {
        return;
    };
    let Some(info) = snapshot.plugins.iter().find(|p| p.name == plugin_name) else {
        page.drawer_plugin = None;
        return;
    };

    let pass_nr = ctx.cumulative_pass_nr();
    let select_open = ctx.data(|d| {
        d.get_temp::<u64>(Id::new("luna-select-open-pass"))
            .is_some_and(|p| p + 1 >= pass_nr)
    });
    let key_capturing = ctx.data(|d| {
        d.get_temp::<u64>(Id::new("luna-key-capture-pass"))
            .is_some_and(|p| p + 1 >= pass_nr)
    });
    let popup_open = egui::Popup::is_any_open(ctx) || select_open;
    let text_blurred = super::super::keys::escape_blurred_text_edit(ctx);
    let can_escape = !higher_modal_open
        && !popup_open
        && !key_capturing
        && !text_blurred
        && !ctx.text_edit_focused()
        && !ctx.egui_wants_keyboard_input();
    if can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        page.drawer_plugin = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
        return;
    }

    ctx.data_mut(|d| d.insert_temp(Id::new(DRAWER_OPEN_PASS_KEY), pass_nr));

    let scr = ctx.content_rect();
    let titlebar_h = super::super::right_dock_top(ctx);
    let player_h = super::super::player_bar::reserved_height(ctx);
    let floating_bar = super::super::player_bar::page_runs_under(ctx);
    let rect = drawer_rect(scr, titlebar_h, player_h, floating_bar);

    // Subtle backdrop scrim to the left of the drawer; stays interactable even
    // while a dropdown/popup is open so clicks never leak through to the page
    // underneath, while only dismissing the drawer when no popup was open.
    let scrim_rect = Rect::from_min_max(
        pos2(scr.left(), rect.top()),
        pos2(rect.left(), rect.bottom()),
    );
    let mut close_now = false;
    let mut open_creator_id: Option<AuthorId> = None;
    if scrim_rect.width() > 2.0 {
        egui::Area::new(Id::new("luna-plugin-settings-scrim"))
            .order(Order::Foreground)
            .fixed_pos(scrim_rect.min)
            .default_size(scrim_rect.size())
            .constrain(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_min_size(scrim_rect.size());
                ui.set_max_size(scrim_rect.size());
                ui.set_clip_rect(scrim_rect);
                let scrim_col = Color32::from_black_alpha(if palette.dark { 72 } else { 32 });
                ui.painter().rect_filled(scrim_rect, 0.0, scrim_col);
                let resp =
                    ui.interact(scrim_rect, Id::new("luna-plugin-scrim-hit"), Sense::click());
                if resp.clicked() && !popup_open {
                    close_now = true;
                }
            });
    }

    let palette = &super::super::on_region::beside_page(palette);
    let bg = palette.panel;
    let compat = crate::luna::compat_note(&info.url, Some(&info.name));
    let creator_id = creators.creator_for_plugin(&info.url, &info.name).cloned();
    let author_ref = super::author_ref(
        info.author.as_deref(),
        info.author_url.as_deref(),
        info.author_avatar.as_deref(),
        &info.url,
    );
    let avatar_url = creator_id
        .as_ref()
        .and_then(|cid| creators.avatar_for(cid))
        .or(author_ref.avatar.as_deref());
    let perm_count = managed_permission_count(info, snapshot);
    let log_count = info.logs.len();

    egui::Area::new(Id::new("luna-plugin-settings-drawer"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            ui.set_clip_rect(rect);
            theme::apply_colors(ui, palette);
            let native = crate::native_theme::active();
            let mut native_painted_border = false;
            if let Some(nt) = native.as_deref() {
                let reg = nt.region(crate::native_theme::RegionKind::Queue);
                if reg.has_glass() || reg.has_fill {
                    crate::native_theme::paint::paint_region_bg(
                        ui,
                        rect,
                        CornerRadius::ZERO,
                        crate::native_theme::RegionKind::Queue,
                        nt,
                    );
                    native_painted_border =
                        nt.edge_of(crate::native_theme::RegionKind::Queue).is_said();
                } else {
                    ui.painter().rect_filled(rect, 0.0, bg);
                }
            } else {
                ui.painter().rect_filled(rect, 0.0, bg);
            }
            if !native_painted_border {
                let own = Stroke::new(1.0, palette.hairline());
                let queue = crate::native_theme::RegionKind::Queue;
                let border_col = native
                    .as_deref()
                    .map_or(own, |nt| nt.edge_of(queue).stroke(own));
                ui.painter()
                    .line_segment([rect.left_top(), rect.left_bottom()], border_col);
                if rect.top() > scr.top() {
                    ui.painter()
                        .line_segment([rect.left_top(), rect.right_top()], border_col);
                }
                if rect.bottom() < scr.bottom() {
                    ui.painter()
                        .line_segment([rect.left_bottom(), rect.right_bottom()], border_col);
                }
            }
            // Capture pointer events inside the panel so clicks never leak.
            let _ = ui.interact(
                rect,
                Id::new("luna-plugin-drawer-block"),
                Sense::click_and_drag(),
            );

            let pad_x = 18.0;
            let pad_y = 14.0;
            let content = Rect::from_min_max(
                pos2(rect.left() + pad_x, rect.top() + pad_y),
                pos2(rect.right() - pad_x, rect.bottom() - pad_y),
            );
            let inner_w = content.width().max(200.0);

            // Measure exact footer height first so the bottom-docked footer can
            // NEVER clip below `rect.bottom()`, even with 4-line confirm text,
            // 4px Accent borders, HiDPI scaling, or tall-to-short resizes.
            let footer_h = measure_footer_height(ui, locale, info, &page.confirm, inner_w);
            let footer_top = (content.bottom() - footer_h).max(content.top() + 80.0);
            let header_and_body = Rect::from_min_max(
                content.min,
                pos2(
                    content.right(),
                    (footer_top - 4.0).max(content.top() + 40.0),
                ),
            );
            let footer_rect = Rect::from_min_max(pos2(content.left(), footer_top), content.max);

            // Header + scrollable body inside `header_and_body`.
            ui.scope_builder(UiBuilder::new().max_rect(header_and_body), |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0;
                // Header: Plugin display name + version badge + live toggle + X close.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let ver = drawer_version(info);
                    let ver_w = ver.as_deref().map_or(0.0, |v| {
                        ui.painter()
                            .layout_no_wrap(v.to_string(), theme::medium(11.0), palette.secondary)
                            .size()
                            .x
                            + 20.0
                    });
                    let controls_w = 104.0;
                    let title_max = (inner_w - controls_w - ver_w).max(60.0);
                    let display_name = author::format_plugin_display_name(&info.name);
                    let name_galley = widgets::ellipsized(
                        ui,
                        &display_name,
                        theme::semibold(17.0),
                        palette.text,
                        title_max,
                        1,
                    );
                    let (nr, nresp) = ui.allocate_exact_size(name_galley.size(), Sense::hover());
                    if name_galley.elided || display_name != info.name {
                        nresp.on_hover_text(&info.name);
                    }
                    ui.painter().galley(nr.min, name_galley, palette.text);
                    if let Some(ver) = ver {
                        version_chip(ui, palette, &ver);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if theme::icon_button(
                            ui,
                            Icon::X,
                            18.0,
                            palette.secondary,
                            palette.text,
                            "Close",
                        )
                        .clicked()
                        {
                            close_now = true;
                        }
                        let mut on = info.enabled;
                        let t = |s: &'static str| gettext(locale, s).into_owned();
                        let tip = if info.enabled {
                            t("Disable {name}")
                        } else {
                            t("Enable {name}")
                        }
                        .replace("{name}", &info.name);
                        if super::switch_with_tip(ui, palette, &tip, &mut on) {
                            out.push(Do::SetEnabled(info.name.clone(), on));
                        }
                    });
                });
                if let Some(handle) = creator_id
                    .as_ref()
                    .and_then(|cid| creators.display_handle_for(cid))
                    .or_else(|| info.author.as_deref().and_then(author::format_handle))
                {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (av_rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        creators::paint_author_avatar(
                            ui,
                            palette,
                            av_rect,
                            avatar_url,
                            &handle,
                            creator_id
                                .as_ref()
                                .is_some_and(|c| matches!(c, AuthorId::Builtin(_))),
                            art,
                        );
                        if let Some(cid) = &creator_id {
                            if theme::link(ui, &handle, theme::regular(12.5), palette.secondary)
                                .on_hover_text("View creator profile")
                                .clicked()
                            {
                                open_creator_id = Some(cid.clone());
                            }
                        } else if let Some(link) = &author_ref.link {
                            if theme::link(ui, &handle, theme::regular(12.5), palette.secondary)
                                .on_hover_text(link)
                                .clicked()
                            {
                                out.push(Do::OpenUrl(link.clone()));
                            }
                        } else {
                            caption(ui, &handle, palette.secondary);
                        }
                        if info.update_available
                            && info.dev.is_none()
                            && compact_pill(ui, palette, "Update", true).clicked()
                        {
                            out.push(Do::Update(info.url.clone()));
                        }
                    });
                }
                ui.add_space(6.0);
                divider(ui, palette);
                ui.add_space(4.0);

                let body_h = (header_and_body.bottom() - ui.cursor().top()).max(40.0);
                let scroll_w = (inner_w - 12.0).max(180.0);
                egui::ScrollArea::vertical()
                    .id_salt(("luna-drawer-scroll", &info.name, page.drawer_view as u8))
                    .min_scrolled_height(body_h)
                    .max_height(body_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin {
                                left: 0,
                                right: 12,
                                top: 4,
                                bottom: 8,
                            })
                            .show(ui, |ui| {
                                ui.set_width(scroll_w);
                                match page.drawer_view {
                                    DrawerView::Settings => draw_settings_view(
                                        ui, palette, locale, info, snapshot, compat, out,
                                    ),
                                    DrawerView::Permissions => draw_permissions_view(
                                        ui, palette, locale, info, snapshot, out,
                                    ),
                                    DrawerView::Logs => {
                                        draw_logs_view(ui, palette, locale, info, out);
                                    }
                                }
                            });
                    });
            });

            // Bottom-docked footer inside `footer_rect` (mathematically unclippable).
            ui.scope_builder(UiBuilder::new().max_rect(footer_rect), |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0;
                divider(ui, palette);
                ui.add_space(2.0);
                draw_footer(
                    ui,
                    palette,
                    locale,
                    info,
                    perm_count,
                    log_count,
                    &mut page.drawer_view,
                    &mut page.confirm,
                    &mut close_now,
                    out,
                );
            });
        });

    if let Some(cid) = open_creator_id {
        creators::open_creator(
            page,
            creators,
            cid,
            Some(creators::CreatorReturn::PluginSettings(info.name.clone())),
        );
        ctx.request_repaint();
    } else if close_now {
        page.drawer_plugin = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
    }
}

/// Computes the exact pixel height needed by the bottom-docked drawer footer
/// (divider + spacing + active confirm text / switcher bar + border stroke).
fn measure_footer_height(
    ui: &Ui,
    locale: Locale,
    info: &PluginInfo,
    confirm: &Option<Confirm>,
    inner_w: f32,
) -> f32 {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let overhead = 1.0 + 6.0 + 2.0 + 6.0; // divider + item spacing + add_space + slack
    let confirm_text = match confirm {
        Some(Confirm::ResetPlugin(n)) if *n == info.name => Some(
            t("Reset {name} to its defaults? Its settings and saved data are cleared. Downloaded files stay.")
                .replace("{name}", &info.name),
        ),
        Some(Confirm::UninstallPlugin(n)) if *n == info.name => {
            Some(format!("Uninstall {}?", info.name))
        }
        _ => None,
    };
    if let Some(prompt) = confirm_text {
        let galley = ui
            .painter()
            .layout(prompt, theme::regular(12.5), Color32::WHITE, inner_w);
        // prompt + spacing(6) + add_space(6) + pill_button(34) + breathing room
        (overhead + galley.size().y + 6.0 + 6.0 + 36.0 + 6.0).ceil()
    } else {
        let stroke_extra = crate::native_theme::active()
            .as_deref()
            .and_then(crate::native_theme::paint::region_stroke)
            .map_or(2.0, |s| s.width * 2.0);
        // switcher (26 + 6 margin + stroke) or action button (28)
        (overhead + 32.0 + stroke_extra + 4.0).ceil()
    }
}

fn drawer_version(info: &PluginInfo) -> Option<String> {
    let raw = info.version.as_deref().map(str::trim).unwrap_or("");
    if super::is_dev(info) {
        Some(if raw.is_empty() {
            "DEV".into()
        } else {
            format!("v{} DEV", raw.trim_start_matches('v'))
        })
    } else if !raw.is_empty() {
        Some(format!("v{}", raw.trim_start_matches('v')))
    } else {
        None
    }
}

fn version_chip(ui: &mut Ui, palette: &Palette, text: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), theme::medium(11.0), palette.secondary);
    let size = galley.size() + vec2(12.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 6.0, palette.surface_hover);
    ui.painter().galley(
        pos2(rect.left() + 6.0, rect.top() + 2.0),
        galley,
        palette.secondary,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
}

fn divider(ui: &mut Ui, palette: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, palette.hairline());
}

fn draw_settings_view(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    info: &PluginInfo,
    snapshot: &LunaSnapshot,
    compat: Option<crate::luna::CompatNote>,
    out: &mut Vec<Do>,
) {
    if let Some(err) = super::load_error(info) {
        Frame::new()
            .fill(palette.surface.lerp_to_gamma(palette.danger, 0.14))
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(err)
                        .font(theme::regular(12.5))
                        .color(palette.danger),
                );
            });
        ui.add_space(10.0);
    }
    let show_compat = compat.filter(|note| {
        !(note.level == crate::luna::Compat::NeedsPermission
            && snapshot.grant_scope(&info.name, &Access::OpenApi).is_some())
    });
    if let Some(note) = show_compat {
        let tint = match note.level {
            crate::luna::Compat::NotSupported => palette.danger,
            crate::luna::Compat::PartlySupported => palette.warning,
            crate::luna::Compat::NeedsPermission => super::ui_accent(palette),
        };
        Frame::new()
            .fill(palette.surface.lerp_to_gamma(tint, 0.12))
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        note.level.label(locale),
                        note.reason_in(locale)
                    ))
                    .font(theme::regular(12.0))
                    .color(palette.text),
                );
            });
        ui.add_space(10.0);
    }
    for d in crate::luna::downloads::active()
        .iter()
        .filter(|d| d.plugin == info.name)
    {
        caption(ui, &download_line(locale, d), palette.secondary);
        ui.add_space(6.0);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    if let Some(tree) = &info.settings {
        let mut changes = Vec::new();
        let mut links = Vec::new();
        super::settings_tree(
            ui,
            palette,
            locale,
            &info.name,
            tree,
            &mut changes,
            &mut links,
        );
        for (id, value) in changes {
            out.push(Do::Setting(info.name.clone(), id, value));
        }
        out.extend(links.into_iter().map(Do::OpenUrl));
    } else if !info.enabled {
        ui.add_space(12.0);
        caption(
            ui,
            "Enable this plugin to configure its settings.",
            palette.secondary,
        );
        ui.add_space(8.0);
        if compact_btn(ui, palette, "Enable plugin", false).clicked() {
            out.push(Do::SetEnabled(info.name.clone(), true));
        }
    } else {
        ui.add_space(12.0);
        caption(ui, "No settings for this plugin.", palette.secondary);
    }
}

fn session_scope_pill(ui: &mut Ui, palette: &Palette) {
    Frame::new()
        .fill(palette.surface_hover)
        .stroke(Stroke::new(1.0, palette.hairline()))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            theme::text(ui, "This session", theme::medium(10.5), palette.secondary);
        });
}

pub(super) fn draw_permissions_view(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    info: &PluginInfo,
    snapshot: &LunaSnapshot,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let denied = snapshot.denied_for(&info.name);
    let denied_programs = snapshot.denied_programs_for(&info.name);
    let denied_account_writes = snapshot.denied_account_writes_for(&info.name);
    let once_grants: Vec<&Access> = snapshot
        .once_grants_for(&info.name)
        .iter()
        .filter(|a| !info.grants.contains(a))
        .collect();
    let once_programs: Vec<&String> = snapshot
        .once_programs_for(&info.name)
        .iter()
        .filter(|prog| !info.programs.iter().any(|p| p == *prog))
        .collect();
    let once_account_writes = snapshot.once_account_writes_for(&info.name) && !info.account_writes;

    let mut denied_perms: Vec<Permission> = denied.iter().map(Access::permission).collect();
    if denied_account_writes {
        denied_perms.push(Permission::AccountWrites);
    }
    if !denied_programs.is_empty() {
        denied_perms.push(Permission::RunPrograms);
    }
    let capabilities: Vec<Permission> = info
        .permissions
        .iter()
        .copied()
        .filter(|p| is_observed_capability(*p) && !denied_perms.contains(p))
        .collect();
    // A plugin's permissions also list what it only tried to use, so one is
    // summed up as allowed only with a grant behind it.
    let mut granted: Vec<Permission> = info
        .grants
        .iter()
        .chain(once_grants.iter().copied())
        .map(Access::permission)
        .collect();
    if info.account_writes || once_account_writes {
        granted.push(Permission::AccountWrites);
    }
    if !info.programs.is_empty() || !once_programs.is_empty() {
        granted.push(Permission::RunPrograms);
    }
    let extra_gated: Vec<Permission> = info
        .permissions
        .iter()
        .copied()
        .filter(|p| !is_observed_capability(*p) && !denied_perms.contains(p) && granted.contains(p))
        .collect();

    let has_allowed_perms = info.account_writes
        || once_account_writes
        || !info.grants.is_empty()
        || !once_grants.is_empty()
        || !extra_gated.is_empty();
    let has_allowed_programs = !info.programs.is_empty() || !once_programs.is_empty();
    let has_denied = !denied.is_empty() || !denied_programs.is_empty() || denied_account_writes;
    let empty =
        !has_allowed_perms && !has_allowed_programs && !has_denied && capabilities.is_empty();
    if empty {
        ui.add_space(12.0);
        caption(ui, "No special permissions requested.", palette.secondary);
        return;
    }

    if has_allowed_perms {
        theme::text(
            ui,
            "Allowed permissions",
            theme::semibold(13.0),
            palette.text,
        );
        ui.add_space(4.0);
        if info.account_writes || once_account_writes {
            ui.horizontal(|ui| {
                caption(ui, &t("Can change your TIDAL library"), palette.secondary);
                if once_account_writes {
                    session_scope_pill(ui, palette);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, palette, &t("Revoke"), false)
                        .on_hover_text(t("Ask again before this plugin changes your TIDAL library"))
                        .clicked()
                    {
                        out.push(Do::RevokeAccountWrites(info.name.clone()));
                    }
                });
            });
            ui.add_space(4.0);
        }
        let all_grants = info
            .grants
            .iter()
            .map(|a| (a, false))
            .chain(once_grants.iter().map(|a| (*a, true)));
        for (access, is_session) in all_grants {
            let (what, hover) = grant_text(locale, access);
            ui.horizontal(|ui| {
                let font = match access {
                    Access::Pipe { .. } => egui::FontId::monospace(11.5),
                    _ => theme::regular(12.0),
                };
                let reserve = if is_session { 164.0 } else { 80.0 };
                let text_max = (ui.available_width() - reserve).max(80.0);
                let g = widgets::ellipsized(ui, &what, font, palette.secondary, text_max, 1);
                let (tr, tresp) = ui.allocate_exact_size(g.size(), Sense::hover());
                tresp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, what.as_str())
                });
                if g.elided {
                    tresp.on_hover_text(&what);
                }
                ui.painter().galley(tr.min, g, palette.secondary);
                if is_session {
                    session_scope_pill(ui, palette);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, palette, &t("Revoke"), false)
                        .on_hover_text(hover)
                        .clicked()
                    {
                        out.push(Do::RevokePermission(info.name.clone(), access.clone()));
                    }
                });
            });
            ui.add_space(4.0);
        }
        for perm in &extra_gated {
            caption(
                ui,
                &format!("• {}", perm.describe_in(locale)),
                palette.secondary,
            );
        }
        ui.add_space(10.0);
    }

    if has_allowed_programs {
        theme::text(
            ui,
            t("Allowed programs"),
            theme::semibold(13.0),
            palette.text,
        );
        ui.add_space(4.0);
        let all_programs = info
            .programs
            .iter()
            .map(|p| (p, false))
            .chain(once_programs.iter().map(|p| (*p, true)));
        for (program, is_session) in all_programs {
            ui.horizontal(|ui| {
                let reserve = if is_session { 164.0 } else { 80.0 };
                let text_max = (ui.available_width() - reserve).max(80.0);
                let g = widgets::ellipsized(
                    ui,
                    program,
                    egui::FontId::monospace(11.5),
                    palette.secondary,
                    text_max,
                    1,
                );
                let (tr, tresp) = ui.allocate_exact_size(g.size(), Sense::hover());
                tresp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, program.as_str())
                });
                if g.elided {
                    tresp.on_hover_text(program);
                }
                ui.painter().galley(tr.min, g, palette.secondary);
                if is_session {
                    session_scope_pill(ui, palette);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if compact_btn(ui, palette, &t("Revoke"), false)
                        .on_hover_text(t("Ask again before this plugin runs this program"))
                        .clicked()
                    {
                        out.push(Do::RevokeProgram(info.name.clone(), program.clone()));
                    }
                });
            });
            ui.add_space(4.0);
        }
        ui.add_space(10.0);
    }

    if has_denied {
        ui.horizontal(|ui| {
            theme::text(
                ui,
                "Denied this session",
                theme::semibold(13.0),
                palette.text,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_btn(ui, palette, "Ask again", false).clicked() {
                    out.push(Do::ClearDenied(info.name.clone()));
                }
            });
        });
        ui.add_space(4.0);
        if denied_account_writes {
            caption(
                ui,
                &format!("• {}", t("Can change your TIDAL library")),
                palette.dim,
            );
        }
        for access in denied {
            let (what, _) = grant_text(locale, access);
            caption(ui, &format!("• {what}"), palette.dim);
        }
        for program in denied_programs {
            let text_max = ui.available_width().max(80.0);
            let label = format!("• {program}");
            let g = widgets::ellipsized(
                ui,
                &label,
                egui::FontId::monospace(11.5),
                palette.dim,
                text_max,
                1,
            );
            let (tr, tresp) = ui.allocate_exact_size(g.size(), Sense::hover());
            tresp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Label, true, program.as_str())
            });
            if g.elided {
                tresp.on_hover_text(program);
            }
            ui.painter().galley(tr.min, g, palette.dim);
        }
        ui.add_space(10.0);
    }

    if !capabilities.is_empty() {
        theme::text(ui, "Capabilities", theme::semibold(13.0), palette.text);
        ui.add_space(4.0);
        for perm in &capabilities {
            caption(
                ui,
                &format!("• {}", perm.describe_in(locale)),
                palette.secondary,
            );
        }
    }
}

fn draw_logs_view(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    info: &PluginInfo,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    if info.logs.is_empty() {
        ui.add_space(12.0);
        caption(ui, &t("Nothing logged yet."), palette.dim);
        return;
    }
    ui.horizontal(|ui| {
        caption(ui, &format!("{} lines", info.logs.len()), palette.secondary);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if compact_btn(ui, palette, &t("Copy"), false).clicked() {
                let text = format_logs(&info.logs, None);
                ui.ctx().copy_text(text);
                out.push(Do::Toast("Copied logs".into()));
            }
        });
    });
    ui.add_space(8.0);
    for line in info.logs.iter().rev().take(200) {
        log_row(ui, palette, line, None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_footer(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    info: &PluginInfo,
    perm_count: usize,
    log_count: usize,
    view: &mut DrawerView,
    confirm: &mut Option<Confirm>,
    close_now: &mut bool,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let asking_reset = matches!(confirm, Some(Confirm::ResetPlugin(n)) if *n == info.name);
    let asking_uninstall = matches!(confirm, Some(Confirm::UninstallPlugin(n)) if *n == info.name);

    if asking_reset {
        caption(
            ui,
            &t("Reset {name} to its defaults? Its settings and saved data are cleared. Downloaded files stay.")
                .replace("{name}", &info.name),
            palette.text,
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let name = t("Reset {name}").replace("{name}", &info.name);
            if theme::pill_button_named(ui, palette, &t("Reset"), &name, true).clicked() {
                out.push(Do::ResetPlugin(info.name.clone()));
                *confirm = None;
            }
            if compact_btn(ui, palette, &t("Cancel"), false).clicked() {
                *confirm = None;
            }
        });
        return;
    }
    if asking_uninstall {
        caption(ui, &format!("Uninstall {}?", info.name), palette.text);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let label = t("Uninstall {name}").replace("{name}", &info.name);
            if theme::pill_button_named(ui, palette, "Uninstall", &label, true).clicked() {
                out.push(Do::Uninstall(info.name.clone()));
                *confirm = None;
                *close_now = true;
            }
            if compact_btn(ui, palette, &t("Cancel"), false).clicked() {
                *confirm = None;
            }
        });
        return;
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let items = [
            (DrawerView::Settings, "Settings", false),
            (DrawerView::Permissions, "Permissions", perm_count > 0),
            (DrawerView::Logs, "Logs", log_count > 0),
        ];
        drawer_switcher(ui, palette, &items, view);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let uninstall_tip = t("Uninstall plugin");
            if super::icon_btn(
                ui,
                palette,
                Icon::Trash,
                &uninstall_tip,
                true,
                palette.secondary,
            ) {
                *confirm = Some(Confirm::UninstallPlugin(info.name.clone()));
            }
            if info.has_stored {
                let r = compact_btn(ui, palette, &t("Reset"), false)
                    .on_hover_text(t("Reset to defaults"));
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        t("Reset to defaults"),
                    )
                });
                if r.clicked() {
                    *confirm = Some(Confirm::ResetPlugin(info.name.clone()));
                }
            }
        });
    });
}

fn drawer_switcher(
    ui: &mut Ui,
    palette: &Palette,
    items: &[(DrawerView, &str, bool)],
    active: &mut DrawerView,
) {
    let track_r = super::pill_track_radius();
    let tile_r = super::pill_tile_radius();
    let track_fill = super::pill_track_fill(palette);
    let tile_fill = super::pill_active_fill(palette);
    let hover_fill = super::pill_hover_fill(palette);
    let track_stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, palette.hairline()));
    let measured: Vec<_> = items
        .iter()
        .map(|&(val, label, dot)| {
            let selected = *active == val;
            let text_col = if selected {
                palette.text
            } else {
                palette.secondary
            };
            let font = if selected {
                theme::semibold(12.0)
            } else {
                theme::medium(12.0)
            };
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font, text_col);
            let dot_w = if dot { 10.0 } else { 0.0 };
            let w = galley.size().x + dot_w + 18.0;
            (val, label, dot, selected, text_col, galley, w)
        })
        .collect();
    let inner_w: f32 =
        measured.iter().map(|m| m.6).sum::<f32>() + 2.0 * (measured.len().saturating_sub(1) as f32);
    Frame::new()
        .fill(track_fill)
        .stroke(track_stroke)
        .corner_radius(track_r)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w, 26.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (val, label, dot, selected, text_col, galley, w) in measured {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, tile_r, hover_fill);
                        }
                        let tx = rect.left() + 9.0;
                        let ty = rect.center().y - galley.size().y * 0.5;
                        let text_right = tx + galley.size().x;
                        ui.painter().galley(pos2(tx, ty), galley, text_col);
                        if dot {
                            ui.painter().circle_filled(
                                pos2(text_right + 6.0, rect.center().y),
                                2.3,
                                if selected {
                                    super::ui_accent(palette)
                                } else {
                                    palette.secondary
                                },
                            );
                        }
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                label,
                            )
                        });
                        if resp.clicked() {
                            *active = val;
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                },
            );
        });
}

pub(super) fn compact_btn(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    active: bool,
) -> egui::Response {
    let radius = super::button_corner_radius();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::medium(12.5), palette.text);
    let size = vec2(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if active {
        palette.surface_active
    } else if resp.hovered() {
        if palette.dark {
            palette.surface_active
        } else {
            palette.surface_hover
        }
    } else if palette.dark {
        palette.surface_hover
    } else {
        palette.panel
    };
    ui.painter().rect_filled(rect, radius, fill);
    let stroke = if active {
        Stroke::new(1.0, palette.text.gamma_multiply(0.24))
    } else {
        Stroke::new(1.0, palette.hairline())
    };
    ui.painter()
        .rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        palette.text,
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn compact_pill(ui: &mut Ui, palette: &Palette, label: &str, primary: bool) -> egui::Response {
    let radius = super::button_corner_radius();
    let (fill, ink) = if primary {
        (palette.text, palette.window)
    } else {
        (palette.surface_hover, palette.text)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(11.5), ink);
    let size = vec2(galley.size().x + 16.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() {
        fill.gamma_multiply(0.88)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, radius, bg);
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        ink,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "Downloading 45 of 102 MB (model.onnx)" for a plugin's large download.
pub(super) fn download_line(locale: Locale, d: &crate::luna::downloads::Progress) -> String {
    let mb = |b: u64| format!("{:.0}", b as f64 / f64::from(1u32 << 20));
    let file = d
        .url
        .split(['?', '#'])
        .next()
        .and_then(|u| u.rsplit('/').next())
        .filter(|f| !f.is_empty())
        .unwrap_or(&d.url);
    let line = match d.total {
        Some(total) => gettext(locale, "Downloading {got} of {total} MB ({file})")
            .replace("{total}", &mb(total)),
        None => gettext(locale, "Downloading {got} MB ({file})").into_owned(),
    };
    line.replace("{got}", &mb(d.received))
        .replace("{file}", file)
}

/// The label and hover explanation for an `Access` grant in Permissions.
pub(super) fn grant_text(locale: Locale, access: &Access) -> (String, String) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    match access {
        Access::Credentials => (
            t("Uses your TIDAL sign-in"),
            t(
                "Ask again before this plugin gets your TIDAL sign-in. A sign-in it already has stays valid until TIDAL expires it.",
            ),
        ),
        Access::GlobalShortcuts => (
            t("Keyboard shortcuts across your whole computer"),
            t(
                "Ask again before this plugin takes shortcuts across your whole computer; its shortcuts let go now",
            ),
        ),
        Access::Pipe { path } => (
            path.clone(),
            t(
                "Ask again before this plugin talks to the program behind this pipe; its connections close now",
            ),
        ),
        Access::SaveAudio => (
            t("Saves TIDAL songs as files"),
            t("Ask again before this plugin saves TIDAL songs; downloads it has running stop now"),
        ),
        Access::ExclusiveOutput => (
            t("Switches the output to exclusive mode"),
            t("Ask again before this plugin turns on exclusive (bit-perfect) output"),
        ),
        Access::OpenApi => (
            t("Uses TIDAL's official API as you"),
            t("Ask again before this plugin uses TIDAL's official API as you"),
        ),
        Access::LocalPlayback => (
            t("Plays local audio files through Tidalfast"),
            t(
                "Ask again before this plugin plays local or plugin-supplied audio through Tidalfast",
            ),
        ),
    }
}

/// The level as written in the log console.
pub(super) fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "ERROR",
        LogLevel::Warn => "WARN",
        LogLevel::Info => "INFO",
        LogLevel::Debug => "DEBUG",
    }
}

/// `14:03:09`, local time.
pub(super) fn log_time(at: std::time::SystemTime) -> String {
    jiff::Timestamp::try_from(at)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

pub(super) fn format_logs(lines: &[LogLine], plugin: Option<&str>) -> String {
    let mut out = String::new();
    for line in lines.iter().rev().take(200) {
        out.push_str(&log_time(line.at));
        out.push_str("  ");
        out.push_str(level_name(line.level));
        out.push_str("  ");
        if let Some(p) = plugin {
            out.push_str(p);
            out.push_str("  ");
        }
        out.push_str(&line.message);
        out.push('\n');
    }
    out
}

/// One log line: time, level, optional plugin name, then message.
pub(super) fn log_row(ui: &mut Ui, palette: &Palette, line: &LogLine, plugin: Option<&str>) {
    let color = match line.level {
        LogLevel::Error => palette.danger,
        LogLevel::Warn => palette.warning,
        LogLevel::Info => palette.text,
        LogLevel::Debug => palette.dim,
    };
    let mut job = egui::text::LayoutJob::default();
    let mut part = |text: String, font: egui::FontId, color: Color32| {
        job.append(
            &text,
            0.0,
            egui::TextFormat {
                font_id: font,
                color,
                ..Default::default()
            },
        );
    };
    part(
        format!("{}  ", log_time(line.at)),
        egui::FontId::monospace(11.0),
        palette.dim,
    );
    part(
        format!("{:<5}  ", level_name(line.level)),
        egui::FontId::monospace(11.0),
        color,
    );
    if let Some(plugin) = plugin {
        part(
            format!("{plugin}  "),
            theme::semibold(11.5),
            palette.secondary,
        );
    }
    part(line.message.clone(), theme::regular(11.5), color);
    ui.add(egui::Label::new(job).wrap());
}
