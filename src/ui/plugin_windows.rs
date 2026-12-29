//! Plugins' own windows (Electron's `BrowserWindow`, see
//! `src/luna/page.rs`): each window a plugin opens is a native window of
//! its own (an egui deferred viewport), where its page's document is drawn
//! by the same renderer as plugin elements in the app
//! ([`super::plugin_slots::page`]), with the page's own overlay, variables
//! and viewport ([`super::plugin_dom::with_page`]). Clicks, the pointer and
//! the keyboard there go back to the page's listeners; `-webkit-app-region: drag` moves
//! a frameless window; closing it asks the plugin, as Electron does.
//!
//! A window repaints only when its page changed or the user acts on it,
//! without the app's window. While its page animates (a transition, an
//! animation, a layout settling) it draws at most 60 frames a second with
//! the keyboard focus and 30 without, and none while minimised or covered
//! (`pace`). With no plugin window open, a frame here is one atomic load.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use egui::{Rect, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};

use crate::luna::Luna;
use crate::luna::dom::{DomEvent, DomOverlay, DomTarget, HostTree, Style, VNode};
use crate::luna::page::{PageWindow, WindowSpec};

use super::plugin_dom::{self, HoverKey, PageScope};
use super::plugin_slots::{self, css};

type OpenedBounds = ([f32; 2], Option<[f32; 2]>);

/// The UI's own state for one window, kept from pass to pass.
#[derive(Default)]
struct Win {
    /// The overlay version `root` and `canvas` were made from: the page's
    /// root element with the canvas's background taken off, and that
    /// background (see [`prepare`]).
    prepared: Option<(u64, Arc<VNode>, Arc<Style>)>,
    /// The overlay version the window last drew.
    drawn: u64,
    hovered: HashSet<HoverKey>,
    /// The `:hover` target last told to the page.
    hover_sent: Option<DomTarget>,
    /// The tree last sent to the page.
    sent: Option<Arc<HostTree>>,
    bounds: Option<[f32; 4]>,
    /// The display under the window's middle (see [`crate::luna::screen`]).
    display: Option<u32>,
    focused: Option<bool>,
    /// The size and place the window was opened with (the builder keeps
    /// them, so egui never moves the window back by itself).
    opened: Option<OpenedBounds>,
    /// The spec's `placed`, `raised`, and `retopped` counters already carried out.
    placed: u64,
    raised: u64,
    retopped: u64,
    /// Dynamic window properties already applied to the native viewport.
    always_on_top: Option<bool>,
    always_on_top_level: Option<String>,
    visible: Option<bool>,
    resizable: Option<bool>,
    mouse_passthrough: Option<bool>,
    focusable: Option<bool>,
    opacity: Option<f32>,
    title: Option<String>,
    /// Native Win32 HWND cached for this deferred viewport (UI thread only).
    #[cfg(target_os = "windows")]
    hwnd: Option<isize>,
    /// Last `WS_EX_NOACTIVATE` bit applied directly to `hwnd`.
    #[cfg(target_os = "windows")]
    applied_noactivate: Option<bool>,
    /// Last opacity applied via `WS_EX_LAYERED` + `SetLayeredWindowAttributes`.
    #[cfg(target_os = "windows")]
    applied_opacity: Option<f32>,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<u32, Win>> = RefCell::new(HashMap::new());
}

/// Whether a see-through plugin window is open (the windows' clear colour
/// must then be transparent; see the app's `clear_color`).
static TRANSPARENT_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether a see-through plugin window is open.
pub fn transparent_open() -> bool {
    TRANSPARENT_OPEN.load(Ordering::Relaxed)
}

/// The native window of plugin window `window` (its `BrowserWindow` id).
pub fn viewport_id(window: u32) -> ViewportId {
    ViewportId::from_hash_of(("luna-plugin-window", window))
}

/// Show the plugins' open windows; call once per pass of the app's window.
pub fn show(ctx: &egui::Context, luna: Option<&Luna>) {
    #[cfg(target_os = "windows")]
    win32::capture_root_hwnd(ctx);

    let windows = luna.map(Luna::plugin_windows).unwrap_or_default();
    if windows.is_empty() {
        plugin_dom::keep_pages(&[]);
        if TRANSPARENT_OPEN.load(Ordering::Relaxed) {
            TRANSPARENT_OPEN.store(false, Ordering::Relaxed);
        }
        WINDOWS.with(|w| {
            let mut w = w.borrow_mut();
            if !w.is_empty() {
                w.clear();
            }
        });
        #[cfg(target_os = "windows")]
        win32::sync_taskbar_hook();
        return;
    }
    TRANSPARENT_OPEN.store(
        windows.iter().any(|w| w.spec().transparent),
        Ordering::Relaxed,
    );
    WINDOWS.with(|m| {
        m.borrow_mut()
            .retain(|id, _| windows.iter().any(|w| w.id == *id))
    });
    plugin_dom::keep_pages(&windows.iter().map(|w| w.id).collect::<Vec<_>>());
    for w in windows {
        let spec = w.spec();
        let id = viewport_id(w.id);
        if !w.has_waker() {
            let c = ctx.clone();
            let weak = Arc::downgrade(&w);
            let last_visible = Arc::new(AtomicBool::new(spec.visible));
            w.set_waker(Arc::new(move || {
                c.request_repaint_of(id);
                if let Some(page) = weak.upgrade() {
                    let now_visible = page.spec().visible;
                    let prev_visible = last_visible.swap(now_visible, Ordering::AcqRel);
                    if prev_visible != now_visible {
                        c.request_repaint_of(ViewportId::ROOT);
                    }
                }
            }));
        }
        let builder = WINDOWS.with(|m| {
            let mut m = m.borrow_mut();
            let win = m.entry(w.id).or_default();
            #[cfg(target_os = "windows")]
            let native_hwnd = win32::valid_hwnd(win.hwnd);
            #[cfg(not(target_os = "windows"))]
            let native_hwnd: Option<isize> = None;
            let sync =
                sync_window_commands(win, &spec, dev_place().is_some(), native_hwnd.is_some());
            for cmd in sync.cmds {
                ctx.send_viewport_cmd_to(id, cmd);
            }
            #[cfg(target_os = "windows")]
            if let Some(hwnd) = native_hwnd {
                win32::apply_native_state(win, hwnd, &spec, sync.retop);
            }
            builder(&spec, sync.opened)
        });
        let page = w.clone();
        ctx.show_viewport_deferred(id, builder, move |ui, _| draw(ui, &page));
    }
    #[cfg(target_os = "windows")]
    win32::sync_taskbar_hook();
}

/// Output of [`sync_window_commands`].
struct SyncResult {
    opened: OpenedBounds,
    cmds: Vec<ViewportCommand>,
    /// True when the caller should re-assert z-order directly via native HWND
    /// ops (`SetWindowPos`) instead of toggling `ViewportCommand::WindowLevel`.
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    retop: bool,
}

/// Whether `always_on_top_level` requests an elevated z-order band (above
/// normal topmost windows such as the taskbar).
#[cfg(any(target_os = "windows", test))]
fn is_elevated_topmost_level(level: Option<&str>) -> bool {
    matches!(
        level,
        Some("screen-saver" | "pop-up-menu" | "status" | "main-menu")
    )
}

/// Whether an open plugin window needs the foreground taskbar z-order hook.
#[cfg(any(target_os = "windows", test))]
fn should_watch_taskbar(spec: &WindowSpec, intersects_tray: bool) -> bool {
    spec.visible
        && spec.always_on_top
        && (is_elevated_topmost_level(spec.always_on_top_level.as_deref()) || intersects_tray)
}

/// Synchronizes post-open [`WindowSpec`] updates into [`ViewportCommand`]s for
/// the native viewport. On the very first pass (`win.opened` empty), records
/// the initial state handled by [`builder`] and emits no extra commands.
fn sync_window_commands(
    win: &mut Win,
    spec: &WindowSpec,
    dev_placed: bool,
    native_retop: bool,
) -> SyncResult {
    if let Some(opened) = win.opened {
        let mut cmds = Vec::new();
        let mut retop = false;
        // What the plugin asked for after opening it. A development place
        // (`TIDALFAST_PLUGIN_WINDOW_POS`) keeps the window there.
        if spec.placed != win.placed {
            win.placed = spec.placed;
            if let (Some(x), Some(y)) = (spec.x, spec.y)
                && !dev_placed
            {
                cmds.push(ViewportCommand::OuterPosition(egui::pos2(x, y)));
            }
            cmds.push(ViewportCommand::InnerSize(egui::vec2(
                spec.width,
                spec.height,
            )));
        }
        if spec.raised != win.raised {
            win.raised = spec.raised;
            cmds.push(ViewportCommand::Focus);
        }
        if win.visible != Some(spec.visible) {
            win.visible = Some(spec.visible);
            cmds.push(ViewportCommand::Visible(spec.visible));
        }
        if win.resizable != Some(spec.resizable) {
            win.resizable = Some(spec.resizable);
            cmds.push(ViewportCommand::Resizable(spec.resizable));
        }
        if win.mouse_passthrough != Some(spec.mouse_passthrough) {
            win.mouse_passthrough = Some(spec.mouse_passthrough);
            cmds.push(ViewportCommand::MousePassthrough(spec.mouse_passthrough));
        }
        if win.focusable != Some(spec.focusable) {
            win.focusable = Some(spec.focusable);
        }
        if win.opacity != Some(spec.opacity) {
            win.opacity = Some(spec.opacity);
        }
        if win.always_on_top_level != spec.always_on_top_level {
            win.always_on_top_level = spec.always_on_top_level.clone();
        }
        if win.title.as_deref() != Some(spec.title.as_str()) {
            win.title = Some(spec.title.clone());
            let title = if spec.title.is_empty() {
                "Tidalfast".to_string()
            } else {
                spec.title.clone()
            };
            cmds.push(ViewportCommand::Title(title));
        }
        if win.always_on_top != Some(spec.always_on_top) {
            win.always_on_top = Some(spec.always_on_top);
            win.retopped = spec.retopped;
            cmds.push(ViewportCommand::WindowLevel(if spec.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }));
            if native_retop && spec.always_on_top {
                retop = true;
            }
        } else if spec.retopped != win.retopped {
            win.retopped = spec.retopped;
            if native_retop {
                retop = true;
            } else if spec.always_on_top {
                // Non-Windows fallback: toggling Normal -> AlwaysOnTop re-asserts
                // topmost z-order without stealing focus.
                cmds.push(ViewportCommand::WindowLevel(WindowLevel::Normal));
                cmds.push(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
            } else {
                // Non-Windows fallback: raising a normal window without focus.
                cmds.push(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
                cmds.push(ViewportCommand::WindowLevel(WindowLevel::Normal));
            }
        }
        return SyncResult {
            opened,
            cmds,
            retop,
        };
    }
    let opened = (
        [spec.width, spec.height],
        spec.x.zip(spec.y).map(|(x, y)| [x, y]),
    );
    win.opened = Some(opened);
    win.placed = spec.placed;
    win.raised = spec.raised;
    win.retopped = spec.retopped;
    win.always_on_top = Some(spec.always_on_top);
    win.always_on_top_level = spec.always_on_top_level.clone();
    win.visible = Some(spec.visible);
    win.resizable = Some(spec.resizable);
    win.mouse_passthrough = Some(spec.mouse_passthrough);
    win.focusable = Some(spec.focusable);
    win.opacity = Some(spec.opacity);
    win.title = Some(spec.title.clone());
    SyncResult {
        opened,
        cmds: Vec::new(),
        retop: false,
    }
}

/// The native window for `spec`, opened at `opened` (size, place).
fn builder(spec: &WindowSpec, opened: OpenedBounds) -> ViewportBuilder {
    let title = if spec.title.is_empty() {
        "Tidalfast"
    } else {
        spec.title.as_str()
    };
    let mut b = ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([opened.0[0].max(1.0), opened.0[1].max(1.0)])
        .with_decorations(spec.frame)
        .with_transparent(spec.transparent)
        .with_resizable(spec.resizable)
        .with_taskbar(!spec.skip_taskbar)
        .with_visible(spec.visible)
        .with_active(spec.focusable)
        .with_mouse_passthrough(spec.mouse_passthrough)
        .with_window_level(if spec.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    if spec.min_width > 0.0 || spec.min_height > 0.0 {
        b = b.with_min_inner_size([spec.min_width, spec.min_height]);
    }
    if spec.max_width > 0.0 || spec.max_height > 0.0 {
        let max = |v: f32| if v > 0.0 { v } else { f32::INFINITY };
        b = b.with_max_inner_size([max(spec.max_width), max(spec.max_height)]);
    }
    if let Some(p) = dev_place().or(opened.1) {
        b = b.with_position(p);
    }
    if spec.transparent && !spec.frame {
        // Electron draws nothing around a see-through frameless window: no
        // shadow, and on Windows 11 none of the system's border or rounded
        // corners, so only what its page paints shows.
        b = b
            .with_has_shadow(false)
            .with_border_shown(false)
            .with_rounded_corners(false);
    }
    b
}

/// Development: `TIDALFAST_PLUGIN_WINDOW_POS` opens plugin windows at a
/// place of the developer's (off the screen in tests) and keeps them there
/// whatever the plugin asks later.
fn dev_place() -> Option<[f32; 2]> {
    let value = std::env::var("TIDALFAST_PLUGIN_WINDOW_POS").ok()?;
    let (x, y) = value.split_once(',')?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

/// Whether a CSS background paints anything.
fn paints(style: &Style) -> bool {
    style
        .background_color
        .as_deref()
        .and_then(css::color)
        .is_some_and(|c| c.a() > 0)
        || style
            .background_image
            .as_deref()
            .is_some_and(|b| !b.trim().eq_ignore_ascii_case("none") && !b.trim().is_empty())
}

/// The page's root element ready to draw, and the canvas's background:
/// the root's, or the body's when the root paints none, as CSS gives the
/// canvas; that element then does not paint it again.
fn prepare(overlay: &DomOverlay) -> Option<(Arc<VNode>, Arc<Style>)> {
    let root = overlay
        .injected
        .iter()
        .find(|i| i.anchor.is_empty())?
        .nodes
        .first()?;
    let mut root = root.clone();
    let mut canvas = Style::default();
    let mut take = |style: &mut Style| {
        canvas.background_color = style.background_color.take();
        canvas.background_image = style.background_image.take();
        canvas.background_position = style.background_position.clone();
        canvas.background_size = style.background_size.clone();
    };
    if paints(&root.style) {
        take(&mut root.style);
    } else if let Some(body) = root.children.iter_mut().find(|c| c.tag == "body")
        && paints(&body.style)
    {
        take(&mut body.style);
    }
    Some((Arc::new(root), Arc::new(canvas)))
}

/// The shortest time between two frames of an animating page: 60 frames a
/// second while its window has the keyboard focus, 30 while it has not (as
/// the app's own endless decorations are drawn).
const FRAME_FOCUSED: Duration = Duration::from_nanos(1_000_000_000 / 60);
const FRAME_UNFOCUSED: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// Asks for the page's next frame (`frame_in` seconds from now, what the
/// pass's drawing wanted) no sooner than the window's frame cap allows;
/// none while the window is minimised or covered (its next pass draws the
/// page as it is then: transitions and animations follow the clock).
fn pace(ctx: &egui::Context, frame_in: Option<f64>) {
    let Some(seconds) = frame_in else {
        return;
    };
    let (focused, unseen) = ctx.input(|i| {
        let v = i.viewport();
        (
            v.focused.unwrap_or(false),
            v.minimized.unwrap_or(false) || v.occluded.unwrap_or(false),
        )
    });
    if unseen {
        return;
    }
    let cap = if focused {
        FRAME_FOCUSED
    } else {
        FRAME_UNFOCUSED
    };
    crate::theme::repaint_after(ctx, Duration::from_secs_f64(seconds.max(0.0)).max(cap));
}

/// The keys pressed and released in the window this pass, as the page's
/// `keydown` and `keyup` (Chromium sends them to the focused element, else
/// the body, and they bubble to the document and the window).
fn key_events(ctx: &egui::Context) -> Vec<DomEvent> {
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers: m,
                } => {
                    let (dom_key, code) =
                        plugin_dom::dom_key_event(*key, *physical_key, *pressed, m.shift);
                    Some(DomEvent {
                        target: DomTarget::Host(String::new()),
                        kind: if *pressed { "keydown" } else { "keyup" }.into(),
                        data: serde_json::json!({
                            "key": dom_key, "code": code, "repeat": repeat,
                            "shiftKey": m.shift, "ctrlKey": m.ctrl, "altKey": m.alt,
                            "metaKey": m.mac_cmd,
                        }),
                    })
                }
                _ => None,
            })
            .collect()
    })
}

/// Whether a press at `p` moves the window: the innermost box with a
/// `-webkit-app-region` there decides (`regions` lists inner boxes first),
/// as Electron's drag and no-drag regions nest.
fn drags(regions: &[(Rect, bool)], p: egui::Pos2) -> bool {
    regions
        .iter()
        .find(|(r, _)| r.contains(p))
        .is_some_and(|(_, drag)| *drag)
}

/// Development (demo builds): `TIDALFAST_PLUGIN_WINDOW_STATS` logs how
/// many passes plugin windows made and what they cost, every 5 s.
#[cfg(feature = "demo")]
fn note_pass(window: u32, took: std::time::Duration) {
    use std::time::{Duration, Instant};
    thread_local! {
        static STATS: RefCell<(Option<Instant>, u32, Duration, Duration)> =
            const { RefCell::new((None, 0, Duration::ZERO, Duration::ZERO)) };
    }
    if std::env::var_os("TIDALFAST_PLUGIN_WINDOW_STATS").is_none() {
        return;
    }
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        let since = *s.0.get_or_insert_with(Instant::now);
        s.1 += 1;
        s.2 += took;
        s.3 = s.3.max(took);
        if since.elapsed() >= Duration::from_secs(5) {
            log::info!(
                "plugin window {window}: {} passes in {:.1} s, mean {:.2} ms, max {:.2} ms",
                s.1,
                since.elapsed().as_secs_f32(),
                s.2.as_secs_f64() * 1000.0 / f64::from(s.1.max(1)),
                s.3.as_secs_f64() * 1000.0
            );
            *s = (Some(Instant::now()), 0, Duration::ZERO, Duration::ZERO);
        }
    });
}

fn pointer_target(pointer_node_id: Option<u64>) -> DomTarget {
    pointer_node_id.map_or(DomTarget::Host(String::new()), DomTarget::Node)
}

/// `:active` events for a plugin window: the primary button's press on the
/// element under the pointer and its release (matching `plugin_dom::end`).
fn active_events(
    ctx: &egui::Context,
    overlay: &DomOverlay,
    pointer_node_id: Option<u64>,
) -> Vec<DomEvent> {
    if !overlay.active {
        return Vec::new();
    }
    let (pressed, released) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
    let mut out = Vec::new();
    for (down, happened) in [(true, pressed), (false, released)] {
        if happened {
            let target = if down {
                pointer_target(pointer_node_id)
            } else {
                DomTarget::Host(String::new())
            };
            out.push(DomEvent {
                target,
                kind: "active".into(),
                data: serde_json::json!({ "down": down }),
            });
        }
    }
    out
}

fn page_host_tree(
    ctx: &egui::Context,
    rect: Rect,
    laid_out: u64,
    node_rects: Vec<(u64, [f32; 4])>,
) -> HostTree {
    HostTree {
        viewport: [rect.width(), rect.height()],
        light: crate::native_theme::active()
            .map_or_else(|| ctx.theme() == egui::Theme::Light, |nt| !nt.palette.dark),
        reduced_motion: crate::motion::reduced(ctx),
        laid_out,
        node_rects,
        ..HostTree::default()
    }
}

/// One pass of a plugin window.
fn draw(ui: &mut egui::Ui, w: &PageWindow) {
    #[cfg(feature = "demo")]
    let started = std::time::Instant::now();
    draw_pass(ui, w);
    #[cfg(feature = "demo")]
    note_pass(w.id, started.elapsed());
}

fn draw_pass(ui: &mut egui::Ui, w: &PageWindow) {
    let ctx = ui.ctx().clone();
    let spec = w.spec();
    let viewport = ctx.input(|i| {
        let v = i.viewport();
        (
            v.close_requested(),
            v.outer_rect.or(v.inner_rect),
            v.focused,
            v.native_pixels_per_point.unwrap_or(i.pixels_per_point),
        )
    });
    // Apply pending spec updates here as well as in `show()` so changes
    // (retop, bounds, opacity, hide) take effect immediately even while the
    // main window is idle or minimized.
    #[cfg(target_os = "windows")]
    let mut hook_dirty = false;
    WINDOWS.with(|m| {
        let mut m = m.borrow_mut();
        #[cfg(target_os = "windows")]
        let taken: Vec<isize> = m
            .iter()
            .filter(|(id, _)| **id != w.id)
            .filter_map(|(_, other)| other.hwnd)
            .collect();
        let win = m.entry(w.id).or_default();
        #[cfg(target_os = "windows")]
        let native_hwnd = {
            let prev = win.hwnd;
            let resolved = win32::resolve_child_hwnd(win, &spec, viewport.1, viewport.3, &taken);
            if prev != resolved {
                hook_dirty = true;
            }
            resolved
        };
        #[cfg(not(target_os = "windows"))]
        let native_hwnd: Option<isize> = None;
        #[cfg(target_os = "windows")]
        let prev_watch = (
            win.always_on_top,
            win.visible,
            win.always_on_top_level.clone(),
        );
        let sync = sync_window_commands(win, &spec, dev_place().is_some(), native_hwnd.is_some());
        #[cfg(target_os = "windows")]
        if prev_watch
            != (
                win.always_on_top,
                win.visible,
                win.always_on_top_level.clone(),
            )
        {
            hook_dirty = true;
        }
        for cmd in sync.cmds {
            ctx.send_viewport_cmd(cmd);
        }
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = native_hwnd {
            win32::apply_native_state(win, hwnd, &spec, sync.retop);
        }
    });
    let rect = ui.max_rect();
    if !spec.transparent {
        let back = spec
            .background_color
            .as_deref()
            .and_then(css::color)
            .unwrap_or_else(|| {
                crate::native_theme::active()
                    .map(|nt| nt.palette.window)
                    .unwrap_or_else(|| {
                        if ctx.theme() == egui::Theme::Light {
                            crate::theme::Palette::light().window
                        } else {
                            crate::theme::Palette::dark().window
                        }
                    })
            });
        ui.painter().rect_filled(rect, 0.0, back);
    }
    let overlay = w.overlay();
    // The page's fonts (an icon font its linked sheet declares) load and
    // install even while the app's window is not drawn.
    plugin_dom::page_overlay(w.id, &overlay);
    plugin_dom::fonts_tick(&ctx);
    let (root, canvas, hovered, version_changed) = WINDOWS.with(|m| {
        let mut m = m.borrow_mut();
        let win = m.entry(w.id).or_default();
        if win
            .prepared
            .as_ref()
            .is_none_or(|(v, _, _)| *v != overlay.version)
        {
            win.prepared = prepare(&overlay).map(|(r, c)| (overlay.version, r, c));
        }
        let changed = win.drawn != overlay.version;
        win.drawn = overlay.version;
        (
            win.prepared.as_ref().map(|(_, r, _)| r.clone()),
            win.prepared.as_ref().map(|(_, _, c)| c.clone()),
            std::mem::take(&mut win.hovered),
            changed,
        )
    });
    if version_changed {
        w.drawing_boxes(overlay.version);
    }
    let scope = PageScope {
        vars: overlay.vars.clone_arc(),
        overlay: overlay.clone(),
        viewport: [rect.width(), rect.height()],
        hovered,
        ..PageScope::default()
    };
    let ((), scope) = plugin_dom::with_page(scope, || {
        if let (Some(root), Some(canvas)) = (&root, &canvas) {
            plugin_slots::page(ui, root, canvas, rect);
        }
    });
    pace(&ctx, scope.frame_in);
    let keys = key_events(&ctx);
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    if ctx.input(|i| i.pointer.primary_pressed())
        && pointer.is_some_and(|p| drags(&scope.regions, p))
    {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let pointer_id = scope.pointer_node.map(|(id, _, _)| id);
    // `:hover` follows the element under the pointer.
    let hover = overlay.hover.then(|| pointer_target(pointer_id));
    let active = active_events(&ctx, &overlay, pointer_id);
    let tree = page_host_tree(&ctx, rect, overlay.version, scope.node_rects);
    WINDOWS.with(|m| {
        let mut m = m.borrow_mut();
        let win = m.entry(w.id).or_default();
        win.hovered = scope.hovered_now;
        if let Some(t) = hover
            && win.hover_sent.as_ref() != Some(&t)
        {
            win.hover_sent = Some(t.clone());
            w.dom_event(DomEvent {
                target: t,
                kind: "hover".into(),
                data: serde_json::Value::Null,
            });
        }
        for e in active.into_iter().chain(scope.events).chain(keys) {
            w.dom_event(e);
        }
        if win.sent.as_deref() != Some(&tree) {
            // Kept to compare the next pass's with and reconciled by the
            // page's runtime: one tree, shared.
            let tree = Arc::new(tree);
            win.sent = Some(Arc::clone(&tree));
            w.sync_dom(tree);
        }
        let (close, outer, focused, native) = viewport;
        if close {
            // The plugin decides (`close` can be cancelled); it closes the
            // window when it lets it go.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            w.user_close();
        }
        if let Some(r) = outer {
            let b = [r.min.x, r.min.y, r.width(), r.height()];
            if win.bounds != Some(b) {
                win.bounds = Some(b);
                #[cfg(target_os = "windows")]
                {
                    hook_dirty = true;
                }
                w.user_bounds(b);
                // The monitors are in physical pixels.
                let middle = r.center();
                win.display = crate::luna::screen::display_at(
                    f64::from(middle.x * native),
                    f64::from(middle.y * native),
                );
            }
        }
        w.set_screen(win.display, ctx.pixels_per_point());
        if let Some(f) = focused
            && win.focused != Some(f)
        {
            win.focused = Some(f);
            w.user_focus(f);
        }
    });
    #[cfg(target_os = "windows")]
    if hook_dirty {
        win32::sync_taskbar_hook();
    }
}

/// Win32 HWND z-order, non-activating style, opacity, and zero-idle-CPU
/// foreground taskbar z-order watch for plugin windows. All calls run on the
/// UI thread.
#[cfg(target_os = "windows")]
mod win32 {
    use std::cell::{Cell, RefCell};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EVENT_SYSTEM_FOREGROUND, EnumThreadWindows, FindWindowExW, FindWindowW, GA_ROOT,
        GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetParent, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowTextW, HWND_TOP, HWND_TOPMOST, IsWindow,
        IsWindowVisible, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE,
        SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, WINEVENT_OUTOFCONTEXT,
        WS_EX_LAYERED, WS_EX_NOACTIVATE,
    };
    use windows_sys::core::BOOL;

    use super::{WINDOWS, Win, should_watch_taskbar};
    use crate::luna::page::WindowSpec;

    const MAX_Z_WALK: usize = 4096;

    thread_local! {
        static ROOT_HWND: Cell<isize> = const { Cell::new(0) };
        static TASKBAR_HOOK: Cell<HWINEVENTHOOK> = const { Cell::new(std::ptr::null_mut()) };
        static WATCHED_HWNDS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn valid_hwnd(raw: Option<isize>) -> Option<isize> {
        let h = raw.filter(|&v| v != 0)?;
        // SAFETY: `IsWindow` safely validates any HWND value on Windows.
        (unsafe { IsWindow(h as HWND) } != 0).then_some(h)
    }

    fn utf16_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        // SAFETY: `buf` is valid writable memory of length 128.
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    fn window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: `buf` is valid writable memory of length 256.
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    fn window_rect(hwnd: HWND) -> Option<RECT> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid out pointer.
        (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some(rect)
    }

    fn is_system_helper_class(class: &str) -> bool {
        matches!(
            class,
            "IME"
                | "MSCTFIME UI"
                | "CicMarshalWndClass"
                | "OleMainThreadWndClass"
                | "GDI+ Hook Window Class"
                | "tooltips_class32"
                | "MS_WebcheckMonitor"
                | "DummyDWMListenerWindow"
        )
    }

    fn is_tray_class(class: &str) -> bool {
        class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd"
    }

    fn enum_thread_top_level() -> Vec<HWND> {
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` points to the local `Vec<HWND>` below for the
            // synchronous duration of `EnumThreadWindows`.
            let list = unsafe { &mut *(lparam as *mut Vec<HWND>) };
            if unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd && unsafe { GetParent(hwnd) }.is_null()
            {
                list.push(hwnd);
            }
            1
        }
        let mut list = Vec::new();
        // SAFETY: enumerating windows of the current UI thread with a valid
        // callback and stack pointer.
        unsafe {
            EnumThreadWindows(
                GetCurrentThreadId(),
                Some(cb),
                &mut list as *mut Vec<HWND> as LPARAM,
            );
        }
        list
    }

    fn rect_distance(r: RECT, target: [i32; 4]) -> i64 {
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        i64::from((r.left - target[0]).abs())
            + i64::from((r.top - target[1]).abs())
            + i64::from((w - target[2]).abs())
            + i64::from((h - target[3]).abs())
    }

    /// Captures and caches the main application viewport's HWND on the UI thread.
    pub(super) fn capture_root_hwnd(ctx: &egui::Context) {
        if valid_hwnd(Some(ROOT_HWND.get())).is_some() {
            return;
        }
        let (outer, scale) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.outer_rect.or(v.inner_rect),
                v.native_pixels_per_point.unwrap_or(i.pixels_per_point),
            )
        });
        let target = outer.map(|r| {
            [
                (r.min.x * scale).round() as i32,
                (r.min.y * scale).round() as i32,
                (r.width() * scale).round() as i32,
                (r.height() * scale).round() as i32,
            ]
        });
        let taken: Vec<isize> =
            WINDOWS.with(|m| m.borrow().values().filter_map(|win| win.hwnd).collect());
        let mut best: Option<(i64, HWND)> = None;
        for hwnd in enum_thread_top_level() {
            let raw = hwnd as isize;
            if taken.contains(&raw) {
                continue;
            }
            let cls = class_name(hwnd);
            if is_system_helper_class(&cls) {
                continue;
            }
            let Some(r) = window_rect(hwnd) else {
                continue;
            };
            if r.right - r.left <= 0 || r.bottom - r.top <= 0 {
                continue;
            }
            let mut score = if cls == "Window Class" { 0 } else { 2000 };
            if let Some(t) = target {
                score += rect_distance(r, t);
            }
            if best.is_none_or(|(best_score, _)| score < best_score) {
                best = Some((score, hwnd));
            }
        }
        if let Some((_, hwnd)) = best {
            ROOT_HWND.set(hwnd as isize);
        }
    }

    /// Locates and caches the native Win32 HWND of a deferred plugin viewport.
    pub(super) fn resolve_child_hwnd(
        win: &mut Win,
        spec: &WindowSpec,
        outer: Option<egui::Rect>,
        scale: f32,
        taken: &[isize],
    ) -> Option<isize> {
        let root = ROOT_HWND.get();
        if let Some(existing) = valid_hwnd(win.hwnd).filter(|&h| h != root) {
            return Some(existing);
        }
        win.hwnd = None;
        win.applied_noactivate = None;
        win.applied_opacity = None;

        let expected_title = if spec.title.is_empty() {
            "Tidalfast"
        } else {
            spec.title.as_str()
        };
        let target = outer.map(|r| {
            [
                (r.min.x * scale).round() as i32,
                (r.min.y * scale).round() as i32,
                (r.width() * scale).round() as i32,
                (r.height() * scale).round() as i32,
            ]
        });
        let expected_size = [
            (spec.width * scale).round() as i32,
            (spec.height * scale).round() as i32,
        ];
        let mut best: Option<(i64, HWND)> = None;
        for hwnd in enum_thread_top_level() {
            let raw = hwnd as isize;
            if raw == root || taken.contains(&raw) {
                continue;
            }
            let cls = class_name(hwnd);
            if is_system_helper_class(&cls) {
                continue;
            }
            let Some(r) = window_rect(hwnd) else {
                continue;
            };
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            if w <= 0 || h <= 0 {
                continue;
            }
            let mut score = if cls == "Window Class" { 0 } else { 4000 };
            if let Some(t) = target {
                let d = rect_distance(r, t);
                if d > 256 {
                    continue;
                }
                score += d;
            } else {
                let d = i64::from((w - expected_size[0]).abs())
                    + i64::from((h - expected_size[1]).abs());
                if d > 256 {
                    continue;
                }
                score += d;
            }
            if window_title(hwnd) == expected_title {
                score -= 200;
            }
            // SAFETY: query on a valid window handle from this thread.
            let visible = unsafe { IsWindowVisible(hwnd) } != 0;
            if visible == spec.visible {
                score -= 50;
            }
            if best.is_none_or(|(best_score, _)| score < best_score) {
                best = Some((score, hwnd));
            }
        }
        if let Some((_, hwnd)) = best {
            let raw = hwnd as isize;
            win.hwnd = Some(raw);
            return Some(raw);
        }
        None
    }

    /// Applies `WS_EX_NOACTIVATE`, opacity (`WS_EX_LAYERED` +
    /// `SetLayeredWindowAttributes`), and direct `SetWindowPos` z-order
    /// re-assertion to a plugin window HWND without activating or flickering it.
    pub(super) fn apply_native_state(
        win: &mut Win,
        hwnd_raw: isize,
        spec: &WindowSpec,
        retop: bool,
    ) {
        let hwnd = hwnd_raw as HWND;
        let want_noactivate = !spec.focusable;
        if win.applied_noactivate != Some(want_noactivate) {
            // SAFETY: `hwnd` belongs to this UI thread and was validated by `IsWindow`.
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let next = if want_noactivate {
                    ex | (WS_EX_NOACTIVATE as isize)
                } else {
                    ex & !(WS_EX_NOACTIVATE as isize)
                };
                if next != ex {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
                }
            }
            win.applied_noactivate = Some(want_noactivate);
        }

        // Only enable `WS_EX_LAYERED` + `SetLayeredWindowAttributes` when
        // opacity < 0.999 so per-pixel transparent DWM compositing is never
        // clobbered on normal `transparent: true, opacity: 1.0` windows.
        let opacity = spec.opacity.clamp(0.0, 1.0);
        if opacity < 0.999 {
            let prev_alpha = win
                .applied_opacity
                .map(|p| (p.clamp(0.0, 1.0) * 255.0).round() as u8);
            let alpha = (opacity * 255.0).round() as u8;
            if prev_alpha != Some(alpha) {
                // SAFETY: `hwnd` belongs to this UI thread and was validated by `IsWindow`.
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    if (ex as u32) & WS_EX_LAYERED == 0 {
                        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_LAYERED as isize));
                    }
                    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                }
                win.applied_opacity = Some(opacity);
            }
        } else if win.applied_opacity.is_some_and(|p| p < 0.999) {
            // Restore full opacity and clear `WS_EX_LAYERED` that we added.
            // SAFETY: `hwnd` belongs to this UI thread and was validated by `IsWindow`.
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                if (ex as u32) & WS_EX_LAYERED != 0 {
                    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
                }
            }
            win.applied_opacity = Some(1.0);
        }

        if retop {
            let after = if spec.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_TOP
            };
            // SAFETY: `hwnd` belongs to this UI thread and was validated by `IsWindow`.
            unsafe {
                SetWindowPos(
                    hwnd,
                    after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
    }

    fn rects_overlap(a: RECT, b: RECT) -> bool {
        a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
    }

    fn intersects_tray(hwnd: HWND) -> bool {
        let Some(r) = window_rect(hwnd) else {
            return false;
        };
        let primary_cls = utf16_z("Shell_TrayWnd");
        // SAFETY: valid NUL-terminated UTF-16 class name.
        let primary = unsafe { FindWindowW(primary_cls.as_ptr(), std::ptr::null()) };
        if !primary.is_null() && window_rect(primary).is_some_and(|tray| rects_overlap(r, tray)) {
            return true;
        }
        let sec_cls = utf16_z("Shell_SecondaryTrayWnd");
        let mut prev: HWND = std::ptr::null_mut();
        for _ in 0..32 {
            // SAFETY: valid NUL-terminated UTF-16 class name.
            let next = unsafe {
                FindWindowExW(
                    std::ptr::null_mut(),
                    prev,
                    sec_cls.as_ptr(),
                    std::ptr::null(),
                )
            };
            if next.is_null() {
                break;
            }
            if window_rect(next).is_some_and(|tray| rects_overlap(r, tray)) {
                return true;
            }
            prev = next;
        }
        false
    }

    /// Installs or removes the UI-thread `EVENT_SYSTEM_FOREGROUND` hook so it
    /// runs ONLY while at least one visible topmost plugin window sits at an
    /// elevated z-order level or overlaps a Windows taskbar.
    pub(super) fn sync_taskbar_hook() {
        let watched: Vec<isize> = WINDOWS.with(|m| {
            m.borrow()
                .values()
                .filter_map(|win| {
                    let hwnd = valid_hwnd(win.hwnd)?;
                    let spec = WindowSpec {
                        visible: win.visible.unwrap_or(false),
                        always_on_top: win.always_on_top.unwrap_or(false),
                        always_on_top_level: win.always_on_top_level.clone(),
                        ..WindowSpec::default()
                    };
                    should_watch_taskbar(&spec, intersects_tray(hwnd as HWND)).then_some(hwnd)
                })
                .collect()
        });
        WATCHED_HWNDS.with(|list| *list.borrow_mut() = watched.clone());
        let current = TASKBAR_HOOK.get();
        if watched.is_empty() {
            if !current.is_null() {
                // SAFETY: handle returned by `SetWinEventHook` on this thread.
                unsafe { UnhookWinEvent(current) };
                TASKBAR_HOOK.set(std::ptr::null_mut());
            }
            return;
        }
        if current.is_null() {
            // SAFETY: out-of-context hook with a plain `extern "system"` callback
            // on the UI thread; unhooked as soon as no qualifying windows remain.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(on_foreground_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !hook.is_null() {
                TASKBAR_HOOK.set(hook);
            }
        }
    }

    /// On foreground changes, walks windows above each watched topmost widget
    /// and re-asserts `HWND_TOPMOST` ONLY if a Windows taskbar sits above it.
    unsafe extern "system" fn on_foreground_event(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let targets = WATCHED_HWNDS.with(|list| list.borrow().clone());
        for raw in targets {
            let hwnd = raw as HWND;
            // SAFETY: validating and querying window state on the UI thread.
            if unsafe { IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 } {
                continue;
            }
            let mut tray_above = false;
            // SAFETY: `GetWindow(GW_HWNDPREV)` walks z-order upward safely.
            let mut cur = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
            for _ in 0..MAX_Z_WALK {
                if cur.is_null() || cur == hwnd {
                    break;
                }
                if is_tray_class(&class_name(cur)) {
                    tray_above = true;
                    break;
                }
                cur = unsafe { GetWindow(cur, GW_HWNDPREV) };
            }
            if tray_above {
                // SAFETY: `hwnd` was validated above; `SWP_NOACTIVATE` keeps
                // keyboard focus undisturbed.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "plugin_page_tests.rs"]
mod page_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luna::dom::{Injected, Position};
    use egui::{Pos2, vec2};

    fn node(id: u64, tag: &str, style: Style, children: Vec<VNode>) -> VNode {
        VNode {
            id,
            tag: tag.into(),
            style,
            children,
            ..VNode::default()
        }
    }

    /// A page: `<html><body><button>Go</button></body></html>`, the body a
    /// drag region, the button not, and listening for clicks.
    fn page_overlay() -> DomOverlay {
        let label = VNode {
            id: 104,
            tag: "#text".into(),
            text: Some("Go".into()),
            ..VNode::default()
        };
        let mut button = node(
            103,
            "button",
            Style {
                width: Some("80px".into()),
                height: Some("30px".into()),
                app_region: Some("no-drag".into()),
                background_color: Some("rgb(255, 107, 53)".into()),
                ..Style::default()
            },
            vec![label],
        );
        button.listens = vec!["click".into()];
        let body = node(
            102,
            "body",
            Style {
                display: Some("block".into()),
                margin: Some("8px".into()),
                height: Some("100px".into()),
                app_region: Some("drag".into()),
                background_color: Some("rgb(10, 20, 30)".into()),
                ..Style::default()
            },
            vec![button],
        );
        let html = node(101, "html", Style::default(), vec![body]);
        DomOverlay {
            version: 1,
            injected: vec![Injected {
                anchor: String::new(),
                position: Position::Append,
                nodes: vec![html],
            }],
            ..DomOverlay::default()
        }
    }

    /// The body's background covers the whole window when the root has
    /// none (and the body does not paint it again); the root's wins.
    #[test]
    fn the_canvas_takes_the_roots_or_the_bodys_background() {
        let o = page_overlay();
        let (root, canvas) = prepare(&o).unwrap();
        assert_eq!(canvas.background_color.as_deref(), Some("rgb(10, 20, 30)"));
        assert_eq!(root.children[0].style.background_color, None);
        let mut o = page_overlay();
        o.injected[0].nodes[0].style.background_color = Some("white".into());
        let (root, canvas) = prepare(&o).unwrap();
        assert_eq!(canvas.background_color.as_deref(), Some("white"));
        assert_eq!(
            root.children[0].style.background_color.as_deref(),
            Some("rgb(10, 20, 30)")
        );
        let mut o = page_overlay();
        o.injected[0].nodes[0].children[0].style.background_color = Some("transparent".into());
        assert_eq!(prepare(&o).unwrap().1.background_color, None);
    }

    /// A see-through frameless window leaves out the system's shadow,
    /// border and rounded corners (Windows 11 draws them around frameless
    /// windows too); a window with a frame, or an opaque one, keeps the
    /// system's look.
    #[test]
    fn a_see_through_frameless_window_has_no_frame_of_the_systems() {
        let opened = ([250.0, 42.0], None);
        let widget = WindowSpec {
            transparent: true,
            frame: false,
            ..WindowSpec::default()
        };
        let b = builder(&widget, opened);
        assert_eq!(b.transparent, Some(true));
        assert_eq!(b.decorations, Some(false));
        assert_eq!(b.has_shadow, Some(false));
        assert_eq!(b.border_shown, Some(false));
        assert_eq!(b.rounded_corners, Some(false));
        for spec in [
            WindowSpec {
                frame: false,
                ..WindowSpec::default()
            },
            WindowSpec {
                transparent: true,
                ..WindowSpec::default()
            },
        ] {
            let b = builder(&spec, opened);
            assert_eq!(
                (b.has_shadow, b.border_shown, b.rounded_corners),
                (None, None, None),
                "{spec:?}"
            );
        }
    }

    /// A click on the page's button goes to the page (its element, by id),
    /// never to the app's document; the body is a drag region, the button
    /// is not.
    #[test]
    fn a_click_in_a_page_goes_to_the_page_and_regions_nest() {
        let mut o = page_overlay();
        o.measure = vec![101, 102, 103];
        let o = Arc::new(o);
        let (root, canvas) = prepare(&o).unwrap();
        let ctx = egui::Context::default();
        let size = vec2(300.0, 160.0);
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..egui::RawInput::default()
        };
        // The button sits at the body's 8-point margin.
        let at = Pos2::new(30.0, 20.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
        ];
        let mut events = Vec::new();
        let mut regions = Vec::new();
        let mut rects = Vec::new();
        let mut hovered = HashSet::new();
        let _ = plugin_dom::take_test_events();
        for frame in frames {
            let mut out = ctx.run_ui(input(frame), |ui| {
                let scope = PageScope {
                    overlay: o.clone(),
                    viewport: [size.x, size.y],
                    hovered: std::mem::take(&mut hovered),
                    ..PageScope::default()
                };
                let rect = ui.max_rect();
                let ((), scope) = plugin_dom::with_page(scope, || {
                    plugin_slots::page(ui, &root, &canvas, rect);
                });
                hovered = scope.hovered_now;
                events.extend(scope.events);
                regions = scope.regions;
                rects = scope.node_rects;
            });
            out.textures_delta.clear();
        }
        assert!(
            events
                .iter()
                .any(|e| e.kind == "click" && e.target == DomTarget::Node(103)),
            "{events:?} {rects:?} {regions:?}"
        );
        assert!(
            rects.contains(&(103, [8.0, 8.0, 80.0, 30.0])),
            "the button sits in the body's margin, the body fills the width: {rects:?}"
        );
        // The body's border box: the window's width less its 8-pixel
        // margins, as `getBoundingClientRect` gives it.
        assert!(
            rects.contains(&(102, [8.0, 8.0, 284.0, 100.0])),
            "{rects:?}"
        );
        assert!(
            plugin_dom::take_test_events().is_empty(),
            "nothing reached the app's document"
        );
        assert!(!plugin_dom::drawing_page());
        assert!(!drags(&regions, at), "the button is not a drag region");
        assert!(drags(&regions, Pos2::new(200.0, 60.0)), "{regions:?}");
        assert!(
            !drags(&regions, Pos2::new(299.0, 150.0)),
            "outside the body"
        );
    }

    /// Keys pressed in the window go to the page's document as `keydown`
    /// and `keyup` with the DOM's `key`, `code` and modifiers.
    #[test]
    fn keys_in_the_window_go_to_the_page() {
        let ctx = egui::Context::default();
        let key = |key, pressed, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let mut events = Vec::new();
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    key(egui::Key::Escape, true, egui::Modifiers::NONE),
                    key(egui::Key::A, true, egui::Modifiers::SHIFT),
                    key(egui::Key::Escape, false, egui::Modifiers::NONE),
                ],
                ..egui::RawInput::default()
            },
            |ui| events = key_events(ui.ctx()),
        );
        out.textures_delta.clear();
        let seen: Vec<_> = events
            .iter()
            .map(|e| {
                (
                    e.target.clone(),
                    e.kind.as_str(),
                    e.data["key"].clone(),
                    e.data["code"].clone(),
                    e.data["shiftKey"].clone(),
                )
            })
            .collect();
        let doc = DomTarget::Host(String::new());
        assert_eq!(
            seen,
            [
                (
                    doc.clone(),
                    "keydown",
                    "Escape".into(),
                    "Escape".into(),
                    false.into()
                ),
                (
                    doc.clone(),
                    "keydown",
                    "A".into(),
                    "KeyA".into(),
                    true.into()
                ),
                (doc, "keyup", "Escape".into(), "Escape".into(), false.into()),
            ]
        );
    }

    /// The frame delay egui reports after `passes` passes of the page in
    /// `o`, the window focused or not.
    fn frame_delay(o: &Arc<DomOverlay>, focused: bool, passes: usize) -> (Duration, Option<f64>) {
        let (root, canvas) = prepare(o).unwrap();
        let ctx = egui::Context::default();
        let size = vec2(300.0, 160.0);
        let mut last = (Duration::MAX, None);
        for _ in 0..passes {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..egui::RawInput::default()
            };
            input.viewports.insert(
                ViewportId::ROOT,
                egui::ViewportInfo {
                    focused: Some(focused),
                    ..egui::ViewportInfo::default()
                },
            );
            let mut frame_in = None;
            let mut out = ctx.run_ui(input, |ui| {
                let scope = PageScope {
                    overlay: o.clone(),
                    viewport: [size.x, size.y],
                    ..PageScope::default()
                };
                let rect = ui.max_rect();
                let ((), scope) = plugin_dom::with_page(scope, || {
                    plugin_slots::page(ui, &root, &canvas, rect);
                });
                frame_in = scope.frame_in;
                pace(ui.ctx(), scope.frame_in);
            });
            out.textures_delta.clear();
            last = (
                out.viewport_output[&ViewportId::ROOT].repaint_delay,
                frame_in,
            );
        }
        last
    }

    /// A page that animates (its button fading in over five seconds) asks
    /// for its next frame no sooner than the window's frame cap: a
    /// sixtieth of a second with the focus, a thirtieth without, not at
    /// every refresh the display (or, off-screen, the GPU) allows. A page
    /// at rest asks for none.
    #[test]
    fn an_animating_page_draws_at_the_windows_frame_cap() {
        let mut o = page_overlay();
        o.injected[0].nodes[0].children[0].children[0]
            .style
            .animation = Some("fade 5 0 1 normal linear running none".into());
        let opacity = |v: &str| Style {
            opacity: Some(v.into()),
            ..Style::default()
        };
        o.keyframes.insert(
            "fade".into(),
            vec![(0.0, opacity("0")), (1.0, opacity("1"))],
        );
        let o = Arc::new(o);
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let (focused, wanted) = frame_delay(&o, true, 4);
        assert_eq!(wanted, Some(0.0), "the fade wants every frame");
        assert!((16.0..17.5).contains(&ms(focused)), "{focused:?}");
        let (unfocused, _) = frame_delay(&o, false, 4);
        assert!((33.0..34.5).contains(&ms(unfocused)), "{unfocused:?}");
        let (rest, wanted) = frame_delay(&Arc::new(page_overlay()), true, 4);
        assert_eq!(wanted, None);
        assert!(rest > Duration::from_secs(1), "{rest:?}");
    }

    #[test]
    fn sync_window_commands_retops_without_focus_and_tracks_dynamic_properties() {
        let mut win = Win::default();
        let mut spec = WindowSpec {
            title: "Miniplayer".into(),
            width: 300.0,
            height: 40.0,
            always_on_top: true,
            always_on_top_level: Some("screen-saver".into()),
            visible: true,
            resizable: false,
            focusable: false,
            mouse_passthrough: false,
            opacity: 1.0,
            ..WindowSpec::default()
        };
        // Initial open records baseline without redundant commands.
        let init = sync_window_commands(&mut win, &spec, false, false);
        assert!(init.cmds.is_empty(), "{:?}", init.cmds);
        assert!(!init.retop);

        // Non-Windows fallback (`native_retop = false`): setAlwaysOnTop(true, "screen-saver")
        // or moveTop() on an already-topmost window bumps `retopped` and re-asserts
        // Normal -> AlwaysOnTop without Focus.
        spec.retopped += 1;
        let fallback = sync_window_commands(&mut win, &spec, false, false);
        assert_eq!(
            fallback.cmds,
            vec![
                ViewportCommand::WindowLevel(WindowLevel::Normal),
                ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop),
            ]
        );
        assert!(!fallback.retop);

        // Native Win32 path (`native_retop = true`): repeated retops signal
        // direct `SetWindowPos` without emitting flickering WindowLevel toggles.
        spec.retopped += 1;
        let native = sync_window_commands(&mut win, &spec, false, true);
        assert!(native.cmds.is_empty(), "{:?}", native.cmds);
        assert!(native.retop);

        // Dynamic toggles of always_on_top, visible, resizable, mouse_passthrough,
        // opacity, and title propagate.
        spec.always_on_top = false;
        spec.always_on_top_level = None;
        spec.visible = false;
        spec.resizable = true;
        spec.mouse_passthrough = true;
        spec.opacity = 0.5;
        spec.title = "Mini".into();
        let props = sync_window_commands(&mut win, &spec, false, false);
        assert!(props.cmds.contains(&ViewportCommand::Visible(false)));
        assert!(props.cmds.contains(&ViewportCommand::Resizable(true)));
        assert!(
            props
                .cmds
                .contains(&ViewportCommand::MousePassthrough(true))
        );
        assert!(props.cmds.contains(&ViewportCommand::Title("Mini".into())));
        assert!(
            props
                .cmds
                .contains(&ViewportCommand::WindowLevel(WindowLevel::Normal))
        );
        assert_eq!(win.opacity, Some(0.5));

        // moveTop() on a non-topmost window raises z-order via AlwaysOnTop -> Normal
        // without stealing focus on non-Windows.
        spec.retopped += 1;
        let raise = sync_window_commands(&mut win, &spec, false, false);
        assert_eq!(
            raise.cmds,
            vec![
                ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop),
                ViewportCommand::WindowLevel(WindowLevel::Normal),
            ]
        );
    }

    #[test]
    fn taskbar_watch_predicate_matches_elevated_levels_and_tray_overlap() {
        let mut spec = WindowSpec {
            always_on_top: true,
            visible: true,
            ..WindowSpec::default()
        };
        assert!(!should_watch_taskbar(&spec, false));
        assert!(should_watch_taskbar(&spec, true));
        for level in ["screen-saver", "pop-up-menu", "status", "main-menu"] {
            spec.always_on_top_level = Some(level.into());
            assert!(should_watch_taskbar(&spec, false), "{level}");
        }
        spec.always_on_top_level = Some("floating".into());
        assert!(!should_watch_taskbar(&spec, false));
        spec.always_on_top_level = Some("screen-saver".into());
        spec.visible = false;
        assert!(!should_watch_taskbar(&spec, true));
        spec.visible = true;
        spec.always_on_top = false;
        assert!(!should_watch_taskbar(&spec, true));
    }

    #[test]
    fn plugin_window_dispatches_active_events_and_uses_app_theme() {
        let mut o = page_overlay();
        o.active = true;
        let o = Arc::new(o);
        let (root, canvas) = prepare(&o).unwrap();
        let ctx = egui::Context::default();
        let size = vec2(300.0, 160.0);
        let at = Pos2::new(30.0, 20.0);
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..egui::RawInput::default()
        };
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        // `page_host_tree` follows the app's configured theme (`ctx.theme()`),
        // even when `ctx.system_theme()` is unset.
        ctx.set_theme(egui::ThemePreference::Light);
        let mut light_flag = false;
        let mut out = ctx.run_ui(input(Vec::new()), |ui| {
            light_flag = page_host_tree(ui.ctx(), ui.max_rect(), 1, Vec::new()).light;
        });
        out.textures_delta.clear();
        assert!(light_flag, "expected light=true when app theme is Light");

        ctx.set_theme(egui::ThemePreference::Dark);
        let mut dark_flag = true;
        let mut out = ctx.run_ui(input(Vec::new()), |ui| {
            dark_flag = page_host_tree(ui.ctx(), ui.max_rect(), 1, Vec::new()).light;
        });
        out.textures_delta.clear();
        assert!(!dark_flag, "expected light=false when app theme is Dark");

        // Pressing and releasing on node 103 emits `:active` down/up events.
        let mut active_seen = Vec::new();
        for frame in [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
        ] {
            let mut out = ctx.run_ui(input(frame), |ui| {
                let scope = PageScope {
                    overlay: o.clone(),
                    viewport: [size.x, size.y],
                    ..PageScope::default()
                };
                let rect = ui.max_rect();
                let ((), scope) = plugin_dom::with_page(scope, || {
                    plugin_slots::page(ui, &root, &canvas, rect);
                });
                let pid = scope.pointer_node.map(|(id, _, _)| id);
                active_seen.extend(active_events(ui.ctx(), &o, pid));
            });
            out.textures_delta.clear();
        }
        assert_eq!(
            active_seen,
            vec![
                DomEvent {
                    target: DomTarget::Node(103),
                    kind: "active".into(),
                    data: serde_json::json!({ "down": true }),
                },
                DomEvent {
                    target: DomTarget::Host(String::new()),
                    kind: "active".into(),
                    data: serde_json::json!({ "down": false }),
                },
            ]
        );

        // When `overlay.active` is false, no `"active"` events are emitted.
        let inactive = Arc::new(page_overlay());
        let mut none_seen = Vec::new();
        let mut out = ctx.run_ui(input(vec![press(true)]), |ui| {
            none_seen = active_events(ui.ctx(), &inactive, Some(103));
        });
        out.textures_delta.clear();
        assert!(none_seen.is_empty());
    }
}
