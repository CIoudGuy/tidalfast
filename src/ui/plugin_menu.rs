//! The open context menu between the app and plugins. Each row the app draws
//! is noted as TIDAL's ([`dom_anchors::context_menu`]): its words, its box,
//! the submenu it opens. What plugins put before, between, inside and after
//! the rows is drawn in its place, their words over a row's are the ones
//! shown, a row they hide is gone, and a script's `click()` on a row is the
//! user's.

use dom_anchors::{ContextMenu, MenuHeader, MenuItem, SubMenu, keys};
use egui::{LayerId, Response, Ui, pos2, vec2};

use super::*;
use crate::theme::Icon;

/// The open menu, as far as it is drawn this frame.
#[derive(Default)]
pub(super) struct Drawn {
    /// The layers its rows are in: the menu's own first, then the open
    /// submenu's, a popup of its own, and so on down.
    layers: Vec<LayerId>,
    /// What it is about (`track`, `album`, `artist`, `playlist`, `mix`), for
    /// its rows' TIDAL ids.
    subject: Option<&'static str>,
    /// The next row is an Add to playlist entry for this uuid.
    playlist: Option<String>,
    /// What plugins put at the menu's start and at its end is drawn.
    started: bool,
    ended: bool,
    /// The fill of a row under the pointer.
    hover: Color32,
}

/// How a menu row is drawn, as far as TIDAL's markup tells it.
#[derive(Clone, Copy, Debug, Default)]
pub struct MenuRow {
    pub disabled: bool,
    /// The icon before the label.
    pub icon: Option<Icon>,
    /// It opens a submenu.
    pub opens: bool,
}

/// The frame is drawn: a menu that was not open in the last one is another
/// menu to plugins ([`crate::luna::dom::HostTree::menu`]).
pub(super) fn number(s: &mut State) {
    let root = std::mem::take(&mut s.menu).layers.first().copied();
    let menu = s.frame.context_menu.as_mut();
    let root = root.filter(|_| menu.is_some());
    if root.is_some() && root != s.menu_open {
        s.menus += 1;
    }
    // A script's click that no row of the last menu took is for no other's.
    if root.is_none() || root != s.menu_open {
        s.click_pending
            .retain(|key| !key.starts_with(keys::CONTEXT_MENU));
    }
    s.menu_open = root;
    if let Some(menu) = menu {
        menu.id = s.menus;
    }
}

/// A menu starts to be drawn. One drawn before it in the frame closes as this
/// one opens: the page has one at a time.
pub fn menu_begin() {
    if on() {
        with(|s| {
            s.menu = Drawn::default();
            s.frame.context_menu = None;
        });
    }
}

/// The rows `depth` submenus down, each of the last row before it.
fn rows_at(menu: &mut ContextMenu, depth: usize) -> Option<&mut Vec<MenuItem>> {
    let mut rows = &mut menu.items;
    for _ in 0..depth {
        rows = &mut rows.last_mut()?.sub.as_mut()?.items;
    }
    Some(rows)
}

/// How deep in the open menu what is drawn in `layer` is: 0 in the menu, 1
/// in the submenu its last row opens. `None` in a popup of something else.
fn depth(s: &mut State, layer: LayerId) -> Option<usize> {
    if s.frame.context_menu.is_none() {
        s.menu.layers.clear();
    }
    let menu = s.frame.context_menu.get_or_insert_with(Default::default);
    let layers = &mut s.menu.layers;
    if let Some(at) = layers.iter().position(|l| *l == layer) {
        layers.truncate(at + 1);
        return Some(at);
    }
    if let Some(over) = layers.len().checked_sub(1) {
        let sub = rows_at(menu, over)?.last_mut()?.sub.as_mut()?;
        sub.open = true;
    }
    layers.push(layer);
    Some(layers.len() - 1)
}

/// Where a menu's next row goes.
struct Next {
    /// The `ul` it is in.
    list: String,
    /// The row's key.
    row: String,
    index: usize,
    /// In the menu itself, not a submenu.
    top: bool,
}

fn next(s: &mut State, layer: LayerId) -> Next {
    let depth = depth(s, layer).unwrap_or(0);
    let menu = s.frame.context_menu.get_or_insert_with(Default::default);
    let mut rows = &menu.items;
    let mut list = keys::CONTEXT_MENU_LIST.to_string();
    let mut row = keys::menu_item(rows.len().saturating_sub(usize::from(depth > 0)));
    for level in 1..=depth {
        let Some(sub) = rows.last().and_then(|r| r.sub.as_ref()) else {
            break;
        };
        rows = &sub.items;
        list = keys::submenu_list(&row);
        row = keys::submenu_item(&row, rows.len().saturating_sub(usize::from(level < depth)));
    }
    Next {
        list,
        row,
        index: rows.len(),
        top: depth == 0,
    }
}

fn next_in(ui: &Ui) -> Next {
    with(|s| next(s, ui.layer_id()))
}

/// Plugins put something in or round the open menu's parts.
fn injected() -> bool {
    on() && with(|s| {
        let at = |i: &crate::luna::dom::Injected| i.anchor.starts_with(keys::CONTEXT_MENU);
        s.overlay.injected.iter().any(at)
    })
}

/// The words of the next row drawn in `ui`: a plugin's over its label (a
/// translation, uwu-ifier), else `native`.
pub fn next_menu_label<'a>(ui: &Ui, native: &'a str) -> Cow<'a, str> {
    if !on() {
        return Cow::Borrowed(native);
    }
    text(&format!("{}:label", next_in(ui).row), native)
}

/// A theme's style for the next row drawn in `ui` (see [`nav_style`]): the
/// row's own (`._actionItem_`) and, for the words, the colour on its label
/// (`._actionTextInner_`). `None` while Luna is off or no theme styles it.
pub fn next_menu_row_style(ui: &Ui) -> Option<NavStyle> {
    if !on() {
        return None;
    }
    let key = next_in(ui).row;
    let row = nav_style(&key);
    let label = nav_style(&format!("{key}:label")).and_then(|l| l.color);
    match (row, label) {
        (None, None) => None,
        (row, label) => {
            let mut style = row.unwrap_or_default();
            style.color = label.or(style.color);
            Some(style)
        }
    }
}

/// The open context menu is about a `subject` (`track`, `album`, ...):
/// TIDAL names some rows by it (Credits is `show-track-info` or
/// `show-album-info`).
pub fn menu_subject(subject: &'static str) {
    if on() {
        with(|s| s.menu.subject = Some(subject));
    }
}

/// The open menu is TIDAL's `[data-test=<test>]`, which is no
/// `contextmenu` (`folders-playlists-sort-menu`).
pub fn menu_named(test: &'static str) {
    if on() {
        with(|s| {
            s.frame
                .context_menu
                .get_or_insert_with(Default::default)
                .test = Some(test);
        });
    }
}

/// The next menu row drawn is an Add to playlist entry for the playlist
/// `uuid` (its link gets `data-track--playlist-uuid`).
pub fn next_menu_playlist(uuid: &str) {
    if on() {
        with(|s| s.menu.playlist = Some(uuid.to_string()));
    }
}

/// TIDAL 2.46.0's `data-test` of each context menu row (its bundle's menu
/// items), by Tidalfast's English label and, where TIDAL tells them apart,
/// the menu's subject. Rows TIDAL does not have get none, as a plugin's
/// rows in TIDAL's menu have none.
const TIDAL_MENU_IDS: &[(Option<&str>, &str, &str)] = &[
    (None, "Play next", "play-next"),
    (None, "Play now", "play-now"),
    (None, "Add to queue", "add-to-queue"),
    (None, "Add to playlist", "add-to-playlist"),
    (
        None,
        "Add to My Collection",
        "add-to-remove-from-collection",
    ),
    (
        None,
        "Remove from My Collection",
        "add-to-remove-from-collection",
    ),
    (None, "Save for Later", "save-for-later"),
    (None, "Remove from Save for Later", "save-for-later"),
    (None, "Go to track radio", "track-radio"),
    (None, "Go to artist radio", "artist-radio"),
    (None, "Go to album", "go-to-album"),
    (None, "Go to artist", "go-to-artist"),
    (Some("album"), "Credits", "show-album-info"),
    (None, "Credits", "show-track-info"),
    (None, "Share", "share"),
    (None, "Copy link", "copy-share-link"),
    (None, "Copy embed code", "share-embed"),
    (None, "Invite as collaborator", "share-invite-collaborator"),
    (None, "Bio", "artist-info"),
    (Some("track"), "Block", "block-track"),
    (None, "Block", "block-artist"),
    (None, "Unblock", "unblock"),
    (None, "Follow", "toggle-follow"),
    (None, "Unfollow", "toggle-follow"),
    (None, "Remove from playlist", "contextmenu-delete"),
    (None, "Edit playlist", "playlist-edit"),
    (None, "Delete playlist", "delete-playlist"),
    (None, "Make private", "toggle-playlist-public"),
    (None, "Make public", "toggle-playlist-public"),
    (None, "Move to folder", "move-to-folder"),
    (None, "Collaborators", "playlist-collaborators"),
    (None, "Create new playlist", "create-new-playlist"),
    (None, "Create folder", "create-folder"),
    (None, "Shuffle", "shuffle"),
];

/// The `data-test` TIDAL gives the menu row labelled `label` (in
/// `locale`), if it has that row.
fn tidal_menu_id(
    locale: crate::i18n::Locale,
    subject: Option<&str>,
    label: &str,
) -> Option<&'static str> {
    TIDAL_MENU_IDS
        .iter()
        .find(|(about, english, _)| {
            about.is_none_or(|a| Some(a) == subject)
                && crate::i18n::gettext(locale, english) == label
        })
        .map(|(_, _, id)| *id)
}

/// A row's icon by its symbol in TIDAL's sprite, which a plugin's copy of
/// the row draws.
fn symbol(icon: Icon) -> Option<&'static str> {
    match icon {
        Icon::Link => Some("general__link"),
        Icon::Code => Some("general__embed"),
        Icon::Plus => Some("sidebar__plus"),
        _ => None,
    }
}

fn noted(s: &mut State, label: &str, row: MenuRow, at: Option<Rect>) -> MenuItem {
    let action = tidal_menu_id(s.locale, s.menu.subject, label).unwrap_or_default();
    MenuItem {
        action: action.to_string(),
        label: label.to_string(),
        disabled: row.disabled,
        rect: at.and_then(rect),
        playlist: s.menu.playlist.take(),
        icon: row.icon.and_then(symbol),
        sub: row.opens.then(SubMenu::default),
    }
}

/// The context menu's header as drawn in `ui`.
pub fn menu_header(ui: &mut Ui, header: MenuHeader) {
    if !on() {
        return;
    }
    let layer = ui.layer_id();
    let mine = with(|s| {
        let mine = depth(s, layer) == Some(0);
        if mine && let Some(menu) = s.frame.context_menu.as_mut() {
            menu.header = Some(header);
        }
        mine
    });
    if mine {
        underlay::part_painted(ui, keys::CONTEXT_MENU_BOX);
        underlay::claim_words_of(keys::CONTEXT_MENU_TITLE);
        put(ui, keys::CONTEXT_MENU_HEADER, Position::After);
    }
}

/// The next row in `ui` is about to be drawn: what plugins put before it is
/// drawn first.
pub fn menu_row_start(ui: &mut Ui, palette: &Palette) {
    if !injected() {
        return;
    }
    let hover = super::super::widgets::action_hover(palette);
    with(|s| s.menu.hover = hover);
    let next = next_in(ui);
    if next.index == 0 {
        if next.top {
            menu_start(ui);
        }
        put(ui, &next.list, Position::Prepend);
    }
    put(ui, &format!("{}:li", next.row), Position::Prepend);
}

/// A plugin's or theme's CSS took the next row out (`display: none`): it is
/// noted all the same, and nothing of it is drawn.
pub fn menu_row_gone(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    row: MenuRow,
) -> Option<Response> {
    if !on() {
        return None;
    }
    let key = next_in(ui).row;
    if shown(&format!("{key}:a")) != Shown::Gone {
        return None;
    }
    menu_row_start(ui, palette);
    let layer = ui.layer_id();
    with(|s| {
        let item = noted(s, label, row, None);
        let depth = depth(s, layer).unwrap_or(0);
        let menu = s.frame.context_menu.as_mut()?;
        rows_at(menu, depth)?.push(item);
        Some(())
    });
    put(ui, &format!("{key}:li"), Position::After);
    Some(ui.allocate_response(egui::Vec2::ZERO, egui::Sense::hover()))
}

/// A plain row of an open menu, drawn as `response`; answers whether a
/// script clicked it.
pub fn menu_item(ui: &mut Ui, label: &str, enabled: bool, response: &Response) -> bool {
    let row = MenuRow {
        disabled: !enabled,
        ..MenuRow::default()
    };
    menu_row(ui, label, row, response)
}

/// A row of an open menu, drawn as `response`: becomes TIDAL's `li` for it,
/// whose link's `data-test` is TIDAL's (`TIDAL_MENU_IDS`). Clicks go to the
/// plugins that listen on it or round it; answers whether a script clicked
/// it.
pub fn menu_row(ui: &mut Ui, label: &str, row: MenuRow, response: &Response) -> bool {
    if !on() {
        return false;
    }
    let r = response.rect;
    let layer = ui.layer_id();
    // The menu's box is TIDAL's `div._contextMenu_`: everything drawn in the
    // menu so far (the header with the song's cover and title, the rows)
    // inside the frame's 4-point padding. A submenu's is its own rows'.
    let content = ui
        .min_rect()
        .union(r)
        .expand(f32::from(super::super::widgets::MENU_INSET));
    let grown = |old: Option<crate::luna::dom::Rect>| {
        let all = old.map_or(content, |[x, y, w, h]| {
            content.union(Rect::from_min_size(pos2(x, y), vec2(w, h)))
        });
        rect(all).or(old)
    };
    let (key, part) = with(|s| {
        let next = next(s, layer);
        let depth = depth(s, layer);
        let item = noted(s, label, row, Some(r));
        let mut part = None;
        if let Some(menu) = s.frame.context_menu.as_mut() {
            if let Some(rows) = rows_at(menu, depth.unwrap_or(0)) {
                rows.push(item);
            }
            match depth {
                Some(0) => {
                    menu.rect = grown(menu.rect);
                    part = Some(keys::CONTEXT_MENU_BOX.to_string());
                }
                Some(over) => {
                    let opener = rows_at(menu, over - 1).and_then(|rows| rows.last_mut());
                    if let Some(sub) = opener.and_then(|o| o.sub.as_mut()) {
                        sub.rect = grown(sub.rect);
                    }
                    let opener = next.list.trim_end_matches(":list");
                    part = Some(keys::submenu(opener));
                }
                None => {}
            }
        }
        (next.row, part)
    });
    if let Some(part) = part {
        underlay::part_painted(ui, &part);
    }
    let of = |part: &str| format!("{key}:{part}");
    // The words fill the row: a click is theirs, and goes up from there.
    host_clicks(ui, &of("label"), response);
    if injected() {
        // Marks appended to the row, its link or its label.
        let mut trailing = r.right_center() - vec2(10.0, 0.0);
        for at in [key.clone(), of("a"), of("label")] {
            if let Some(used) = super::super::plugin_slots::at(
                ui,
                &at,
                Position::Append,
                trailing,
                egui::Align2::RIGHT_CENTER,
            ) && used.width() > 0.0
            {
                trailing.x -= used.width() + 6.0;
            }
        }
        put(ui, &of("li"), Position::Append);
        put(ui, &of("li"), Position::After);
    }
    let clicked = ["a", "label", "icon", "arrow"].map(|p| take_click(&of(p)));
    !row.disabled && clicked.contains(&true)
}

/// The rows of the submenu that the row just drawn in `ui` opens, while it
/// is closed: TIDAL has them in the document all the same. Answers the one a
/// script clicked.
pub fn closed_submenu<L: AsRef<str>>(
    ui: &Ui,
    rows: impl FnOnce() -> Vec<(Option<Icon>, L)>,
) -> Option<usize> {
    if !on() {
        return None;
    }
    let layer = ui.layer_id();
    let keys: Vec<String> = with(|s| {
        let rows = rows();
        let items: Vec<MenuItem> = rows
            .iter()
            .map(|(icon, label)| {
                let row = MenuRow {
                    icon: *icon,
                    ..MenuRow::default()
                };
                noted(s, label.as_ref(), row, None)
            })
            .collect();
        // The row before the next one is the one that opens it.
        let Next { list, index, .. } = next(s, layer);
        let depth = depth(s, layer)?;
        let index = index.checked_sub(1)?;
        let opener = if list == keys::CONTEXT_MENU_LIST {
            keys::menu_item(index)
        } else {
            keys::submenu_item(list.trim_end_matches(":list"), index)
        };
        let menu = s.frame.context_menu.as_mut()?;
        let count = items.len();
        rows_at(menu, depth)?.last_mut()?.sub.as_mut()?.items = items;
        Some((0..count).map(|i| keys::submenu_item(&opener, i)).collect())
    })
    .unwrap_or_default();
    let clicked = |row: &String| {
        ["a", "label", "icon"]
            .map(|p| take_click(&format!("{row}:{p}")))
            .contains(&true)
    };
    keys.iter().position(clicked)
}

/// What plugins put at the menu's start, before its header and rows.
pub fn menu_start(ui: &mut Ui) {
    if injected() && !with(|s| std::mem::replace(&mut s.menu.started, true)) {
        put(ui, keys::CONTEXT_MENU, Position::Prepend);
    }
}

/// What plugins put after the menu's rows, and at its end.
pub fn menu_end(ui: &mut Ui) {
    if injected()
        && with(|s| s.frame.context_menu.is_some())
        && !with(|s| std::mem::replace(&mut s.menu.ended, true))
    {
        put(ui, keys::CONTEXT_MENU_LIST, Position::Append);
        put(ui, keys::CONTEXT_MENU_LIST, Position::After);
        put(ui, keys::CONTEXT_MENU, Position::Append);
    }
}

/// What plugins put after the rows of the submenu drawn in `ui`.
pub fn submenu_end(ui: &mut Ui) {
    if !injected() {
        return;
    }
    let next = next_in(ui);
    if !next.top {
        put(ui, &next.list, Position::Append);
        put(ui, &next.list, Position::After);
    }
}

/// What plugins put at `key` of the open menu, in the next lines of `ui`.
/// TIDAL's menu has its rows' 4 points inside them, so what is put beside
/// them is laid out from the menu's edges: element-hider's buttons, padded
/// 16, put their labels where the rows' are (4 and 12 in), its divider 8 in
/// from each edge, and a copy of a row is as wide as the rows.
fn put(ui: &mut Ui, key: &str, position: Position) {
    if !super::super::plugin_slots::any_at(key, position) {
        return;
    }
    let inset = f32::from(super::super::widgets::MENU_INSET);
    let rows = ui.min_rect();
    let (left, right) = if rows.width() > 0.0 {
        (rows.left(), rows.right())
    } else {
        (ui.max_rect().left(), ui.max_rect().right())
    };
    let top = ui.cursor().top();
    let box_rect = Rect::from_min_max(
        pos2(left - inset, top),
        pos2(right + inset, ui.max_rect().bottom().max(top)),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(box_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let clip = ui.clip_rect();
    child.set_clip_rect(Rect::from_min_max(
        pos2(clip.left() - inset, clip.top()),
        pos2(clip.right() + inset, clip.bottom()),
    ));
    let hover = with(|s| s.menu.hover);
    super::super::plugin_slots::menu_column(&mut child, key, position, hover);
    // As TIDAL's, the menu stays open under a click on what a plugin put in:
    // it closes the menu itself, or tells there how it goes ("Copied").
    if child.rect_contains_pointer(child.min_rect()) {
        super::super::widgets::menu_row_stays(ui.ctx());
    }
    let height = child.min_rect().height();
    if height > 0.0 {
        ui.allocate_space(vec2(0.0, height));
    }
}

#[cfg(test)]
#[path = "plugin_menu_tests.rs"]
mod tests;
