//! The open context menu as TIDAL 2.49.0 builds it (its menu, list and row
//! components, read from its bundle):
//!
//! ```text
//! div._container_._visible_ > div._contextMenu_[data-test=contextmenu]
//!   div._header_                              the picture, title, subtitle
//!   ul._actionList_[data-type=list-container__context-menu]
//!     li[data-type=contextmenu-item]
//!       div._actionItem_[data-type=contextmenu-item][role=menuitem]
//!         button._actionText_[data-test=<the row's>]
//!           span._extraLeftIconContainer_ > svg
//!           span._actionTextInner_
//!           span._subMenuIcon_ > svg          a row that opens a submenu
//!         div._subMenuContainer_ > div._subMenu_ > ul._actionList_ > li ...
//!   button._closeButton_[data-test=context-menu-close-button]
//! ```
//!
//! A submenu's rows are in the document while it is closed as well: plugins
//! look for Share's "Copy link" as the menu opens.

use super::{HostNode, NodeBuild, Rect, el, keys, union};

/// An open menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextMenu {
    /// Which menu it is ([`super::HostTree::menu`]).
    pub id: u64,
    pub rect: Option<Rect>,
    /// Its `data-test`, for one that is not a `contextmenu`
    /// (`folders-playlists-sort-menu`).
    pub test: Option<&'static str>,
    /// The header over the rows (the item's picture, title and subtitle).
    pub header: Option<MenuHeader>,
    pub items: Vec<MenuItem>,
}

/// A row of a menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem {
    /// `data-test` of the item's link, TIDAL 2.46.0's (`track-radio`,
    /// `add-to-queue`, ...); empty for a row TIDAL does not have.
    pub action: String,
    pub label: String,
    pub disabled: bool,
    pub rect: Option<Rect>,
    /// An Add to playlist row: the playlist's uuid (no `data-test`; the link
    /// carries `data-track--playlist-uuid`).
    pub playlist: Option<String>,
    /// The glyph before the label, named as in TIDAL's sprite
    /// (`general__link`).
    pub icon: Option<&'static str>,
    /// The submenu the row opens.
    pub sub: Option<SubMenu>,
}

/// The submenu a row opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubMenu {
    pub open: bool,
    /// Its box while it is open.
    pub rect: Option<Rect>,
    pub items: Vec<MenuItem>,
}

/// A context menu's header as drawn: its box, the picture's, and the title
/// and subtitle with their lines' boxes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuHeader {
    pub rect: Option<Rect>,
    pub image: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    pub subtitle: String,
    pub subtitle_rect: Option<Rect>,
}

/// `[data-test=contextmenu]` with its header and rows.
pub fn context_menu(out: &mut Vec<HostNode>, menu: &ContextMenu) {
    use keys::*;
    out.push(
        el(CONTEXT_MENU_BOX, None, "div")
            .class("_container_d3060bb")
            .class("_visible_4bed23e")
            .at(menu.rect),
    );
    out.push(
        el(CONTEXT_MENU, Some(CONTEXT_MENU_BOX), "div")
            .modules(&["contextMenu"])
            .test(menu.test.unwrap_or("contextmenu"))
            .attr("data-prevent-feed-close", "true")
            .attr("data-prevent-search-close", "true")
            .attr("role", "menu")
            .attr("tabindex", "0")
            .at(menu.rect),
    );
    if let Some(header) = &menu.header {
        self::header(out, header);
    }
    rows_box(out, CONTEXT_MENU_LIST, CONTEXT_MENU, &menu.items);
    for (i, row) in menu.items.iter().enumerate() {
        item(out, &menu_item(i), CONTEXT_MENU_LIST, row);
    }
    out.push(close_button(
        CONTEXT_MENU_CLOSE,
        CONTEXT_MENU,
        "context-menu-close-button",
    ));
}

/// TIDAL 2.47.0's menu header (captured): `div._header_2f58a49 >
/// img[data-test=context-menu-album-image]._image_fc5372d._image_145331a,
/// div._titleGroup_208d294 > div[data-test=contextmenu-title]._title_2bc5e10,
/// div[data-test=contextmenu-subtitle]._subTitle_193bdcb`.
fn header(out: &mut Vec<HostNode>, header: &MenuHeader) {
    use keys::*;
    out.push(
        el(CONTEXT_MENU_HEADER, Some(CONTEXT_MENU), "div")
            .class("_header_2f58a49")
            .at(header.rect),
    );
    out.push(
        el(CONTEXT_MENU_IMAGE, Some(CONTEXT_MENU_HEADER), "img")
            .class("_image_fc5372d _image_145331a")
            .test("context-menu-album-image")
            .at(header.image),
    );
    out.push(
        el(CONTEXT_MENU_TITLES, Some(CONTEXT_MENU_HEADER), "div")
            .class("_titleGroup_208d294")
            .at(both(header.title_rect, header.subtitle_rect)),
    );
    out.push(
        el(CONTEXT_MENU_TITLE, Some(CONTEXT_MENU_TITLES), "div")
            .class("_title_2bc5e10")
            .test("contextmenu-title")
            .text(header.title.clone())
            .at(header.title_rect),
    );
    if !header.subtitle.is_empty() {
        out.push(
            el(CONTEXT_MENU_SUBTITLE, Some(CONTEXT_MENU_TITLES), "div")
                .class("_subTitle_193bdcb")
                .test("contextmenu-subtitle")
                .text(header.subtitle.clone())
                .at(header.subtitle_rect),
        );
    }
}

/// The `ul` that holds a menu's rows, as large as they are together.
fn rows_box(out: &mut Vec<HostNode>, key: &str, parent: &str, items: &[MenuItem]) {
    out.push(
        el(key, Some(parent), "ul")
            .class("_actionList_1cd4298")
            .attr("data-type", "list-container__context-menu")
            .at(items.iter().fold(None, |all, item| both(all, item.rect))),
    );
}

fn close_button(key: impl Into<String>, parent: &str, test: &'static str) -> HostNode {
    el(key, Some(parent), "button")
        .class("_closeButton_0feb5cc")
        .test(test)
        .attr("type", "button")
        .attr("aria-label", "Close")
}

/// `li > div._actionItem_ > button._actionText_ > span._actionTextInner_`,
/// and the submenu the row opens beside its button.
fn item(out: &mut Vec<HostNode>, row: &str, list_key: &str, item: &MenuItem) {
    let part = |name: &str| format!("{row}:{name}");
    let (li, link) = (part("li"), part("a"));
    let mut outer = el(li.clone(), Some(list_key), "li")
        .attr("data-type", "contextmenu-item")
        .at(item.rect);
    let mut node = el(row, Some(&li), "div")
        .modules(&["actionItem"])
        .attr("role", "menuitem")
        .at(item.rect);
    match &item.sub {
        Some(sub) => {
            outer = outer
                .attr("aria-haspopup", "true")
                .attr("aria-expanded", if sub.open { "true" } else { "false" })
                .attr("tabindex", "0");
            node = node.attr("data-type", "contextmenu-item__submenu");
            if sub.open {
                node = node.class("_actionItemHover_b281718");
            }
        }
        None => node = node.attr("data-type", "contextmenu-item"),
    }
    if item.disabled {
        node = node
            .modules(&["actionItemDisabled"])
            .attr("aria-disabled", "true");
    }
    out.push(outer);
    out.push(node);
    // TIDAL 2.46.0's entries are `button._actionText_d77b98b`, except the
    // ones that open a page, links (`a._actionTextLink_faf5191.
    // _actionText_d77b98b._link_6a45a19[data-test=track-radio]`): a theme's
    // rules for `button` or `a` reach them as in TIDAL.
    let opens_page = item.playlist.is_none() && item.action == "track-radio";
    let mut words = if opens_page {
        el(link.clone(), Some(row), "a")
            .class("_actionTextLink_faf5191")
            .class("_actionText_d77b98b")
            .class("_link_6a45a19")
    } else {
        el(link.clone(), Some(row), "button")
            .class("_actionText_d77b98b")
            .attr("type", "button")
    }
    .at(item.rect);
    words = match &item.playlist {
        Some(uuid) => words
            .attr("data-track--playlist-uuid", uuid.clone())
            .attr("data-tracktype--playlist-uuid", "string"),
        None if item.action.is_empty() => words,
        None => words.test(item.action.clone()),
    };
    if item.disabled {
        words = words.modules(&["disabled"]);
    }
    out.push(words);
    if let Some(symbol) = item.icon {
        let icon = part("icon");
        out.push(
            el(icon.clone(), Some(&link), "span")
                .class("_extraLeftIconContainer_894e612")
                .class("_extraIcon_56196ff"),
        );
        glyph(
            out,
            &icon,
            symbol,
            "_icon_77f3f89 _iconSize_1974b07 _iconColor_9d6052f",
        );
    }
    out.push(
        el(part("label"), Some(&link), "span")
            .modules(&["actionTextInner"])
            .text(item.label.clone())
            .at(item.rect),
    );
    if let Some(sub) = &item.sub {
        let arrow = part("arrow");
        out.push(el(arrow.clone(), Some(&link), "span").class("_subMenuIcon_fbc18e3"));
        glyph(out, &arrow, "general__arrow-right", "_icon_77f3f89");
        submenu(out, row, sub);
    }
}

/// `svg > use` naming a symbol of TIDAL's sprite, in the span `parent`.
fn glyph(out: &mut Vec<HostNode>, parent: &str, symbol: &'static str, class: &'static str) {
    let svg = format!("{parent}:svg");
    out.push(
        el(svg.clone(), Some(parent), "svg")
            .class(class)
            .attr("viewBox", "0 0 24 24"),
    );
    out.push(el(format!("{svg}:use"), Some(&svg), "use").attr("href", format!("#{symbol}")));
}

/// `div._subMenuContainer_ > div._subMenu_ > ul`, in the row that opens it.
fn submenu(out: &mut Vec<HostNode>, row_key: &str, sub: &SubMenu) {
    let (outer, inner) = (keys::submenu(row_key), format!("{row_key}:submenu"));
    let mut container = el(outer.clone(), Some(row_key), "div")
        .class("_subMenuContainer_c2e42e7")
        .at(sub.rect);
    if sub.open {
        container = container.class("_visible_4bed23e");
    }
    out.push(container);
    out.push(
        el(inner.clone(), Some(&outer), "div")
            .class("_subMenu_706d970")
            .at(sub.rect),
    );
    let rows = keys::submenu_list(row_key);
    rows_box(out, &rows, &inner, &sub.items);
    for (i, row) in sub.items.iter().enumerate() {
        item(out, &keys::submenu_item(row_key, i), &rows, row);
    }
    out.push(close_button(
        format!("{inner}:close"),
        &inner,
        "context-submenu-close-button",
    ));
}

fn both(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    }
}
