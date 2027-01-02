//! TIDAL-shaped anchor markup for the DOM bridge ([`super::dom`]).
//!
//! The UI notes plain facts about what it drew this frame (rects, titles,
//! ids) in a [`Frame`]; [`build`] turns them into the [`HostTree`] plugins
//! see, with the tags, ids, `data-test`/`data-type`/`aria-*` attributes and
//! CSS-module classes of TIDAL's web app (census section d). Plugins match
//! those classes by prefix (`[class^="_bar"]`), so a node's first class is
//! always its module class; a few plugins hard-code a full hashed class,
//! and those hashes are emitted literally ([`module_class`]).
//!
//! Keys are stable from frame to frame (constants in [`keys`], rows
//! `row:<list>:<index>`), so the runtime can keep what plugins inserted
//! around them. `docs/_reference/luna-dom-bridge.md` lists every anchor.

use super::dom::{HostNode, HostTree, Rect};
use std::collections::HashMap;

#[path = "dom_menu.rs"]
mod menu;
pub use menu::{ContextMenu, MenuHeader, MenuItem, SubMenu, context_menu};

/// Stable host keys.
pub mod keys {
    pub const SHELL: &str = "shell";
    pub const BAR: &str = "bar";
    /// TIDAL 2.46.0's `#wimp > div[data-market-theme]` (`display:
    /// contents`), round the app's shell: themes count it in child chains
    /// (`#wimp > div > div > div._mainContainer_...`).
    pub const MARKET: &str = "market-theme";
    /// The title bar's app name (`._title_a453dad`): custom-fonts rewrites
    /// it to "TIDALuna" and appends its Comic Sans tag.
    pub const BAR_TITLE: &str = "bar-title";
    /// The title bar's menu button (`button._button_8536ec0`, the bar's
    /// first) and its `svg`.
    pub const BAR_MENU: &str = "bar-menu";
    pub const BAR_MENU_ICON: &str = "bar-menu:icon";
    /// The title bar's window buttons (`div._controls_7a73a1e`): minimize,
    /// maximize and close (`button._button_8536ec0`, the last one
    /// `._closeButton_560a9f3` too), each with its `svg`.
    pub const BAR_CONTROLS: &str = "bar-controls";
    pub const BAR_BUTTONS: [(&str, &str); 3] = [
        ("bar-minimize", "bar-minimize:icon"),
        ("bar-maximize", "bar-maximize:icon"),
        ("bar-close", "bar-close:icon"),
    ];
    pub const MAIN_CONTAINER: &str = "main-container";
    pub const CONTAINER_ROW: &str = "container-row";
    pub const SIDEBAR: &str = "sidebar";
    /// `aside#sidebar[aria-label="Navigation sidebar"]` inside the wrapper.
    pub const SIDEBAR_NAV: &str = "sidebar-nav";
    /// The aside's header (`div._header_82e98d0`), its mark
    /// (`button[data-test=sidebar-logo]`) and its collapse arrow
    /// (`button[data-test=sidebar-collapse]`).
    pub const SIDEBAR_HEADER: &str = "sidebar-header";
    pub const SIDEBAR_LOGO: &str = "sidebar-logo";
    pub const SIDEBAR_COLLAPSE: &str = "sidebar-collapse";
    pub const SIDEBAR_CONTENT: &str = "sidebar-content";
    pub const MAIN: &str = "main";
    /// TIDAL 2.47.0's `div._scrollSlot_9510e9e._main_20ab8b1.
    /// _hasDockedPlayer_b3ed021` round `main` in the content row (themes'
    /// `[class*="_main_"]` boxes reach it and `main` both).
    pub const SCROLL_SLOT: &str = "main-slot";
    /// TIDAL 2.47.0's empty first child of the content area, before the
    /// header, and the music assistant's empty wrapper after `main`'s slot.
    pub const CONTENT_AREA_SPACER: &str = "content-area:spacer";
    pub const MUSIC_ASSISTANT: &str = "music-assistant-wrapper";
    /// TIDAL 2.46.0's `div._contentArea_cf918f9` in the content row,
    /// between the sidebar and `main`'s slot: the header's box. A theme's
    /// padding on it holds the header down (Blur's and TidalCustomTheme's
    /// `[class^="_contentArea"] { padding-top: 30px }` under a title bar
    /// taken out of the flow).
    pub const CONTENT_AREA: &str = "content-area";
    pub const HEADER: &str = "main-header";
    /// The header's bar inside it, `div._container_cb5cbe4[data-test=header]`
    /// (TIDAL 2.46.0), round the arrows, the search and the profile button:
    /// themes reach the search pill through it (Cotton Candy Nights'
    /// `:is(._container_cb5cbe4 ._searchFieldWithPopover_267e090)
    /// .searchFieldWithinSearchFieldWithPopover`).
    pub const HEADER_BAR: &str = "main-header-bar";
    /// TIDAL's header brand link (`a._logo_be7e755._logoVisible_8b04f1c`).
    pub const HEADER_LOGO: &str = "main-header-logo";
    pub const NAV_ARROWS: &str = "navigation-arrows";
    /// The back and forward buttons in [`NAV_ARROWS`].
    pub const NAV_BACK: &str = "navigation-arrows:back";
    pub const NAV_BACK_ICON: &str = "navigation-arrows:back:icon";
    pub const NAV_FORWARD: &str = "navigation-arrows:forward";
    pub const NAV_FORWARD_ICON: &str = "navigation-arrows:forward:icon";
    pub const SEARCH: &str = "search";
    pub const SEARCH_FIELD: &str = "search-field";
    pub const SEARCH_INPUT: &str = "search-input";
    pub const SEARCH_ICON: &str = "search-field:icon";
    /// `div[data-test=query-suggestions]`, the search dropdown popover while open.
    pub const SEARCH_POPOVER: &str = "search-popover";
    /// `div._scrollSentinel_a7a9ac2`, `main`'s first child.
    pub const MAIN_SENTINEL: &str = "main-sentinel";
    pub const MAIN_CONTENT: &str = "main-content";
    pub const PAGE: &str = "page";
    pub const PAGE_TITLE: &str = "page-title";
    /// The settings page's header with its title, its row of tabs and the
    /// open tab's box (`settings_nodes`); the tabs are
    /// `settings:tab:<n>`, the sections `settings:section:<n>` and their
    /// rows `settings:row:<section>:<n>`.
    pub const SETTINGS_HEADER: &str = "settings:header";
    pub const SETTINGS_TITLE: &str = "settings:title";
    pub const SETTINGS_TABS: &str = "settings:tabs";
    pub const SETTINGS_SEARCH: &str = "settings:search";
    pub const SETTINGS_PANEL: &str = "settings:panel";
    /// Home's own header and title (TIDAL 2.46.0: `div._pageHeader_1d2b3ad >
    /// h1._title_2d8da11`, "Home", before its feed in the main content; its
    /// CSS shows it only in a window up to 576 points wide).
    pub const HOME_HEADER: &str = "home-header";
    pub const HOME_TITLE: &str = "home-title";
    /// Home's vibe tabs (For you, Staff Picks, Uploads): the switcher
    /// (`div._vibeSwitcher_2728673`), its tab list
    /// (`div._marketPagingTabList_mibfb_1`), each tab
    /// (`vibe-tab:<name>`, `div[data-test=vibe-tab-<name>]`) and its button
    /// with the tab's words (`vibe-tab:<name>:button`).
    pub const VIBE_SWITCHER: &str = "vibe-switcher";
    pub const VIBE_TABS: &str = "vibe-tabs";
    pub fn vibe_tab(name: &str) -> String {
        format!("vibe-tab:{name}")
    }
    pub fn vibe_tab_button(name: &str) -> String {
        format!("vibe-tab:{name}:button")
    }
    /// A collection page's `div._header_d2e600f` round its title.
    pub const PAGE_TITLE_HEADER: &str = "page-title-header";
    /// Explore's `div[data-test=page-title-container]` round that header.
    pub const PAGE_TITLE_BOX: &str = "page-title-box";
    /// The header's details box round an album's or playlist's title
    /// (TIDAL 2.46.0: `div._detailContainer_5b36b6c` on an album,
    /// `_detailContainer_105eeff` on a playlist, in the header box).
    pub const PAGE_DETAIL: &str = "page-detail";
    pub const PAGE_DATA: &str = "page-data";
    /// The box round an album's or playlist's header box and its controls
    /// (TIDAL 2.47.0: `div._headerContainer_e0cf17f`, a playlist's
    /// `_headerContainer_2aeeef7`).
    pub const PAGE_HEADER_BOX: &str = "page-header-box";
    /// The module round an album's header (TIDAL 2.47.0:
    /// `div.tidal-ui__occlusion.ALBUM_HEADER._defaultStyles_a1b9da9
    /// ._occlusion_de6b9d3[data-test=occluded-module]`, the page's first
    /// module, before the songs' `ALBUM_ITEMS`), and its child
    /// `div.content-header`, the header box's parent.
    pub const PAGE_HEADER_MODULE: &str = "page-header-module";
    pub const PAGE_CONTENT_HEADER: &str = "page-content-header";
    /// A playlist page's header wrapper (`div[data-test=playlist-header-container]`).
    pub const PLAYLIST_HEADER_CONTAINER: &str = "playlist-header-container";
    pub const PAGE_SMALL_HEADER: &str = "page-small-header";
    /// A playlist's pinned header inner bar (`div._smallHeader_224566f > div._bar_21140dc`).
    pub const PAGE_SMALL_HEADER_BAR: &str = "page-small-header-bar";
    /// The pinned header's cover on an album (TIDAL 2.47.0:
    /// `div._smallHeader_f2c3791 > div.tidal-ui__geometry.css-kb5cm1.
    /// _coverArt_79d862c > div > div > img._cellImage_0ef8dd3[data-test=
    /// cover-art]`) and its picture.
    pub const PAGE_SMALL_HEADER_COVER: &str = "page-small-header-cover";
    pub const PAGE_SMALL_HEADER_COVER_IMG: &str = "page-small-header-cover-img";
    pub const PAGE_META: &str = "page-meta-line";
    /// The box round the meta line in the details box (TIDAL 2.47.0: an
    /// album's `div._meta_32e4194`, a playlist's `div._meta_e3bcec1`).
    pub const PAGE_META_BOX: &str = "page-meta";
    /// An album's byline under its title (TIDAL 2.47.0: `div.
    /// _detailsContainerWithContribution_3630334 > span._details_e94875f
    /// ._descriptionText_f6de630 > span._creatorImageContainer_`).
    pub const PAGE_BYLINE: &str = "page-byline";
    pub const PAGE_BYLINE_TEXT: &str = "page-byline:text";
    pub const PAGE_RELEASE: &str = "page-release-date";
    /// An album header's quality badge after its release date
    /// (`span.wave-badge[data-test=quality-badge-<tier>]`).
    pub const PAGE_QUALITY: &str = "page-quality-badge";
    pub const PAGE_FILTER: &str = "page-filter-input";
    /// The magnifier icon inside [`PAGE_FILTER_BOX`] (`svg._icon_77f3f89._icon_74fb190`).
    pub const PAGE_FILTER_ICON: &str = "page-filter-icon";
    /// The pill round the page's filter field
    /// (`div._container_080b5dc._filter_f2e5a33`, `_contentFilter_2d85a1d`
    /// or `_myTracksFilter_bfc484b` by page).
    pub const PAGE_FILTER_BOX: &str = "page-filter-box";
    /// The panel behind a page's track list
    /// (`div.is-intersecting._occlusion_de6b9d3._defaultStyles_a1b9da9.TRACK_LIST`).
    pub const LIST_PANEL: &str = "list-panel";
    /// The panel's own child `div` (`._defaultStyles_ > div`), which the cotton
    /// candy family styles on the playlist page.
    pub const LIST_PANEL_INNER: &str = "list-panel-inner";
    /// The header's Play and Shuffle pills (TIDAL's market buttons) and
    /// their labels.
    /// `div[data-test=header-controls]` around the header's pills.
    pub const PAGE_HEADER_CONTROLS: &str = "page-header-controls";
    /// The box round the Play and Shuffle pills in it (TIDAL 2.46.0: an
    /// album's `div._container_84abbc3`, a playlist's `_container_5a08754`).
    pub const PAGE_PILLS: &str = "page-pills";
    /// The box round the pills and the captioned buttons in the controls,
    /// TIDAL 2.47.0's album `div._primaryActions_097c7f3` (TIDAL 2.46.0 had
    /// none: both sat in `div[data-test=header-controls]` itself).
    pub const PAGE_PRIMARY_ACTIONS: &str = "page-primary-actions";
    pub const PAGE_PLAY: &str = "page-play-button";
    pub const PAGE_PLAY_LABEL: &str = "page-play-button:label";
    pub const PAGE_SHUFFLE: &str = "page-shuffle-button";
    pub const PAGE_SHUFFLE_LABEL: &str = "page-shuffle-button:label";
    /// The pills' icons, `svg._icon_77f3f89 > use`, which themes fill
    /// apart from the label (the cotton candy family's pale glyphs).
    pub const PAGE_PLAY_ICON: &str = "page-play-button:icon";
    pub const PAGE_PLAY_ICON_USE: &str = "page-play-button:icon:use";
    pub const PAGE_SHUFFLE_ICON: &str = "page-shuffle-button:icon";
    pub const PAGE_SHUFFLE_ICON_USE: &str = "page-shuffle-button:icon:use";
    /// The header's captioned buttons after the pills: TIDAL 2.46.0's
    /// `div._smallButtons_` holding `div._overflowButtons_` (Add, Credits,
    /// Share; Edit, Private, Share) and then More.
    pub const PAGE_SMALL_BUTTONS: &str = "page-small-buttons";
    pub const PAGE_OVERFLOW_BUTTONS: &str = "page-overflow-buttons";
    /// One captioned header button, by TIDAL's `data-test`
    /// (`favorite-button`, `credits-button`, `share-button`,
    /// `show-context-menu-button`, `edit-button`, `public-toggle-button`).
    pub fn page_action(test: &str) -> String {
        format!("page-action:{test}")
    }
    /// Its caption, `span.wave-text-caption-demi._buttonTextOffset_`, the
    /// words plugins read and rewrite.
    pub fn page_action_label(test: &str) -> String {
        format!("page-action:{test}:label")
    }
    /// Tidalfast's Download header button (`data-test=download-button`),
    /// placed beside the page's overflow buttons (`collection.rs`).
    pub const DOWNLOAD_ACTION_TEST: &str = "download-button";
    /// Tidalfast's Save as playlist header button (`data-test=save-as-playlist-button`),
    /// placed beside the page's overflow buttons (`collection.rs`).
    pub const SAVE_AS_PLAYLIST_ACTION_TEST: &str = "save-as-playlist-button";
    pub fn page_action_download() -> String {
        page_action(DOWNLOAD_ACTION_TEST)
    }
    pub fn page_action_save_as_playlist() -> String {
        page_action(SAVE_AS_PLAYLIST_ACTION_TEST)
    }
    /// The account button's box (`div._buttonContainer_d207640`).
    pub const PROFILE_CONTAINER: &str = "profile-container";
    /// The account button (`button[data-test=header-profile-menu-button]`).
    pub const PROFILE: &str = "profile-picture";
    /// The account picture in it (`img._artworkImage_5bde5a4.
    /// _profilePicture_1786ea0`).
    pub const PROFILE_IMG: &str = "profile-picture:img";
    /// TIDAL 2.46.0's navigation block is `div#sidebar-content.
    /// _fixedNavigation_00842ee` itself: one element, [`SIDEBAR_CONTENT`].
    pub const FIXED_NAV: &str = SIDEBAR_CONTENT;
    /// The playlists' section after it (TIDAL 2.46.0: `div._listSection_
    /// 26d6dae > div._container_4454af7 > div._scrollableContent_4035207 >
    /// div`, holding the "All playlists" heading and `nav[data-test=
    /// sidebar-scrollable-nav]` with the rows).
    pub const LIST_SECTION: &str = "sidebar-list-section";
    pub const LIST_CONTAINER: &str = "sidebar-list-section:container";
    pub const LIST_SCROLL: &str = "sidebar-list-section:scroll";
    pub const LIST_INNER: &str = "sidebar-list-section:inner";
    pub const LIB_NAV: &str = "sidebar-list-section:nav";
    /// The "All playlists" heading over the library rows
    /// (`div._sectionHeader_ca54638`) and its words
    /// (`span._titleText_1d0e44e._medium20_ ._marketText_`).
    pub const LIB_HEADING: &str = "sidebar-lib-heading";
    pub const LIB_HEADING_TITLE: &str = "sidebar-lib-heading:title";
    /// The heading's create ("+") and sort buttons and their icons
    /// (`button > svg._icon_77f3f89`, which Tidal Light colours black).
    /// TIDAL 2.47.0's `div._action_52b79ab` round the heading's buttons.
    pub const LIB_ACTION: &str = "sidebar-lib-heading:action";
    pub const LIB_CREATE: &str = "sidebar-lib-heading:create";
    pub const LIB_CREATE_ICON: &str = "sidebar-lib-heading:create:svg";
    pub const LIB_SORT: &str = "sidebar-lib-heading:sort";
    pub const LIB_SORT_ICON: &str = "sidebar-lib-heading:sort:svg";
    /// TIDAL's market text in the sidebar, as a theme's rules colour it
    /// there (no rect: hidden stand-ins after the sidebar's content): its
    /// words (`span._marketText_1lyag_1`) and a playlist's second line
    /// (`span._subtitle_c0fd197._text20_ ._paragraph10_ ._marketText_`).
    /// The sidebar takes its words' colours from them.
    pub const SIDEBAR_ROLES: &str = "sidebar-roles";
    pub const SIDEBAR_TEXT: &str = "sidebar-roles:text";
    pub const SIDEBAR_SECONDARY: &str = "sidebar-roles:secondary";
    /// `div._collectionWrapper_` around the Collection entry and its menu
    /// button (AltPlay puts its link after it).
    pub const COLLECTION_WRAPPER: &str = "sidebar-collection-wrapper";
    /// TIDAL 2.46.0's Collection submenu (`div._submenu_1951fe4`, in the
    /// document always, `_visible_c258a15` while it is open), whose pages
    /// are `a[data-test=sidebar-collection-<page>]` ([`sidebar_item`]).
    pub const COLLECTION_SUBMENU: &str = "sidebar-collection-submenu";
    /// With the collection in the sidebar, TIDAL 2.46.0's section of its
    /// pages instead of the submenu (`div._collectionSection_d0e664b`, first
    /// in the list's scroll area), its heading, and the pages as navigation
    /// rows ([`sidebar_item`]).
    pub const COLLECTION_SECTION: &str = "sidebar-collection-section";
    pub const COLLECTION_SECTION_HEADER: &str = "sidebar-collection-section:header";

    pub const FOOTER: &str = "footer-player";
    /// `nav._mobileTabBar_b6e8ee2[data-test=tab-bar]`, the narrow layout's
    /// tabs, last in the player (not shown on the desktop).
    pub const TAB_BAR: &str = "tab-bar";
    pub const PLAYER_CONTENT: &str = "player-content";
    pub const TRACK_INFO: &str = "track-info";
    pub const NOW_PLAYING_TOGGLE: &str = "now-playing-toggle";
    pub const COVER: &str = "cover";
    /// TIDAL's image cell round the cover's picture, outermost first:
    /// `div.tidal-ui__geometry.css-4d6l5a._cellImageShowVideoCover_d698c20 >
    /// div.css-16luxag > div.css-1tk08rl > img` (2.46.0 and 2.47.0).
    pub const COVER_CELL: &str = "cover:cell";
    pub const COVER_FRAME: &str = "cover:frame";
    pub const COVER_FILL: &str = "cover:fill";
    pub const COVER_IMG: &str = "cover-img";
    pub const TRACK_CONTENT: &str = "track-content";
    pub const TITLE_STACK: &str = "title-artist-stack";
    pub const TITLE: &str = "footer-track-title";
    pub const TITLE_LINK: &str = "footer-track-link";
    pub const TITLE_SPAN: &str = "footer-track-link:span";
    pub const ARTIST_ROW: &str = "artist-row";
    pub const ARTIST: &str = "footer-artist-name";
    pub const PLAYING_FROM: &str = "footer-playing-from";
    pub const SOURCE_ICON: &str = "footer-playing-from:icon";
    pub const SOURCE_TEXT: &str = "footer-playing-from:text";
    pub const SOURCE_LINK: &str = "footer-playing-from:link";
    pub const QUALITY: &str = "quality";
    pub const QUALITY_BADGE: &str = "quality-badge";
    pub const QUALITY_TEXT: &str = "quality-badge-text";
    /// The span inside the badge text that holds the label, as in TIDAL
    /// (`span > span`; Tidal Tags writes the stream's format into it).
    pub const QUALITY_LABEL: &str = "quality-badge-text:span";
    /// The badge's three gradient layers, as TIDAL 2.46.0 renders them
    /// for every quality (`._gradientLow_`, `._gradientHigh_`,
    /// `._gradientMax_`; its sheet shows the one for the badge's tier,
    /// [`super::shown_quality_gradient`]), which themes fill and round
    /// (cotton candy, radiant-lyrics, Tidal Light).
    pub const QUALITY_GRADIENT_LOW: &str = "quality-badge-gradient-low";
    pub const QUALITY_GRADIENT_HIGH: &str = "quality-badge-gradient-high";
    pub const QUALITY_GRADIENT_MAX: &str = "quality-badge-gradient-max";
    /// The badge's glow (`._glowEffect_`), which themes hide.
    pub const QUALITY_GLOW: &str = "quality-badge-glow";
    pub const ACTIONS: &str = "track-actions";
    pub const FAVORITE: &str = "favorite";
    /// The heart's `svg._icon_77f3f89 > use`, which themes fill.
    pub const FAVORITE_ICON: &str = "favorite:icon";
    pub const FAVORITE_ICON_USE: &str = "favorite:icon:use";
    /// The "..." after the heart, `button._contextMenuButton_9741d3a`.
    pub const TRACK_MORE: &str = "track-more";
    pub const CONTROLS: &str = "player-controls";
    pub const SHUFFLE: &str = "shuffle";
    pub const PREVIOUS: &str = "previous";
    pub const PLAY: &str = "play-pause";
    /// The box around the play/pause button (its `parentElement`): a
    /// plugin that takes the transport over (AltPlay) lays a round element
    /// over it with `inset: 0`.
    pub const PLAY_WRAP: &str = "play-pause-wrap";
    /// `div._playbackButton_c00b950._playButtonInner_03d539f` in that box,
    /// the button's own parent.
    pub const PLAY_INNER: &str = "play-pause-inner";
    /// `div._centerControls_527ef93`: previous, play and next, between
    /// shuffle and repeat.
    pub const CENTER_CONTROLS: &str = "center-controls";
    /// `div._skipButtonWrapper_dc2a3e5._previousWrapper_17b7a1c` round
    /// previous, `div._skipButtonWrapper_dc2a3e5` round next.
    pub const PREVIOUS_WRAP: &str = "previous-wrap";
    pub const NEXT_WRAP: &str = "next-wrap";
    pub const NEXT: &str = "next";
    pub const REPEAT: &str = "repeat";
    /// TIDAL 2.47.0's `div._centerSection_d198fed` round the transport
    /// and the scrubber row.
    pub const CENTER_SECTION: &str = "center-section";
    /// The scrubber row, `div._scrubberRow_ab735c5`: the clock, the bar's
    /// box `div._scrubberBar_471abcd` ([`SCRUBBER_BAR`]) and the length.
    pub const PROGRESS: &str = "progress";
    pub const SCRUBBER_BAR: &str = "scrubber-bar";
    pub const CURRENT_TIME_WRAP: &str = "current-time-wrap";
    pub const CURRENT_TIME: &str = "current-time";
    pub const PROGRESS_BAR: &str = "progress-bar";
    /// `div._fillingBlock_4ec6ec0._wrapper_0453bd0` in the bar, round the
    /// knob, the rail, the pointer's layer and the tooltip.
    pub const PROGRESS_WRAPPER: &str = "progress-wrapper";
    /// `div._interactionLayer_ca5d470[data-test=interaction-layer]`.
    pub const PROGRESS_INTERACTION: &str = "progress-interaction";
    /// The rail, `._range_`, and the part played inside it,
    /// `._indicator_[data-test=progress-indicator]`.
    pub const PROGRESS_RANGE: &str = "progress-range";
    pub const PROGRESS_INDICATOR: &str = "progress-indicator";
    pub const PROGRESS_KNOB: &str = "progress-knob";
    /// The seek-bar hover timestamp tooltip (`div._toolTip_01e988e._smallText_a636ed6`).
    pub const PROGRESS_TOOLTIP: &str = "progress-tooltip";
    pub const DURATION_WRAP: &str = "duration-wrap";
    pub const DURATION: &str = "duration";
    pub const UTILITY: &str = "utility-container";
    pub const UTILITY_BUTTONS: &str = "utility-buttons";
    pub const SLIDER: &str = "slider-container";
    /// The compact mode button after the volume (TIDAL 2.46.0's last
    /// utility button, `button[data-test=enter-compact-mode]`).
    pub const MINI_PLAYER: &str = "mini-player-button";
    pub const VOLUME_RANGE: &str = "volume-range";
    pub const MUTE: &str = "mute";
    pub const QUEUE: &str = "queue-button";
    /// The bar's buttons with their `svg._icon_77f3f89 > use`, which themes
    /// fill (Tidal Light's, the Cotton Candy Nights family's
    /// `._icon_77f3f89 { fill }`): button, `svg`, `use`.
    pub const BAR_ICONS: [(&str, &str, &str); 9] = [
        (SHUFFLE, "shuffle:icon", "shuffle:icon:use"),
        (PREVIOUS, "previous:icon", "previous:icon:use"),
        (PLAY, "play-pause:icon", "play-pause:icon:use"),
        (NEXT, "next:icon", "next:icon:use"),
        (REPEAT, "repeat:icon", "repeat:icon:use"),
        (QUEUE, "queue-button:icon", "queue-button:icon:use"),
        (SOUND_OUTPUT, "sound-output:icon", "sound-output:icon:use"),
        (MUTE, "mute:icon", "mute:icon:use"),
        (
            MINI_PLAYER,
            "mini-player-button:icon",
            "mini-player-button:icon:use",
        ),
    ];
    /// The sound output button after the queue's
    /// (`button._soundOutputButton_a6d011c.withBackground[data-test=select-device]`).
    pub const SOUND_OUTPUT: &str = "sound-output";
    /// The play queue panel's title (`[data-test=playqueue-title]`), where
    /// total-play-time's fork puts its pill.
    pub const QUEUE_TITLE: &str = "playqueue-title";
    /// The open play queue's side panel:
    /// `div#playQueueSidebar._container_b3e8f28._isOpen_869124d`
    /// (+ `_nowPlayingVisible_6285d60` over the now-playing view), the box
    /// themes colour (the cotton candy family's floating glass panel,
    /// radiant-lyrics' darkening, TidalCustomTheme's and Blur's
    /// `#playQueueSidebar`; Abyss Neptune's `top` on it lifts TIDAL's panel
    /// over the search field).
    pub const QUEUE_PANEL: &str = "queue-panel";
    /// `div._playQueueWrapper_cbf5aaa` inside it, around the title and rows.
    pub const QUEUE_WRAPPER: &str = "queue-wrapper";
    /// TIDAL 2.47.0's boxes in it: `div._dropContainer_2e280ea` round the
    /// items container, and its header (`div._header_f4bacf5
    /// [data-test=playqueue-header]`) with the title and the Save and
    /// Close buttons.
    pub const QUEUE_DROP: &str = "queue-drop";
    pub const QUEUE_HEADER: &str = "queue-header";
    pub const QUEUE_SAVE: &str = "queue-save";
    pub const QUEUE_CLOSE: &str = "queue-close";
    /// Hidden stand-ins for the queue rows' words (no rect): a title
    /// (`span._marketText_1lyag_1._medium20_1lyag_192`) and an artist line
    /// (`span._artistText_73966a1._text20_ ._paragraph20_ ._marketText_`)
    /// in TIDAL's `div._playQueueItemsContainer_01c88fe`. The play queue
    /// takes its words' colours from them.
    pub const QUEUE_ROLES: &str = "queue-roles";
    /// TIDAL 2.46.0's scrolling list in it (`div._playQueueItems_84488b2`),
    /// round the stand-ins below: the cotton candy family nests its rules
    /// for the queue's words under it. TIDAL's `data-test=playqueue-scroll`
    /// stays on the list round the drawn rows ([`QUEUE_LIST`]), so plugins
    /// that look for the queue's rows under it find only those.
    pub const QUEUE_ROLE_ITEMS: &str = "queue-roles:items";
    pub const QUEUE_ROLE_TEXT: &str = "queue-roles:text";
    pub const QUEUE_ROLE_SECONDARY: &str = "queue-roles:secondary";
    /// The playing song's row, its title link and its title
    /// (`div[data-test=playqueue-item] > a._titleLink_712223c >
    /// p._titleText_6563d98._textHigh_ee6a2ff`, TIDAL 2.46.0), after the
    /// other stand-ins: the colour of the queue's playing song.
    pub const QUEUE_ROLE_PLAYING_ROW: &str = "queue-roles:playing-row";
    pub const QUEUE_ROLE_PLAYING_LINK: &str = "queue-roles:playing-link";
    pub const QUEUE_ROLE_PLAYING: &str = "queue-roles:playing";
    /// Another row (`div._container_aab70e3[data-test=playqueue-item]`),
    /// and the same row under the pointer, which the queue puts over the
    /// hovered row so its `:hover` rules apply (Solo v2's soft fill): the
    /// look of the queue's other rows.
    pub const QUEUE_ROLE_ROW: &str = "queue-roles:row";
    pub const QUEUE_ROLE_HOVER_ROW: &str = "queue-roles:hover-row";
    /// The open queue's History heading (`div._stickyHeader_0f9c6bc`).
    pub const QUEUE_STICKY: &str = "queue-sticky";
    /// The open queue's list (`div[data-test=playqueue-scroll]
    /// ._playQueueItems_84488b2 > div[role=table]`) round its drawn rows.
    pub const QUEUE_LIST: &str = "queue-list";
    pub const QUEUE_TABLE: &str = "queue-table";

    pub const NOW_PLAYING: &str = "now-playing";
    pub const NP_HEADER: &str = "now-playing-header";
    /// The view's first child, `div._background_42cea4e`; while the view
    /// shows, TIDAL 2.47.0's blurred backdrop (`[data-test=player-blur-bg]
    /// ._blurRoot_01cdb8f > div._rotator_ > div._fadeLayer_ > div._overscan_
    /// > img._artworkImage_._blurImage_`, then `div._scrim_`).
    pub const NP_BACKGROUND: &str = "now-playing-background";
    pub const NP_BLUR_ROTATOR: &str = "now-playing-background:rotator";
    pub const NP_BLUR_FADE: &str = "now-playing-background:fade";
    pub const NP_BLUR_OVERSCAN: &str = "now-playing-background:overscan";
    pub const NP_BLUR_IMG: &str = "now-playing-background:img";
    pub const NP_SCRIM: &str = "now-playing-background:scrim";
    /// The `_background_` of the fullscreen section while the view is not
    /// in it (TIDAL 2.47.0 keeps one there).
    pub const NP_FULLSCREEN_BACKGROUND: &str = "now-playing-fullscreen-background";
    /// `div._contentInner_66693f5` in the view's `div._content_760a535`,
    /// round the artwork's column and the tab panel.
    pub const NP_CONTENT_INNER: &str = "now-playing-content-inner";
    /// `div._artworkContainer_a3f2f92` between the artwork's column and
    /// its tilting box.
    pub const NP_ARTWORK_CONTAINER: &str = "now-playing-artwork-container";
    /// TIDAL's three backdrop layers of the view, by their plain classes
    /// (`.now-playing-background-image`): the black, the blurred cover over
    /// it and the gradient over that.
    pub const NP_BG_IMAGE: &str = "now-playing-bg-image";
    pub const NP_BG_BLACK: &str = "now-playing-bg-black";
    pub const NP_BG_GRADIENT: &str = "now-playing-bg-gradient";
    pub const NP_CONTENT: &str = "now-playing-content";
    pub const NP_CLOSE: &str = "now-playing-close";
    /// The header's full screen button (`[data-test=new-now-playing-expand]`).
    pub const NP_EXPAND: &str = "now-playing-expand";
    /// The header's `div._buttons_ > div._contentButtons_` around its tabs,
    /// then `div._actionButtons_` around full screen and close.
    pub const NP_BUTTONS: &str = "now-playing-buttons";
    pub const NP_CONTENT_BUTTONS: &str = "now-playing-content-buttons";
    pub const NP_ACTION_BUTTONS: &str = "now-playing-action-buttons";
    pub const NP_FOOTER: &str = "now-playing-footer";
    /// TIDAL's `section._fullscreen_236d61b`, a child of the root, always
    /// there; it holds the view while that is fullscreen.
    pub const NP_FULLSCREEN: &str = "now-playing-fullscreen";
    /// The `section#nowPlaying[data-test=new-now-playing]._nowPlaying_` in
    /// [`NP_FULLSCREEN`]: the view's parts are in it while fullscreen, in
    /// the docked [`NOW_PLAYING`] otherwise.
    pub const NP_FULLSCREEN_VIEW: &str = "now-playing-fullscreen-view";
    pub const NP_ARTWORK: &str = "now-playing-artwork";
    pub const NP_ARTWORK_TILT: &str = "now-playing-artwork-tilt";
    pub const NP_ARTWORK_IMG: &str = "now-playing-artwork-img";
    pub const NP_ARTWORK_GLARE: &str = "now-playing-artwork-glare";
    /// The open credits tab as TIDAL 2.47.0 has it: `div._panelWrapper_
    /// ._panelWrapperActive_ > div._panelContent_ > div._container_
    /// [data-test=now-playing-credits] > div._scrollArea_ > div._creditsList_`.
    /// TidalEQ's tabs open the credits, hide this box and put their own
    /// panel after it.
    pub const NP_PANEL: &str = "now-playing-panel";
    pub const NP_PANEL_CONTENT: &str = "now-playing-panel-content";
    pub const NP_CREDITS: &str = "now-playing-credits";
    pub const NP_CREDITS_SCROLL: &str = "now-playing-credits-scroll";
    pub const NP_CREDITS_LIST: &str = "now-playing-credits-list";
    pub const LYRICS_CONTAINER: &str = "lyrics-container";
    pub const LYRICS: &str = "lyrics";
    /// The scroll area's viewport in [`LYRICS`] (TIDAL 2.46.0's
    /// `[data-test=now-playing-lyrics] > div`).
    pub const LYRICS_VIEWPORT: &str = "lyrics-viewport";
    /// `div._content_fef19e8` in the viewport, round the lines' box.
    pub const LYRICS_CONTENT: &str = "lyrics-content";
    /// The lines' box, `div[data-test=lyrics-text]`.
    pub const LYRICS_LINES: &str = "lyrics-lines";
    pub const LYRICS_SYNC_WRAP: &str = "lyrics-sync-wrap";
    pub const LYRICS_SYNC: &str = "lyrics-sync";

    pub const CONTEXT_MENU: &str = "contextmenu";
    pub const MODAL: &str = "confirm-modal";
    pub const MODAL_TITLE: &str = "confirm-modal:title";
    pub const MODAL_BUTTONS: &str = "confirm-modal:buttons";
    pub const MODAL_BODY: &str = "confirm-modal:body";

    /// Stand-ins for TIDAL elements every page has somewhere, never drawn:
    /// the colours themes give them become the palette's roles.
    pub const THEME_ROLES: &str = "theme-roles";
    /// `span.wave-text-body-medium[data-wave-color=textDefault]`
    pub const THEME_TEXT: &str = "theme-roles:text";
    /// `span.wave-text-body-medium[data-wave-color=textSecondary]`
    pub const THEME_SECONDARY: &str = "theme-roles:secondary";
    /// `span.wave-text-headline-bold`: a page's title (an album's, a
    /// playlist's, an artist's), whose size and spacing themes set there,
    /// in TIDAL's `h1` (Lunallena's `h1 { font-size; color }`).
    pub const THEME_HEADLINE: &str = "theme-roles:headline";
    pub const THEME_H1: &str = "theme-roles:h1";
    /// The header title of an album, playlist or mix: TIDAL's `h2` with
    /// its headline words, outside any section's `headerContainer`.
    pub const THEME_TITLE: &str = "theme-roles:title";
    pub const THEME_TITLE_TEXT: &str = "theme-roles:title-text";
    /// An artist page's name, `h2[data-test=artist-name]`.
    pub const THEME_ARTIST_NAME: &str = "theme-roles:artist-name";
    /// `span.wave-text-subheadline-bold`: a section's title on a page
    /// ("Your favorite artists") and the play queue's, in TIDAL's `h2` in
    /// its header box (Lunallena's `[class*="headerContainer"] > h2`).
    pub const THEME_SUBHEADLINE: &str = "theme-roles:subheadline";
    pub const THEME_SECTION: &str = "theme-roles:section";
    pub const THEME_H2: &str = "theme-roles:h2";
    /// `div._contextMenu_[role=menu]` (the menu surface).
    pub const THEME_MENU: &str = "theme-roles:menu";
    /// `span._actionTextInner_` in it: a menu row's words, whose size and
    /// weight themes set there (Tidal TUI's 14px).
    pub const THEME_MENU_TEXT: &str = "theme-roles:menu-text";
    /// The menu's heading, its first child (TIDAL 2.46.0:
    /// `div._header_2f58a49 > div._titleGroup_208d294 >
    /// div._title_2bc5e10[data-test=contextmenu-title]`): the title's words
    /// take TIDAL's contrast token as it stands in the menu, which a theme
    /// may set on the menu alone (Cotton Candy Nights' black).
    pub const THEME_MENU_HEADER: &str = "theme-roles:menu-header";
    pub const THEME_MENU_TITLE_GROUP: &str = "theme-roles:menu-title-group";
    pub const THEME_MENU_TITLE: &str = "theme-roles:menu-title";
    /// TIDAL's popover around a menu, `div._container_d3060bb._visible_4bed23e`,
    /// which themes paint as the menu's surface (the cotton candy family's
    /// gradient glass).
    pub const THEME_MENU_BOX: &str = "theme-roles:menu-box";
    /// A submenu's box inside a menu row, after the menu's words (TIDAL
    /// 2.46.0: `ul._actionList_1cd4298 > li > div._actionItem_e0c1e65
    /// [role=menuitem] > div._subMenuContainer_c2e42e7 >
    /// div._subMenu_706d970`), which Cotton Candy Nights paints with its
    /// gradient.
    pub const THEME_SUBMENU_LIST: &str = "theme-roles:submenu-list";
    pub const THEME_SUBMENU_ITEM: &str = "theme-roles:submenu-item";
    pub const THEME_SUBMENU_ROW: &str = "theme-roles:submenu-row";
    pub const THEME_SUBMENU_CONTAINER: &str = "theme-roles:submenu-container";
    pub const THEME_SUBMENU: &str = "theme-roles:submenu";
    /// The menu row under the pointer, in a list item of its own beside the
    /// others (TIDAL 2.46.0 gives it `_actionItemHover_b281718` besides
    /// `:hover`) and its `button._actionText_d77b98b`: floated over the row
    /// the pointer is on, so a theme's `:hover` rules for TIDAL's rows reach
    /// the rows that have no anchor of their own (a row opening a submenu, a
    /// submenu's rows): Solo v2's 8 % white, Tidal Light's grey.
    pub const THEME_MENU_HOVER_ITEM: &str = "theme-roles:menu-hover-item";
    pub const THEME_MENU_HOVER_ROW: &str = "theme-roles:menu-hover-row";
    pub const THEME_MENU_HOVER_TEXT: &str = "theme-roles:menu-hover-text";
    /// A menu row's icons, in its `button._actionText_d77b98b`: the leading
    /// one (Share's links, TIDAL 2.46.0's `span._extraLeftIconContainer_ >
    /// svg._icon_._iconSize_._iconColor_ > use`) and the chevron closing a
    /// row that opens a submenu (`span._subMenuIcon_fbc18e3 > svg._icon_ >
    /// use`), which themes fill (Cotton Candy Nights' `._contextMenu_
    /// ._icon_ > use { fill: black }`).
    pub const THEME_MENU_ROW_TEXT: &str = "theme-roles:menu-row-text";
    pub const THEME_MENU_ICON_WRAP: &str = "theme-roles:menu-icon-wrap";
    pub const THEME_MENU_ICON: &str = "theme-roles:menu-icon";
    pub const THEME_MENU_ICON_USE: &str = "theme-roles:menu-icon-use";
    pub const THEME_MENU_CHEVRON_WRAP: &str = "theme-roles:menu-chevron-wrap";
    pub const THEME_MENU_CHEVRON: &str = "theme-roles:menu-chevron";
    pub const THEME_MENU_CHEVRON_USE: &str = "theme-roles:menu-chevron-use";
    /// The search field of TIDAL 2.46.0's playlist chooser ("Add to
    /// playlist", all playlists): `div._searchField_8094337 >
    /// div._container_f1be359._searchInput_79eecb3 >
    /// input._searchField_4b7fbda[data-test=search-input]`, a box of its own
    /// that themes style apart from the header's pill (captured: Blur's
    /// white lies on the pill only, Cotton Candy Nights' pink glass on the
    /// chooser's). Tidalfast's playlist picker's filter takes its look.
    pub const CHOOSER_SEARCH_WRAP: &str = "theme-roles:chooser-search-wrap";
    pub const CHOOSER_SEARCH_FIELD: &str = "theme-roles:chooser-search";
    pub const CHOOSER_SEARCH_INPUT: &str = "theme-roles:chooser-search-input";
    /// The search field of TidaLuna's plugin store and themes tab, an MUI
    /// outlined text field (`div.MuiFormControl-root.MuiTextField-root >
    /// div.MuiInputBase-root.MuiOutlinedInput-root... >
    /// input.MuiInputBase-input.MuiOutlinedInput-input`), which the cotton
    /// candy family colours by its emotion classes (`.css-1xqp9nb`,
    /// `.css-15v65ck`). The Plugins page's search takes its look.
    pub const STORE_SEARCH_WRAP: &str = "theme-roles:store-search-wrap";
    pub const STORE_SEARCH_FIELD: &str = "theme-roles:store-search";
    pub const STORE_SEARCH_INPUT: &str = "theme-roles:store-search-input";
    /// The same popover around the open context menu.
    /// TIDAL's empty `span.context-menu`, in the shell before the main
    /// container while a menu is open (captured).
    pub const CONTEXT_MENU_LINE: &str = "context-menu-line";
    pub const CONTEXT_MENU_BOX: &str = "contextmenu-box";
    pub const CONTEXT_MENU_HEADER: &str = "contextmenu-header";
    pub const CONTEXT_MENU_IMAGE: &str = "contextmenu-header:image";
    pub const CONTEXT_MENU_TITLES: &str = "contextmenu-header:titles";
    pub const CONTEXT_MENU_TITLE: &str = "contextmenu-header:title";
    pub const CONTEXT_MENU_SUBTITLE: &str = "contextmenu-header:subtitle";
    pub const CONTEXT_MENU_CLOSE: &str = "contextmenu-close";
    /// The menu's rows, `ul[data-type=list-container__context-menu]`.
    pub const CONTEXT_MENU_LIST: &str = "contextmenu-list";

    /// `sidebar:<data-test>`
    pub fn sidebar_item(test: &str) -> String {
        format!("sidebar:{test}")
    }
    /// A navigation row's words (`span._marketText_`, which TidalCustomTheme
    /// colours by `[class^="_marketText_"]`).
    pub fn sidebar_item_label(test: &str) -> String {
        format!("sidebar:{test}:label")
    }
    /// A navigation row's icon, the `svg` before its words
    /// (TidalCustomTheme's `svg { fill }` colours it dark red in TIDAL).
    pub fn sidebar_item_icon(test: &str) -> String {
        format!("sidebar:{test}:icon")
    }
    /// The chevron of a navigation row that opens a menu (Collection's
    /// `svg._arrowRight_f57b400`).
    pub fn sidebar_item_arrow(test: &str) -> String {
        format!("sidebar:{test}:arrow")
    }
    /// The Feed row's counter, TIDAL 2.46.0's
    /// `span._badgeCounter_bd84d2f[data-test=feed-counter]` after the row's
    /// words: the number of Feed activities not seen yet, absent at 0.
    pub const FEED_COUNTER: &str = "sidebar:sidebar-feed:counter";
    /// The `div[data-type=media-table]` of a list.
    pub fn list(list: &str) -> String {
        format!("list:{list}")
    }
    /// The home page's list of shortcut tiles (`feed-list`, `feed-tiles`),
    /// a tile's link (`tile:<index>`), its box (`tile-item:<index>`) and
    /// its picture (`tile-img:<index>`).
    pub const CARD_GRID: &str = "card-grid";
    pub const HERO_COVER: &str = "hero-cover";
    pub const HERO_COVER_ART: &str = "hero-cover-art";
    pub const HERO_COVER_IMG: &str = "hero-cover-img";
    /// An album's art cell between its `_coverArt_` and the picture
    /// (`div.css-1ksq8je > div.css-1tk08rl > img`, TIDAL 2.47.0).
    pub const HERO_COVER_FRAME: &str = "hero-cover-art:frame";
    pub const HERO_COVER_FILL: &str = "hero-cover-art:fill";
    /// The header byline's picture (the album's artist, the playlist's
    /// owner): `span._creatorImageContainer_274e19d > div.
    /// _creatorImages_6cd6b4e > div._avatar_7c6d39c > img._cellImage_`.
    pub const BYLINE_PIC: &str = "byline-pic";
    pub const BYLINE_PIC_IMG: &str = "byline-pic-img";
    /// A profile page's picture (`img._profilePicture_1786ea0._artworkImage_5bde5a4`,
    /// in a box of its own).
    pub const PROFILE_PIC: &str = "profile-pic";
    pub const PROFILE_PIC_IMG: &str = "profile-pic-img";
    pub const FEED_LIST: &str = "feed-list";
    pub const FEED_TILES: &str = "feed-tiles";
    pub fn tile(index: usize) -> String {
        format!("tile:{index}")
    }
    pub fn tile_item(index: usize) -> String {
        format!("tile-item:{index}")
    }
    pub fn tile_img(index: usize) -> String {
        format!("tile-img:{index}")
    }
    /// A tile's words: an artist's name (`div._marketText_1lyag_1`), or
    /// the box round another tile's name and second line
    /// (`div._textWrapper_da25926`).
    pub fn tile_text(index: usize) -> String {
        format!("tile-text:{index}")
    }
    /// A playlist's, mix's or album's tile name.
    pub fn tile_title(index: usize) -> String {
        format!("tile-text:{index}:title")
    }
    /// Its second line ("Created by me").
    pub fn tile_subtitle(index: usize) -> String {
        format!("tile-text:{index}:subtitle")
    }
    /// A tile's play button (`button[data-test=shortcut-play-button]`).
    pub fn tile_play(index: usize) -> String {
        format!("tile-play:{index}")
    }
    /// A library row's art (`thumb:<index>`) and its picture.
    /// A library row (`lib-row:<index>`).
    pub fn lib_row(index: usize) -> String {
        format!("lib-row:{index}")
    }
    /// A library row's words (`div._textContent_462c76e`).
    pub fn lib_row_words(index: usize) -> String {
        format!("lib-row:{index}:words")
    }
    /// A library row's name (`span._marketText_._medium20_` in its words).
    pub fn lib_row_title(index: usize) -> String {
        format!("lib-row:{index}:title")
    }
    /// A library row's second line (`span._marketText_._text20_`).
    pub fn lib_row_subtitle(index: usize) -> String {
        format!("lib-row:{index}:subtitle")
    }
    /// An Explore icon link (`page-link:<index>`) and its words.
    pub fn page_link(index: usize) -> String {
        format!("page-link:{index}")
    }
    pub fn page_link_text(index: usize) -> String {
        format!("page-link-text:{index}")
    }
    pub const PAGE_LINKS: &str = "page-links";
    /// The icon links' `section` and a link's icon.
    pub fn page_links_list() -> String {
        format!("{PAGE_LINKS}:list")
    }
    pub fn page_link_icon(index: usize) -> String {
        format!("page-link-icon:{index}")
    }
    /// The `PAGE_LINKS_CLOUD` module round a row of pills; its wrappers
    /// are `cloud-module:<index>:<part>`.
    pub fn cloud_module(index: usize) -> String {
        format!("cloud-module:{index}")
    }
    /// A row of Explore's pills (`cloud-row:<index>`) and one of its pills
    /// (`cloud-btn:<index>`, numbered across the rows).
    pub fn cloud_row(index: usize) -> String {
        format!("cloud-row:{index}")
    }
    pub fn cloud_btn(index: usize) -> String {
        format!("cloud-btn:{index}")
    }
    pub fn thumb(index: usize) -> String {
        format!("thumb:{index}")
    }
    pub fn thumb_img(index: usize) -> String {
        format!("thumb-img:{index}")
    }
    /// A shelf's row of cards (`shelf:<index>`).
    pub fn shelf(index: usize) -> String {
        format!("shelf:{index}")
    }
    /// `card:<index>`: the page's visible cards in drawing order.
    pub fn card(index: usize) -> String {
        format!("card:{index}")
    }
    /// A My Collection card's grid cell (`card-cell:<index>`, TIDAL
    /// 2.46.0's `div._staticCell_d3a8e6a`) and the plain `div` in it that
    /// holds the card (`card-cell-inner:<index>`).
    pub fn card_cell(index: usize) -> String {
        format!("card-cell:{index}")
    }
    pub fn card_cell_inner(index: usize) -> String {
        format!("card-cell-inner:{index}")
    }
    /// A card's cover box (`card-cover:<index>`), the wrapper inside it
    /// (`card-cover-wrapper:<index>`) and the picture (`card-cover-img:<index>`).
    pub fn card_cover(index: usize) -> String {
        format!("card-cover:{index}")
    }
    pub fn card_cover_wrapper(index: usize) -> String {
        format!("card-cover-wrapper:{index}")
    }
    pub fn card_cover_img(index: usize) -> String {
        format!("card-cover-img:{index}")
    }
    /// The controls over a card's cover (`card-overlay:<index>`): its play
    /// button (`card-play:<index>`), and where TIDAL has them its options
    /// button (`card-menu:<index>`) and its favourite button
    /// (`card-favorite:<index>`).
    /// A shelf card's outer box (`div._card_039393f`, TIDAL 2.47.0).
    pub fn card_box(index: usize) -> String {
        format!("card-box:{index}")
    }
    /// A Featured promotion's part (`promo:<index>:<part>`; `cell`, `link`
    /// and `card` round it, `image`, `text`, `stack`, then each line's
    /// `<line>-box` and `<line>` for `kicker`, `title` and `words`).
    pub fn promo(index: usize, part: &str) -> String {
        format!("promo:{index}:{part}")
    }
    /// The play button's and the favourite button's boxes in a shelf
    /// card's overlay (`_playButtonContainer_`, `_favoriteButtonContainer_`).
    pub fn card_play_box(index: usize) -> String {
        format!("card-play-box:{index}")
    }
    pub fn card_favorite_box(index: usize) -> String {
        format!("card-favorite-box:{index}")
    }
    pub fn card_overlay(index: usize) -> String {
        format!("card-overlay:{index}")
    }
    pub fn card_play(index: usize) -> String {
        format!("card-play:{index}")
    }
    pub fn card_menu(index: usize) -> String {
        format!("card-menu:{index}")
    }
    pub fn card_favorite(index: usize) -> String {
        format!("card-favorite:{index}")
    }
    /// A card's words, as TIDAL's card holds them: `card-content:<index>`
    /// (`div._contentContainer_`), its title (`card-title:<index>`,
    /// `div._title_`) with the title's text (`card-title-text:<index>`,
    /// `span._titleText_`) and link (`card-title-link:<index>`, `a._titleLink_`,
    /// the title's words), and its subtitle (`card-subtitle:<index>`) with
    /// its parts (`card-subtitle-part:<index>:<n>`: each artist's link, a
    /// playlist's creator or a mix's line).
    pub fn card_content(index: usize) -> String {
        format!("card-content:{index}")
    }
    pub fn card_title(index: usize) -> String {
        format!("card-title:{index}")
    }
    pub fn card_title_text(index: usize) -> String {
        format!("card-title-text:{index}")
    }
    pub fn card_title_link(index: usize) -> String {
        format!("card-title-link:{index}")
    }
    pub fn card_subtitle(index: usize) -> String {
        format!("card-subtitle:{index}")
    }
    pub fn card_subtitle_part(index: usize, part: usize) -> String {
        format!("card-subtitle-part:{index}:{part}")
    }
    /// A collection cell's words have one more level: the description's
    /// inner `span` (`card-subtitle-inner:<index>`) and each artist's
    /// `span.artist-link` round its link (`card-subtitle-link:<index>:<n>`),
    /// then its meta line (`card-meta:<index>`, `div._metaContainer_`) with
    /// its words (`card-meta-text:<index>`, `span.meta-title`).
    pub fn card_subtitle_inner(index: usize) -> String {
        format!("card-subtitle-inner:{index}")
    }
    pub fn card_subtitle_link(index: usize, part: usize) -> String {
        format!("card-subtitle-link:{index}:{part}")
    }
    pub fn card_meta(index: usize) -> String {
        format!("card-meta:{index}")
    }
    pub fn card_meta_text(index: usize) -> String {
        format!("card-meta-text:{index}")
    }
    /// A shelf's header (`shelf-header:<index>`,
    /// `div._headerContainer_[data-test=horizontal-list--<MODULE>-header]`)
    /// with its title (`shelf-title:<index>`, `h2._headerText_`), its
    /// buttons (`shelf-buttons:<index>`): Previous (`shelf-previous:<index>`),
    /// Next (`shelf-next:<index>`) and View all (`shelf-view-all:<index>`,
    /// `a[data-test=view-all-link]`, with its words in
    /// `shelf-view-all-label:<index>`).
    pub fn shelf_header(index: usize) -> String {
        format!("shelf-header:{index}")
    }
    pub fn shelf_title(index: usize) -> String {
        format!("shelf-title:{index}")
    }
    pub fn shelf_buttons(index: usize) -> String {
        format!("shelf-buttons:{index}")
    }
    pub fn shelf_previous(index: usize) -> String {
        format!("shelf-previous:{index}")
    }
    pub fn shelf_next(index: usize) -> String {
        format!("shelf-next:{index}")
    }
    pub fn shelf_view_all(index: usize) -> String {
        format!("shelf-view-all:{index}")
    }
    pub fn shelf_view_all_label(index: usize) -> String {
        format!("shelf-view-all-label:{index}")
    }
    /// A page module's header row and its title's stack
    /// (`div.tidal-ui__h-stack > div.tidal-ui__v-stack > h2`), and the
    /// spacer View all sits in, on a page whose shelves are TIDAL's page
    /// modules (an album's).
    pub fn shelf_header_row(index: usize) -> String {
        format!("shelf-header-row:{index}")
    }
    pub fn shelf_title_stack(index: usize) -> String {
        format!("shelf-title-stack:{index}")
    }
    pub fn shelf_view_all_spacer(index: usize) -> String {
        format!("shelf-view-all-spacer:{index}")
    }
    /// The header of a page module that is not a shelf (Explore's Genres
    /// over its pills, a song table's title): `module-header:<index>`,
    /// its parts `module-header:<index>:<part>` (`title` the `h2`,
    /// `view-all` the link, `view-all-label` its words).
    /// A header's meta line before the release date's
    /// (`page-meta-count:<index>`), its count (`:count`) and length
    /// (`:time`).
    pub fn page_meta_count(index: usize) -> String {
        format!("page-meta-count:{index}")
    }
    pub fn module_header(index: usize) -> String {
        format!("module-header:{index}")
    }
    pub fn module_header_part(index: usize, part: &str) -> String {
        format!("module-header:{index}:{part}")
    }
    /// The artist page's header, behind which the portrait is painted.
    pub const PAGE_ARTIST_HEADER: &str = "page-artist-header";
    /// TIDAL 2.47.0's boxes in it: `_headerContainer_d8ee9b4` round the
    /// backdrop (`_profileBackground_`), the words' box (`_dataContainer_
    /// 108ce86 > _detailContainer_32ed9f5 > _textGroup_3f26c24 >
    /// _titleContainer_9fba00e > h2[data-test=artist-name]`) and the
    /// controls.
    pub const ARTIST_HEADER_BOX: &str = "page-artist-header-box";
    pub const ARTIST_BACKGROUND: &str = "page-artist-background";
    pub const ARTIST_BACKDROP: &str = "page-artist-backdrop";
    pub const ARTIST_DATA: &str = "page-artist-data";
    pub const ARTIST_DETAIL: &str = "page-artist-detail";
    pub const ARTIST_TEXT: &str = "page-artist-text";
    pub const ARTIST_TITLE_BOX: &str = "page-artist-title-box";
    pub const ARTIST_NAME: &str = "page-artist-name";
    /// The sections after the header (`_moduleContainer_c7ad3d9`), the top
    /// tracks' box in it (`_container_928ac6c`, its heading and table).
    pub const ARTIST_MODULES: &str = "page-artist-modules";
    pub const ARTIST_TOP_TRACKS: &str = "page-artist-top-tracks";
    /// `div[data-test=artist-meta]._metaText_`, the fan count's line.
    pub const PAGE_ARTIST_META: &str = "page-artist-meta";
    /// `button[data-test=follow-text-button]` on that line, and its words.
    pub const PAGE_ARTIST_FANS: &str = "page-artist-fans";
    pub const PAGE_ARTIST_FANS_TEXT: &str = "page-artist-fans-text";
    /// The plain `div` round the biography and "Read more".
    pub const PAGE_ARTIST_ABOUT: &str = "page-artist-about";
    /// `div[data-test=biography]._biography_`, its text box, and "Read more"
    /// with its words.
    pub const PAGE_BIOGRAPHY: &str = "page-biography";
    pub const PAGE_BIOGRAPHY_TEXT: &str = "page-biography-text";
    /// TIDAL 2.47.0's profile biography section (`section[data-test=profile-biography]
    /// ._container_800b403 > div._text_bda4407._clamped_c59e908`).
    pub const PAGE_PROFILE_BIOGRAPHY: &str = "page-profile-biography";
    pub const PAGE_PROFILE_BIOGRAPHY_TEXT: &str = "page-profile-biography-text";
    pub const PAGE_READ_MORE: &str = "page-read-more";
    pub const PAGE_READ_MORE_TEXT: &str = "page-read-more-text";
    /// A paragraph of the biography (`p`).
    pub fn page_biography_p(index: usize) -> String {
        format!("page-biography-p:{index}")
    }
    /// The artist's Top Tracks heading: `div._headerContainer_ec27150 >
    /// div._textContainer_ > div._headerTitleContainer_ > h2`, and its
    /// View all with the words.
    pub const PAGE_SECTION_HEAD: &str = "page-section-head";
    pub const PAGE_SECTION_TEXT: &str = "page-section-text";
    pub const PAGE_SECTION_TITLE_BOX: &str = "page-section-title-box";
    pub const PAGE_SECTION_TITLE: &str = "page-section-title";
    pub const PAGE_SECTION_ALL: &str = "page-section-all";
    pub const PAGE_SECTION_ALL_TEXT: &str = "page-section-all-text";
    /// `div[data-test=search-results]`, the search page's box, down to the
    /// filters' row and to the top results' list.
    pub const SEARCH_RESULTS: &str = "search-results";
    pub const SEARCH_TOP: &str = "search-results-top";
    pub const SEARCH_HEAD: &str = "search-results-head";
    pub const SEARCH_PILLS_AREA: &str = "search-pills-area";
    pub const SEARCH_PILLS_BOX: &str = "search-pills-box";
    pub const SEARCH_RESULTS_BOX: &str = "search-results-box";
    pub const SEARCH_HITS: &str = "search-results-top-hits";
    /// A row of the top results, by its place in the list, and a part of it.
    pub fn search_hit(index: usize) -> String {
        format!("search-hit:{index}")
    }
    pub fn search_hit_part(index: usize, part: &str) -> String {
        format!("search-hit:{index}:{part}")
    }
    /// `div[data-test=search-pills]._searchPills_`, the search filters.
    pub const SEARCH_PILLS: &str = "search-pills";
    /// A search filter, by its `data-test`, and its words.
    pub fn search_pill(test: &str) -> String {
        format!("search-pill:{test}")
    }
    pub fn search_pill_label(test: &str) -> String {
        format!("search-pill:{test}:label")
    }
    /// An artist's pinned header (`div._smallHeader_383424b`), there as in
    /// TIDAL whether it is pinned or not: its picture, name and buttons.
    pub const PINNED_ARTIST: &str = "pinned-artist";
    pub const PINNED_ARTIST_COVER: &str = "pinned-artist-cover";
    pub const PINNED_ARTIST_TEXT: &str = "pinned-artist-text";
    pub const PINNED_ARTIST_TITLE: &str = "pinned-artist-title";
    pub const PINNED_ARTIST_PRIMARY: &str = "pinned-artist-primary";
    pub const PINNED_ARTIST_CONTROLS: &str = "pinned-artist-controls";
    pub const PINNED_ARTIST_OVERFLOW: &str = "pinned-artist-overflow";
    /// A button of that header, by its `data-test`, and its words.
    pub fn pinned_button(test: &str) -> String {
        format!("pinned-artist:{test}")
    }
    pub fn pinned_button_label(test: &str) -> String {
        format!("pinned-artist:{test}:label")
    }
    /// `row:<list>:<index>`
    pub fn row(list: &str, index: usize) -> String {
        row_key(list, index, None)
    }
    /// A cell of a row: `row:<list>:<index>:<cell>` (`title`, `title-text`,
    /// `artist`, `duration`, `context`, `actions`).
    pub fn row_cell(list: &str, index: usize, cell: &str) -> String {
        row_key(list, index, Some(cell))
    }

    /// `row:<list>:<index>[:<cell>]`, written into one allocation: a list
    /// scrolling under Luna names about thirty of them for each row on
    /// screen in every frame, and `format!` took a share of the frame.
    fn row_key(list: &str, index: usize, cell: Option<&str>) -> String {
        use std::fmt::Write;
        let mut key = String::with_capacity(list.len() + cell.map_or(0, str::len) + 16);
        key.push_str("row:");
        key.push_str(list);
        key.push(':');
        let _ = write!(key, "{index}");
        if let Some(cell) = cell {
            key.push(':');
            key.push_str(cell);
        }
        key
    }
    /// `now-playing-tab:<name>` (`button[data-test=toggle-<name>]` in the
    /// now-playing header); its label is `now-playing-tab:<name>:span`.
    pub fn now_playing_tab(name: &str) -> String {
        format!("now-playing-tab:{name}")
    }
    /// A row of the open queue, `queue-item:<id>` (`history:<i>`,
    /// `current`, `next:<i>`): TIDAL 2.46.0's `div[data-test=playqueue-item]`;
    /// its parts are `<row>:img` (the cover's `img`), `<row>:title` (the
    /// title's `p`), `<row>:artists` and `<row>:artist:<i>`.
    pub fn queue_item(id: &str) -> String {
        format!("queue-item:{id}")
    }
    /// `lyric:<index>`
    pub fn lyric(index: usize) -> String {
        format!("lyric:{index}")
    }
    /// `contextmenu:<index>` (the `[data-type=contextmenu-item]` row). Its
    /// parts are `<row>:li` (the `li` round it), `<row>:a` (its button or
    /// link) and `<row>:label`.
    pub fn menu_item(index: usize) -> String {
        format!("contextmenu:{index}")
    }
    /// `<row>.<index>`: a row of the submenu that `row` opens.
    pub fn submenu_item(row: &str, index: usize) -> String {
        format!("{row}.{index}")
    }
    /// The box of the submenu that `row` opens (`div._subMenuContainer_`).
    pub fn submenu(row: &str) -> String {
        format!("{row}:sub")
    }
    /// That submenu's rows, its `ul`.
    pub fn submenu_list(row: &str) -> String {
        format!("{row}:list")
    }
    /// `confirm-modal:button:<index>`
    pub fn settings_tab(index: usize) -> String {
        format!("settings:tab:{index}")
    }
    pub fn settings_section(index: usize) -> String {
        format!("settings:section:{index}")
    }
    pub fn settings_row_key(section: usize, index: usize) -> String {
        format!("settings:row:{section}:{index}")
    }
    pub fn modal_button(index: usize) -> String {
        format!("confirm-modal:button:{index}")
    }

    // ---- TIDAL 2.49.0 anchors & data-test keys ----------------------------

    /// Header settings gear button (`button[data-test=header-settings-menu-button]`).
    pub const HEADER_SETTINGS_MENU_BUTTON: &str = "header-settings-menu-button";
    /// Sidebar Studio navigation link (`a[data-test=sidebar-studio]`).
    pub const SIDEBAR_STUDIO: &str = "sidebar:sidebar-studio";
    /// Narrow-layout tab bar Studio link (`a[data-test=tab-bar-studio]`).
    pub const TAB_BAR_STUDIO: &str = "tab-bar:studio";
    /// Player bar / track action block button (`button[data-test=block]`).
    pub const BLOCK: &str = "footer-block-button";
    /// Alias of [`SEARCH`] (`div[data-test=search-popover-container]`).
    pub const SEARCH_POPOVER_CONTAINER: &str = SEARCH;
    /// Alias of [`SEARCH_INPUT`] (`input[data-test=search-popover-search-field]`).
    pub const SEARCH_POPOVER_SEARCH_FIELD: &str = SEARCH_INPUT;

    /// Studio landing page (`section[data-test=studio-page]`).
    pub const STUDIO_PAGE: &str = "studio-page";
    pub const STUDIO_HEADER: &str = "studio-header";
    pub const STUDIO_TITLE: &str = "studio-title";
    pub const STUDIO_THEME: &str = "studio-theme";
    pub const STUDIO_PROFILE_CARD: &str = "studio-profile-card";
    pub const STUDIO_AVATAR: &str = "studio-avatar";
    pub const STUDIO_VIEW_PROFILE: &str = "studio-view-profile";
    pub const STUDIO_UPLOADS_TILE: &str = "studio-uploads-tile";
    pub const STUDIO_STATS_CARD: &str = "studio-stats-card";

    /// Studio Insights / Stats page (`section[data-test=studio-stats-page]`).
    pub const STUDIO_STATS_PAGE: &str = "studio-stats-page";
    pub const STUDIO_STATS_CONTROLS: &str = "studio-stats-controls";
    pub const STUDIO_STATS_RANGE: &str = "studio-stats-range";
    pub const STUDIO_STATS_STREAMS: &str = "studio-stats-streams";
    pub const STUDIO_STATS_STREAMS_CHART: &str = "studio-stats-streams-chart";

    /// Profile and Edit Profile anchors.
    pub const PROFILE_BACKDROP: &str = ARTIST_BACKDROP;
    pub const PROFILE_NAME: &str = "profile-name";
    pub const PROFILE_POSTER: &str = "profile-poster";
    pub const PROFILE_SECTIONS: &str = "profile-sections";
    pub fn profile_section_tab(id: &str) -> String {
        format!("profile-sections:tab:{id}")
    }
    pub const EDIT_PROFILE_SECTION: &str = "edit-profile-section";
    pub const EDIT_PROFILE_COLORS_BUTTON: &str = "edit-profile-colors-button";
    pub const PROFILE_COLORS_EDITOR: &str = "profile-colors-editor";
    pub const SAVE_PROFILE_COLORS: &str = "save-profile-colors";

    /// Your Uploads browser and folder cards.
    pub const YOUR_UPLOADS_PAGE: &str = "your-uploads-page";
    pub const UPLOADS_BROWSER: &str = "uploads-browser";
    pub const UPLOADS_GRID: &str = "uploads-grid";
    pub fn folder_card(index: usize) -> String {
        format!("folder-card:{index}")
    }
    pub fn folder_card_title(index: usize) -> String {
        format!("folder-card:{index}:title")
    }
    pub fn folder_card_subtitle(index: usize) -> String {
        format!("folder-card:{index}:subtitle")
    }

    /// Track row BPM, Key and Block cells.
    pub fn track_row_bpm(list: &str, index: usize) -> String {
        row_cell(list, index, "bpm")
    }
    pub fn track_row_key(list: &str, index: usize) -> String {
        row_cell(list, index, "key")
    }
    pub fn track_row_block(list: &str, index: usize) -> String {
        row_cell(list, index, "block")
    }

    /// Settings & Blocked content `data-test` identifiers and anchors.
    pub const SETTINGS_PAGE_GENERAL: &str = "settings-page-general";
    pub const SETTINGS_PAGE_ACCOUNT: &str = "settings-page-account";
    pub const SETTINGS_PAGE_ABOUT: &str = "settings-page-about";
    pub const SETTINGS_TAB_GENERAL: &str = "settings-tab--general";
    pub const SETTINGS_TAB_ACCOUNT: &str = "settings-tab--account";
    pub const SETTINGS_TAB_ABOUT: &str = "settings-tab--about";
    pub const AUDIO_QUALITY_LOW: &str = "audio-quality-low";
    pub const AUDIO_QUALITY_HIGH: &str = "audio-quality-high";
    pub const AUDIO_QUALITY_MAX: &str = "audio-quality-max";
    pub const AUDIO_QUALITY_LOW_SELECT: &str = "audio-quality-low-select";
    pub const APPEARANCE_COLOR: &str = "appearance-color";
    pub const APPEARANCE_BLUR: &str = "appearance-blur";
    pub const SWITCH_VOLUME_NORMALIZATION: &str = "switch-volume-normalization";
    pub const SWITCH_AUTOPLAY: &str = "switch-autoplay";
    pub const SWITCH_EXPLICIT_CONTENT: &str = "switch-explicit-content";
    pub const SWITCH_AI_CONTENT: &str = "switch-ai-content";
    pub const SWITCH_DJ_METADATA: &str = "switch-dj-metadata";
    pub const SWITCH_DJ_METADATA_KEY_CAMELOT: &str = "switch-dj-metadata-key-camelot";
    pub const SWITCH_HIDE_UPLOAD_TAB: &str = "switch-hide-upload-tab";
    pub const SWITCH_PIN_COLLECTION_TO_SIDEBAR: &str = "switch-pin-collection-to-sidebar";
    pub const SWITCH_STARTUP: &str = "switch-startup";
    pub const SWITCH_CLOSE_TO_TRAY: &str = "switch-close-to-tray";
    pub const LINK_BLOCKED_CONTENT: &str = "link-blocked-content";
    pub const BLOCKS_PAGE: &str = "blocks-page";
    pub const BLOCKS_TABS: &str = "blocks-tabs";
    pub const BLOCKS_TRACKS: &str = "blocks--tracks";
    pub const BLOCKS_VIDEOS: &str = "blocks--videos";
    pub const BLOCKS_ARTISTS: &str = "blocks--artists";
    pub const BUTTON_LASTFM: &str = "button-lastfm";
    pub const BUTTON_MANAGE_PROFILE: &str = "button-manage-profile";
    pub const BUTTON_MANAGE_SUBSCRIPTION: &str = "button-manage-subscription";
    pub const BUTTON_PRIVACY_PREFERENCES: &str = "button-privacy-preferences";
    pub const BUTTON_DESKTOP_RELEASE_NOTES: &str = "button-desktop-release-notes";
    pub const BUTTON_RELEASE_NOTES: &str = "button-release-notes";
}

/// How high TIDAL 2.47.0 paints the element `key` and what it holds over
/// the page's flow, as its `position` and `z-index` stack it: a page's
/// sticky small header over the page that scrolls under it, `#mainHeader`
/// and `#footerPlayer` over `main`'s scrolled content, the now-playing
/// view, the play queue's panel, menus and dialogs over all of those.
/// `None` for an element that keeps its parent's level (the flow is 0).
/// Hit testing goes by it ([`crate::ui::plugin_dom`]), as Chromium's
/// follows paint order.
pub fn stack_level(key: &str) -> Option<u8> {
    use keys::*;
    Some(match key {
        PAGE_SMALL_HEADER | PINNED_ARTIST => 1,
        HEADER => 2,
        NOW_PLAYING | NP_FULLSCREEN | NP_FULLSCREEN_VIEW => 3,
        FOOTER | QUEUE_PANEL | NP_HEADER => 4,
        CONTEXT_MENU_BOX | MODAL | SEARCH_POPOVER | COLLECTION_SUBMENU => 5,
        _ => return None,
    })
}

/// Hashed classes plugins hard-code; emitted exactly.
const LITERAL_CLASSES: &[(&str, &str)] = &[
    // TIDAL's own hashes (desktop 2.43) for modules themes name exactly
    // (`._mainContainer_6519c30`), collected from the Luna themes in
    // luna-compat.md where one module has one hash.
    ("actionItem", "_actionItem_e0c1e65"),
    ("actionTextInner", "_actionTextInner_a14f37c"),
    ("albumColumn", "_albumColumn_907bff3"),
    ("artistColumn", "_artistColumn_1e5bae0"),
    ("contextColumn", "_contextColumn_e03c0a9"),
    ("artistName", "_artistName_a1d1fe6"),
    // The bar's cover (`button._artworkContainer_3cdbf46 >
    // figure._artwork_941d1cf`, 2.47.0's `_artwork_633cf14` with it).
    // TIDAL 2.46.0 has a dozen `_artwork_` modules (a playlist's header art
    // is `button._artwork_1d717fe`): a theme's rule for one of them (the
    // cotton candy family's `._artwork_b010eae { border-radius: 1em }`)
    // reaches that one alone.
    ("artwork", "_artwork_941d1cf"),
    ("artworkContainer", "_artworkContainer_3cdbf46"),
    ("bar", "_bar_5b9ac59"),
    ("bpmColumn", "_bpmColumn_586ca98"),
    // A collection card's cell (`article._cellContainer_19b23ad`). TIDAL
    // 2.46.0 has two more `_cellContainer_` modules, the queue song's cell
    // (`_cellContainer_182d240`) and its cover (`_cellContainer_c39825b`),
    // which carry those exact hashes here: a theme's rule for one of the
    // three reaches that one alone (the cotton candy family rounds the
    // queue's cells, not their covers).
    ("cellContainer", "_cellContainer_19b23ad"),
    ("cellImage", "_cellImage_0ef8dd3"),
    ("closeButton", "_closeButton_560a9f3"),
    ("contentArea", "_contentArea_cf918f9"),
    ("contextMenu", "_contextMenu_8606b2d"),
    ("current", "_current_8d537f4"),
    ("favoriteButton", "_favoriteButton_499c518"),
    ("fixedNavigation", "_fixedNavigation_00842ee"),
    ("flexWrapper", "_flexWrapper_9d7a784"),
    ("fullscreen", "_fullscreen_236d61b"),
    ("keyColumn", "_keyColumn_0b612a0"),
    ("main", "_main_a5d9f44"),
    ("mainContainer", "_mainContainer_6519c30"),
    ("marketPill", "_marketPill_mgnrp_3"),
    ("nowPlayingContainer", "_nowPlayingContainer_88d37df"),
    ("progressBarWrapper", "_progressBarWrapper_f1fad6d"),
    ("range", "_range_ce0e571"),
    ("indicator", "_indicator_46d3a9b"),
    ("searchField", "_searchField_b2eb7f7"),
    // TIDAL 2.47.0's `aside#sidebar._sidebar_4927556._newSidebar_f871cc1`
    // (captured). Older builds' `_sidebar_` modules match nothing there:
    // Tidal Light's `._sidebar_54f18f3` is one shade, and its
    // `._newSidebar_f871cc1` the shade TIDAL's sidebar has.
    ("newSidebar", "_newSidebar_f871cc1"),
    ("sidebar", "_sidebar_4927556"),
    ("sidebarWrapper", "_sidebarWrapper_2f256ce"),
    ("solidHeader", "_solidHeader_2b3f298"),
    ("syncButton", "_syncButton_8b33227"),
    ("tableRow", "_tableRow_299a426"),
    ("tableRowSelected", "_tableRowSelected_fb04c2a"),
    // TIDAL 2.46.0's track list heading row, `[class="_tableHeader_ebaf366
    // _smallText_a636ed6"]` (the cotton candy family's and Sugarcoat's
    // heading colours).
    ("tableHeader", "_tableHeader_ebaf366"),
    ("timeColumn", "_timeColumn_3cd7564"),
    ("dateAddedColumn", "_dateAddedColumn_87dfbd3"),
    ("titleCell", "_titleCell_e18305f"),
    // A track row's title cell and the list heading's title column (TIDAL
    // 2.46.0, captured: `div._titleColumn_ac57455[data-test=table-row-title]
    // > div._flexWrapper_9d7a784._titleCell_e18305f > span._titleText_`).
    ("titleColumn", "_titleColumn_ac57455"),
    // TIDAL 2.46.0 has a `_titleText_` module per place, each its own hash
    // (the queue's `_titleText_6563d98`, the mini header's
    // `_titleText_e186d6e`), which themes colour apart: the track list's
    // title is this one.
    ("titleText", "_titleText_51cccae"),
    ("trackContent", "_trackContent_7b758a9"),
    ("utilityButtons", "_utilityButtons_4d7aaf9"),
    // The player bar's other parts, the header's search box and the shell:
    // TIDAL 2.49 has one module of each name.
    ("titleArtistStack", "_titleArtistStack_f04ea70"),
    ("playerContent", "_playerContent_8ec26af"),
    ("centerSection", "_centerSection_d198fed"),
    ("playbackControls", "_playbackControls_991c4b2"),
    ("scrubberRow", "_scrubberRow_ab735c5"),
    ("scrubberTime", "_scrubberTime_f2b9e3c"),
    ("scrubberTimeText", "_scrubberTimeText_5696619"),
    ("scrubberBar", "_scrubberBar_471abcd"),
    ("knob", "_knob_653f2fc"),
    ("interactionLayer", "_interactionLayer_ca5d470"),
    ("utilityContainer", "_utilityContainer_4b1f859"),
    ("sliderContainer", "_sliderContainer_da74942"),
    ("qualityBadgeContainer", "_qualityBadgeContainer_b9ec6fa"),
    ("searchFieldWithPopover", "_searchFieldWithPopover_267e090"),
    ("containerRow", "_containerRow_1fe391c"),
    ("navigationItem", "_navigationItem_4e9deae"),
    ("nativeRange", "_nativeRange_7e12413"),
    ("title", "_title_a453dad"),
    ("icon", "_icon_77f3f89"),
    ("link", "_link_ce56174"),
    ("artworkTilt", "_artworkTilt_1c6d5cc"),
    // The now-playing cover's tilting box (TIDAL 2.46.0 and 2.47.0).
    ("tilt", "_tilt_8fda471"),
    ("gradientMax", "_gradientMax_9111fba"),
    ("max", "_max_894bc7c"),
    ("badgeText", "_badgeText_1c9dd30"),
    ("gradientHigh", "_gradientHigh_87f2c3b"),
    ("high", "_high_4b5525b"),
    ("gradientLow", "_gradientLow_3f9bc0d"),
    ("badge", "_badge_7b2911e"),
    ("glowEffect", "_glowEffect_74c5e85"),
    ("player", "_player_8c80ae6"),
    ("veil", "_veil_9a0b2e0"),
    ("container", "_container_b3e8f28"),
    ("isOpen", "_isOpen_869124d"),
    ("playQueueWrapper", "_playQueueWrapper_cbf5aaa"),
    ("nowPlayingVisible", "_nowPlayingVisible_6285d60"),
    ("glare", "_glare_fdbaeab"),
    ("notFullscreen", "_notFullscreen_60c5a14"),
    // TIDAL's card; its wrapper and other modules have their own `_card_`
    // hashes, which themes style differently.
    ("card", "_card_38c6c04"),
    ("artistVariant", "_artistVariant_63c8c96"),
    // A card's cover: `._card_38c6c04 > ._aspectRatio1x1_8faaf4e._imageContainer_c0c79a9
    // > ._imageWrapper_aecc0c5 > img`, the classes themes name.
    ("aspectRatio1x1", "_aspectRatio1x1_8faaf4e"),
    ("imageContainer", "_imageContainer_c0c79a9"),
    ("imageWrapper", "_imageWrapper_aecc0c5"),
    // The bar's title box. TIDAL 2.46.0 has nine `_titleContainer_`
    // modules; the cotton candy family's `[class="_titleContainer_9fba00e"]
    // { transform: translateX(-.38em) }` names an older album title's,
    // which is none of them, and moved the bar's title here.
    ("titleContainer", "_titleContainer_2da23c0"),
    // A header's meta words (`span.wave-text-capital-demi._metaItem_ed501cd
    // [data-wave-color=textSecondary]`, TIDAL 2.46.0's only `_metaItem_`).
    ("metaItem", "_metaItem_ed501cd"),
];

/// Module names whose anchors carry TIDAL's exact hash, which differs by
/// page (see [`page_data_class`]).
const PAGE_LITERALS: &[&str] = &[
    "dataContainer",
    "actionContainer",
    "smallButtons",
    "actionSmallButtons",
    "overflowButtons",
];

/// TIDAL 2.47.0's header controls on an album and on a playlist (captured):
/// the controls box, the album's box round the pills and the captioned
/// buttons (new in 2.47.0), the box round the Play and Shuffle pills, the
/// pills' own class, the captioned buttons' box and its overflow box. Each is the
/// page's own module, which themes name by hash (the cotton candy family's
/// `[class="_smallButtons_5c1ea50"] { [data-wave-color="textDefault"] {
/// color } }` colours an album's captions, not a playlist's, whose box is
/// `_smallButtons_1da13ba _actionSmallButtons_6ce346a`). Other pages keep
/// the album's captioned buttons and no class of their own. An artist's
/// (2.47.0, captured): `div[data-test=header-controls-wrapper]
/// ._actionContainer_7bd364b > div._primaryButtons_2b378d9` holds the pills
/// and `div[data-test=header-controls]._buttons_ff12873` the captioned
/// buttons, each `svg` and `span._text_0e64cb5` straight in the button.
struct HeaderMarkup {
    controls_test: &'static str,
    small_test: Option<&'static str>,
    artist: bool,
    controls: Option<&'static str>,
    primary: Option<&'static str>,
    pills: Option<&'static str>,
    pill: Option<&'static str>,
    small: &'static [&'static str],
    overflow: &'static str,
}

fn header_markup(page_id: Option<&str>) -> HeaderMarkup {
    match page_id {
        Some("artist") => HeaderMarkup {
            controls_test: "header-controls-wrapper",
            small_test: Some("header-controls"),
            artist: true,
            controls: Some("_actionContainer_7bd364b"),
            primary: None,
            pills: Some("_primaryButtons_2b378d9"),
            pill: Some("_button_b988d60"),
            small: &["_buttons_ff12873"],
            overflow: "_overflowButtons_bff78b0",
        },
        Some("album") => HeaderMarkup {
            controls_test: "header-controls",
            small_test: None,
            artist: false,
            controls: Some("_actionContainer_5bb1c14"),
            primary: Some("_primaryActions_097c7f3"),
            pills: Some("_container_84abbc3"),
            pill: Some("_button_f1c7fcb"),
            small: &["_smallButtons_5c1ea50"],
            overflow: "_overflowButtons_246e699",
        },
        Some("playlist") => HeaderMarkup {
            controls_test: "header-controls",
            small_test: None,
            artist: false,
            controls: Some("_actionContainer_334aa3b"),
            primary: None,
            pills: Some("_container_5a08754"),
            pill: Some("_button_d5e0865"),
            small: &["_smallButtons_1da13ba", "_actionSmallButtons_6ce346a"],
            overflow: "_overflowButtons_aee4e69",
        },
        // The Tracks page's Play and Shuffle sit in `div._headerButtons_
        // 303231d` (2.49.0; legacy 2.47.0 `_headerButtons_8292d93` kept
        // alongside so both theme generations match), no `data-test`.
        Some("mycollection_tracks") => HeaderMarkup {
            controls_test: "",
            small_test: None,
            artist: false,
            controls: Some("_headerButtons_303231d _headerButtons_8292d93"),
            primary: None,
            pills: None,
            pill: None,
            small: &["_smallButtons_5c1ea50"],
            overflow: "_overflowButtons_246e699",
        },
        _ => HeaderMarkup {
            controls_test: "header-controls",
            small_test: None,
            artist: false,
            controls: None,
            primary: None,
            pills: None,
            pill: None,
            small: &["_smallButtons_5c1ea50"],
            overflow: "_overflowButtons_246e699",
        },
    }
}

/// Module names whose anchors carry TIDAL's exact hash: a theme's class
/// for one of them must name that hash (the selector engine matches other
/// modules whatever their hash).
pub(crate) fn literal_module_names() -> Vec<&'static str> {
    LITERAL_CLASSES
        .iter()
        .map(|(name, _)| *name)
        .chain(PAGE_LITERALS.iter().copied())
        .collect()
}

/// Classes anchors carry as TIDAL's exact ones where other anchors share
/// their module's name: a theme's class of that name with another hash does
/// not match them (TIDAL 2.47.0's page header containers, which a theme's
/// older `[class="_headerContainer_ee5acc5"]` misses in TIDAL, while its
/// section headers' `_headerContainer_` still match whatever the hash).
pub(crate) fn literal_classes() -> Vec<&'static str> {
    ["album", "playlist"]
        .into_iter()
        .filter_map(|p| header_container_class(Some(p)))
        .collect()
}

/// An album's or playlist's header box, TIDAL 2.46.0's own module for the
/// page: themes name it by hash, and the hashes of older TIDAL builds they
/// still carry match nothing there (the cotton candy family's
/// `[class="_dataContainer_108ce86"] { transform: translateY(-6em) }`,
/// once an artist page's, lifted the album header 84 points here).
/// An album's or playlist's title as TIDAL 2.46.0 marks it up: the details
/// box round it and the title's own module (`h2.wave-text-title-bold.
/// _titleText_7494646._selectableText_e3d7134` in `div._detailContainer_
/// 5b36b6c` on an album, `h2..._title_c9bc1b1...` in `_detailContainer_
/// 105eeff` on a playlist). Other pages keep the page's `h1`.
fn header_title_markup(page_id: Option<&str>) -> Option<(&'static str, &'static str)> {
    match page_id {
        Some("album") => Some(("_detailContainer_5b36b6c", "_titleText_7494646")),
        Some("playlist") => Some(("_detailContainer_105eeff", "_title_c9bc1b1")),
        _ => None,
    }
}

/// An album's credits page's tabs and cards ([`CreditsPage`]), under the
/// page after its header, as TIDAL 2.47.0 draws them (captured).
fn credits_nodes(out: &mut Vec<HostNode>, credits: &CreditsPage) {
    let part = |name: &str| format!("credits:{name}");
    let whole = match (credits.tabs, credits.grid) {
        (Some(t), Some(g)) => Some(union(t, g)),
        (t, g) => t.or(g),
    };
    out.push(
        el(part("wrap"), Some(keys::PAGE), "div")
            .class("_defaultStyles_a1b9da9")
            .at(whole),
    );
    out.push(
        el(part("tabs-box"), Some(&part("wrap")), "div")
            .class("_tabs_961bc10 _tabs_4428a34")
            .at(whole),
    );
    out.push(
        el(part("react-tabs"), Some(&part("tabs-box")), "div")
            .class("react-tabs")
            .at(whole),
    );
    out.push(
        el(part("tablist"), Some(&part("react-tabs")), "ul")
            .attr("role", "tablist")
            .class("_tabs_961bc10 _tabs_4428a34 _tabs_bd5998e _subtitle_9a4d361")
            .at(credits.tabs),
    );
    let tests = ["album-info-tab-credits", "album-info-tab-info"];
    for (i, (test, (words, rect, open))) in tests.into_iter().zip(&credits.tab).enumerate() {
        let mut tab = el(part(&format!("tab:{i}")), Some(&part("tablist")), "li")
            .attr("role", "tab")
            .attr("aria-selected", if *open { "true" } else { "false" })
            .test(test)
            .class("_tab_0605277 _tab_de655ff");
        if *open {
            tab = tab.class("_tabActive_efeaad7 _tabActive_a5f6bf0");
        }
        out.push(tab.text(words.clone()).at(*rect));
    }
    for (i, (_, _, open)) in credits.tab.iter().enumerate() {
        let mut panel = el(
            part(&format!("panel:{i}")),
            Some(&part("react-tabs")),
            "div",
        )
        .attr("role", "tabpanel")
        .class("_tabContentWrapper_b7436c3");
        if *open {
            panel = panel
                .class("react-tabs__tab-panel--selected")
                .at(credits.grid);
        }
        out.push(panel);
    }
    if credits.grid.is_none() {
        return;
    }
    let grid = part("grid");
    out.push(
        el(grid.clone(), Some(&part("panel:0")), "div")
            .test("album-info-track-credits")
            .class("_creditsTab_224737c")
            .at(credits.grid),
    );
    for card in &credits.cards {
        let part = |name: &str| format!("credits:{}:{name}", card.index);
        out.push(
            el(part("item"), Some(&grid), "div")
                .test("album-info-item")
                .class("_item_235a32d _item_e08d6d4")
                .at(card.rect),
        );
        out.push(el(part("outer"), Some(&part("item")), "div").at(card.rect));
        out.push(el(part("inner"), Some(&part("outer")), "div").at(card.rect));
        out.push(
            el(part("credits"), Some(&part("inner")), "div")
                .class("_credits_935a1bc")
                .at(card.rect),
        );
        out.push(
            el(part("header"), Some(&part("credits")), "div")
                .class("_header_b63e4d1 _header_08270d6")
                .at(card.band),
        );
        out.push(
            el(part("number"), Some(&part("header")), "div")
                .class("_trackNumber_8146bfc _trackNumber_fdb61dc")
                .text(card.number.0.clone())
                .at(card.number.1),
        );
        // Live TIDAL 2.47.0 credits header play button (captured 24 by 24).
        out.push(
            el(part("play"), Some(&part("header")), "button")
                .class("_playPauseButton_c23e0f2 _noPadding_9cb3eea _iconButton_4b3ed40 _notCircleIcon_dad7d82")
                .attr("type", "button")
                .attr("style", CREDITS_ICON_BUTTON_SIZE),
        );
        let lines = match (card.title_line, card.artists.1) {
            (Some(t), Some(a)) => Some(union(t, a)),
            (t, a) => t.or(a),
        };
        out.push(
            el(part("text"), Some(&part("header")), "div")
                .class("_titleAndArtistName_9f451e9")
                .at(lines),
        );
        out.push(
            el(part("title"), Some(&part("text")), "div")
                .class("_title_3b8740e _title_46662dc")
                .at(card.title_line),
        );
        out.push(
            el(part("title-text"), Some(&part("title")), "span")
                .class("_clipText_2333e9d")
                .text(card.title.0.clone())
                .at(card.title.1),
        );
        out.push(
            el(part("names"), Some(&part("text")), "div")
                .class("_nameContainer_859f7a9")
                .at(card.artists.1),
        );
        out.push(
            el(part("artists"), Some(&part("names")), "div")
                .class("_artistName_9eba5aa _artistName_a1d1fe6 _clipText_2333e9d")
                .text(card.artists.0.clone())
                .at(card.artists.1),
        );
        if card.menu.is_some() {
            out.push(
                el(part("menu"), Some(&part("header")), "button")
                    .class("_button_a3412d0")
                    .at(card.menu),
            );
            out.push(
                el(part("menu:icon"), Some(&part("menu")), "svg")
                    .class("_icon_77f3f89")
                    .at(card.menu),
            );
        }
        out.push(
            el(part("cells"), Some(&part("credits")), "div")
                .class("_mediaCreditsPadded_aa84d38 _mediaCredits_568fa50")
                .at(card.body),
        );
        for (c, cell) in card.cells.iter().enumerate() {
            let key = part(&format!("cell:{c}"));
            let names = format!("{key}:names");
            out.push(
                el(key.clone(), Some(&part("cells")), "div")
                    .class("_creditsCell_baf4240")
                    .at(cell.rect),
            );
            out.push(
                el(format!("{key}:role"), Some(&key), "span")
                    .class("wave-text-capital-demi")
                    .text(cell.role.0.clone())
                    .at(cell.role.1),
            );
            out.push(
                el(names.clone(), Some(&key), "span")
                    .class("wave-text-description-medium _creditsCellText_a9d5ff3")
                    .at(cell.names),
            );
            for (a, (name, rect)) in cell.artists.iter().enumerate() {
                out.push(
                    el(format!("{key}:artist:{a}"), Some(&names), "a")
                        .test("grid-item-detail-text-title-artist")
                        .class("_item_39605ae _link_6a45a19")
                        .text(name.clone())
                        .at(*rect),
                );
            }
            if cell.divider.is_some() {
                let divider = format!("{key}:divider");
                out.push(
                    el(divider.clone(), Some(&key), "ul")
                        .class("_container_f828f44 _container_e7f3ee2")
                        .at(cell.divider),
                );
                out.push(
                    el(format!("{divider}:li"), Some(&divider), "li")
                        .class("_divider_6f8a95c _divider_244b269")
                        .at(cell.divider),
                );
            }
        }
    }
}

/// Explore's and home's Featured promotions as TIDAL 2.47.0's (captured):
/// `div.tidal-ui__occlusion > a._link_1510a6a._link_6a45a19 >
/// article[data-test=promo-cell]._promotionCell_a3b3a98 >
/// img._image_c235f90, div > div.tidal-ui__v-stack > div.tidal-ui__spacer
/// > span` for the capital label (`wave-text-capital-demi._header_1e461f6`),
/// the title (`wave-text-subheadline-bold-small._title_66d3d0b`) and the
/// line of text (`wave-text-description-medium`).
fn promo_nodes(out: &mut Vec<HostNode>, page: &Page) {
    const LINES: [(&str, &str, &str); 3] = [
        (
            "kicker",
            "css-uztxzd",
            "wave-text-capital-demi _header_1e461f6",
        ),
        (
            "title",
            "css-u1kl8k",
            "wave-text-subheadline-bold-small _title_66d3d0b",
        ),
        ("words", "css-1feu2hp", "wave-text-description-medium"),
    ];
    for (i, promo) in page.promos.iter().enumerate() {
        let parent = promo
            .shelf
            .filter(|s| *s < page.shelves.len())
            .map_or_else(|| keys::PAGE.to_string(), keys::shelf);
        let part = |name: &str| keys::promo(i, name);
        out.push(
            el(part("cell"), Some(&parent), "div")
                .class("tidal-ui__occlusion _occlusion_de6b9d3")
                .at(promo.rect),
        );
        out.push(
            el(part("link"), Some(&part("cell")), "a")
                .class("_link_1510a6a _link_6a45a19")
                .at(promo.rect),
        );
        out.push(
            el(part("card"), Some(&part("link")), "article")
                .class("_promotionCell_a3b3a98")
                .test("promo-cell")
                .at(promo.rect),
        );
        out.push(
            el(part("image"), Some(&part("card")), "img")
                .class("_image_c235f90 _image_145331a")
                .at(promo.image),
        );
        out.push(el(part("text"), Some(&part("card")), "div").at(promo.text));
        out.push(
            el(part("stack"), Some(&part("text")), "div")
                .class("tidal-ui__v-stack css-1716k3v")
                .at(promo.text),
        );
        for ((name, spacer, words), line) in LINES.iter().zip(&promo.lines) {
            let Some(line) = line else { continue };
            let boxed = format!("{name}-box");
            out.push(
                el(part(&boxed), Some(&part("stack")), "div")
                    .class("tidal-ui__spacer")
                    .class(*spacer)
                    .at(line.line),
            );
            out.push(
                el(part(name), Some(&part(&boxed)), "span")
                    .class(*words)
                    .text(line.words.clone())
                    .at(line.rect),
            );
        }
    }
}

/// TIDAL 2.47.0's box round an album's or playlist's header box and its
/// controls.
/// A module of TIDAL 2.47.0's page (`div.tidal-ui__occlusion.<TYPE>.
/// _defaultStyles_a1b9da9._occlusion_de6b9d3[data-test=occluded-module]
/// [data-type=module]`), a wrapper that paints nothing of its own.
fn page_module(key: &str, parent: &str, kind: &'static str) -> HostNode {
    el(key, Some(parent), "div")
        .class("tidal-ui__occlusion")
        .class(kind)
        .class("_defaultStyles_a1b9da9")
        .class("_occlusion_de6b9d3")
        .test("occluded-module")
        .attr("data-test-module-type", kind)
        .attr("data-type", "module")
}

/// A page of TIDAL's page modules (Explore and the pages it links to),
/// whose modules' headers are TIDAL's `div._headers_` before each module.
fn is_modules_page(page: &Page) -> bool {
    matches!(page.page_id.as_deref(), Some("explore" | "view"))
}

/// TIDAL 2.47.0's header container's top padding above the header box.
const HEADER_PAD_TOP: f32 = 24.0;

fn header_container_class(page_id: Option<&str>) -> Option<&'static str> {
    match page_id {
        Some("album") => Some("_headerContainer_e0cf17f"),
        Some("playlist") => Some("_headerContainer_2aeeef7"),
        _ => None,
    }
}

fn page_data_class(page_id: Option<&str>) -> String {
    match page_id {
        Some("album") => "_dataContainer_66f4f40".into(),
        Some("playlist") => "_dataContainer_9f47346".into(),
        _ => module_class("dataContainer"),
    }
}

/// TIDAL's name of the page in `#main`'s `data-test-page-name`. The
/// collection's pages share one (`my-collection`, next to
/// `data-track--page-id^="mycollection_"`).
fn page_test_name(id: &str) -> Option<&str> {
    if id.starts_with("mycollection_") {
        Some("my-collection")
    } else if matches!(
        id,
        "playlist" | "album" | "artist" | "mix" | "home" | "feed" | "explore" | "studio"
    ) {
        Some(id)
    } else {
        match id {
            "studio_stats" => Some("studio-stats"),
            "your_uploads" => Some("your-uploads"),
            "settings_blocks" => Some("settings-blocks"),
            _ => None,
        }
    }
}

/// The CSS-module class for `name`: `_name_<7 hex>`, the literal hash when a
/// plugin hard-codes one, else a stable hash of the name.
pub fn module_class(name: &str) -> String {
    let mut class = String::new();
    push_module_class(&mut class, name);
    class
}

/// Appends [`module_class`]`(name)` to `out`. A tree has a few hundred of
/// these: the literals are found in a map, not by a walk of the list, and
/// the class is written where it goes.
fn literal_module_class(name: &str) -> Option<&'static str> {
    static LITERALS: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static str>> =
        std::sync::OnceLock::new();
    let literals = LITERALS.get_or_init(|| LITERAL_CLASSES.iter().copied().collect());
    literals.get(name).copied()
}

fn push_module_class(out: &mut String, name: &str) {
    if let Some(literal) = literal_module_class(name) {
        out.push_str(literal);
        return;
    }
    // FNV-1a: stable across builds and platforms.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    use std::fmt::Write as _;
    let _ = write!(out, "_{name}_{:07x}", hash & 0x0fff_ffff);
}

/// The smallest box holding both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).max(b[0] + b[2]),
        (a[1] + a[3]).max(b[1] + b[3]),
    );
    [x0, y0, x1 - x0, y1 - y0]
}

/// A shelf's header as TIDAL 2.46.0's horizontal list has it:
/// `div._headerContainer_5618a8d[data-test=horizontal-list--<MODULE>-header] >
/// h2._headerText_9398ec6` with the title, then `div._buttonContainer_a07db07`
/// with Previous and Next (`button._scrollingButton_6c853a9[title]`) and
/// View all (`a._viewAllButton_4b4f90c[data-test=view-all-link] > span`).
fn shelf_header_nodes(
    out: &mut Vec<HostNode>,
    i: usize,
    wrap: &str,
    module: Option<&str>,
    header: &ShelfHeader,
) {
    if let Some(words) = &header.page_module {
        page_module_header_nodes(out, &ModuleHeaderKeys::shelf(i), wrap, words, header);
        return;
    }
    let key = keys::shelf_header(i);
    let mut node = el(key.clone(), Some(wrap), "div")
        .class("_headerContainer_5618a8d")
        .at(header.rect);
    if let Some(module) = module {
        node = node.test(format!("horizontal-list--{module}-header"));
    }
    out.push(node);
    out.push(
        el(keys::shelf_title(i), Some(&key), "h2")
            .class("_marketText_1lyag_1 _heading20_1lyag_75 _headerText_9398ec6")
            .text(header.title.clone())
            .at(header.title_rect),
    );
    let span = [header.previous, header.next]
        .iter()
        .filter_map(|b| b.and_then(|(r, _)| r))
        .chain(header.view_all.as_ref().and_then(|(_, r)| *r))
        .reduce(union);
    out.push(
        el(keys::shelf_buttons(i), Some(&key), "div")
            .class("_buttonContainer_a07db07")
            .at(span),
    );
    for (button, part, title) in [
        (header.previous, keys::shelf_previous(i), "Previous"),
        (header.next, keys::shelf_next(i), "Next"),
    ] {
        let Some((rect, enabled)) = button else {
            continue;
        };
        let mut node = el(part.clone(), Some(&keys::shelf_buttons(i)), "button")
            .class("tidal-ui__button _scrollingButton_6c853a9")
            .attr("title", title)
            .attr("type", "button")
            .at(rect);
        if !enabled {
            node = node.attr("disabled", "");
        }
        out.push(node);
        // Its 16-point chevron, centred (TIDAL 2.47.0, captured).
        out.push(
            el(format!("{part}:icon"), Some(&part), "svg")
                .class("_icon_77f3f89 _scrollingIcon_9649996")
                .at(rect
                    .map(|[x, y, w, h]| [x + (w - 16.0) / 2.0, y + (h - 16.0) / 2.0, 16.0, 16.0])),
        );
    }
    if let Some((label, rect)) = &header.view_all {
        out.push(
            el(keys::shelf_view_all(i), Some(&keys::shelf_buttons(i)), "a")
                .class("_viewAllButton_4b4f90c")
                .test("view-all-link")
                .at(*rect),
        );
        out.push(
            el(
                keys::shelf_view_all_label(i),
                Some(&keys::shelf_view_all(i)),
                "span",
            )
            .class("_marketText_1lyag_1 _semibold20_1lyag_246 _text20_1lyag_291")
            .text(label.clone())
            .at(*rect),
        );
    }
}

/// The keys of a page module's header's parts: a shelf's
/// (`shelf-header:<index>`, ...) or another module's
/// (`module-header:<index>`, ...).
struct ModuleHeaderKeys {
    header: String,
    row: String,
    stack: String,
    title: String,
    buttons: String,
    previous: String,
    next: String,
    spacer: String,
    view_all: String,
    view_all_label: String,
}

impl ModuleHeaderKeys {
    fn shelf(i: usize) -> Self {
        Self {
            header: keys::shelf_header(i),
            row: keys::shelf_header_row(i),
            stack: keys::shelf_title_stack(i),
            title: keys::shelf_title(i),
            buttons: keys::shelf_buttons(i),
            previous: keys::shelf_previous(i),
            next: keys::shelf_next(i),
            spacer: keys::shelf_view_all_spacer(i),
            view_all: keys::shelf_view_all(i),
            view_all_label: keys::shelf_view_all_label(i),
        }
    }

    fn section(i: usize) -> Self {
        let part = |name: &str| keys::module_header_part(i, name);
        Self {
            header: keys::module_header(i),
            row: part("row"),
            stack: part("title-stack"),
            title: part("title"),
            buttons: part("buttons"),
            previous: part("previous"),
            next: part("next"),
            spacer: part("view-all-spacer"),
            view_all: part("view-all"),
            view_all_label: part("view-all-label"),
        }
    }
}

/// A page module's header as TIDAL has it (2.46.0's album page and 2.47.0's
/// Explore, captured): `div._defaultStyles_a1b9da9._headers_44301eb >
/// div.tidal-ui__h-stack > div.tidal-ui__v-stack >
/// h2.wave-text-subheadline-bold` with the title (a block as wide as its
/// stack), then `div.tidal-ui__h-stack._arrowsContainer_6d3c121` (there,
/// empty, when the module has neither arrows nor View all) holding the
/// app's Previous and Next, where drawn, and `div.tidal-ui__spacer >
/// a._viewAllButton_4b4f90c[data-test=view-all-link] > span`.
fn page_module_header_nodes(
    out: &mut Vec<HostNode>,
    k: &ModuleHeaderKeys,
    parent: &str,
    words: &str,
    header: &ShelfHeader,
) {
    out.push(
        el(k.header.clone(), Some(parent), "div")
            .class("_defaultStyles_a1b9da9 _headers_44301eb")
            .at(header.rect),
    );
    out.push(
        el(k.row.clone(), Some(&k.header), "div")
            .class("tidal-ui__h-stack css-1cjsosq")
            .at(header.rect),
    );
    let arrows = [header.previous, header.next]
        .iter()
        .filter_map(|b| b.and_then(|(r, _)| r))
        .chain(header.view_all.as_ref().and_then(|(_, r)| *r))
        .reduce(union);
    // The title's stack runs from the row's start to the arrows' box.
    let stack = header.rect.map(|[x, y, w, h]| {
        let end = arrows.map_or(x + w, |a| a[0].max(x));
        [x, y, end - x, h]
    });
    out.push(
        el(k.stack.clone(), Some(&k.row), "div")
            .class("tidal-ui__v-stack css-1716k3v")
            .at(stack),
    );
    out.push(
        el(k.title.clone(), Some(&k.stack), "h2")
            .class("wave-text-subheadline-bold")
            .attr("data-wave-color", "textDefault")
            .attr("style", "font-weight: 600;")
            .text(words)
            .at(stack),
    );
    out.push(
        el(k.buttons.clone(), Some(&k.row), "div")
            .class("tidal-ui__h-stack css-6p5vpy _arrowsContainer_6d3c121")
            .at(arrows),
    );
    for (button, part, title) in [
        (header.previous, &k.previous, "Previous"),
        (header.next, &k.next, "Next"),
    ] {
        let Some((rect, enabled)) = button else {
            continue;
        };
        let mut node = el(part.clone(), Some(&k.buttons), "button")
            .class("tidal-ui__button _scrollingButton_6c853a9")
            .attr("title", title)
            .attr("type", "button")
            .at(rect);
        if !enabled {
            node = node.attr("disabled", "");
        }
        out.push(node);
        out.push(
            el(format!("{part}:icon"), Some(part), "svg")
                .class("_icon_77f3f89 _scrollingIcon_9649996")
                .at(rect
                    .map(|[x, y, w, h]| [x + (w - 16.0) / 2.0, y + (h - 16.0) / 2.0, 16.0, 16.0])),
        );
    }
    let Some((label, rect)) = &header.view_all else {
        return;
    };
    out.push(
        el(k.spacer.clone(), Some(&k.buttons), "div")
            .class("tidal-ui__spacer css-1athhm5")
            .at(*rect),
    );
    out.push(
        el(k.view_all.clone(), Some(&k.spacer), "a")
            .class("_viewAllButton_4b4f90c")
            .test("view-all-link")
            .at(*rect),
    );
    out.push(
        el(k.view_all_label.clone(), Some(&k.view_all), "span")
            .class("_marketText_1lyag_1 _semibold20_1lyag_246 _text20_1lyag_291")
            .text(label.clone())
            .at(*rect),
    );
}

/// The controls over a card's cover as TIDAL 2.46.0 has them (they show
/// under the pointer). A shelf card's (`div._overlay_91ba65b` after the
/// picture): its play button, `button._noPadding_9cb3eea._iconButton_4b3ed40`
/// titled Play, named for its item (`play-button-<id>` for an album or an
/// artist, `playlist-play-button-<uuid>`, `mix-card-<id>-play-button`), and,
/// but for an artist, `button[data-test=favorite-button-<id>]._button_c372e89`
/// saying whether the item is in the collection. A collection cell's
/// (`div.fx-hover-controls._fxHoverControls_cb86dc6`): `play-button`,
/// `context-menu-button` (Show options) and `favorite-button`, its item
/// being in the collection.
/// What a card's play button holds in TIDAL 2.47.0 (captured on Home and
/// My Collection): `div.tidal-ui__geometry._geometry_ade1caf > div > div >
/// div._fx_e9c441f > svg._icon_77f3f89`, the boxes the button's and the
/// 14-point glyph centred in them. The `css-` names are a 36- or 40-point
/// button's.
fn play_glyph(out: &mut Vec<HostNode>, button: &str, at: Option<Rect>) {
    let (geometry, frame) = match at.map(|r| r[2].round() as i32) {
        Some(40) => ("css-691jpp", "css-9r2xyy"),
        _ => ("css-1x5i68c", "css-bvq98r"),
    };
    let part = |name: &str| format!("{button}:{name}");
    for (key, parent, class) in [
        (part("geometry"), button.to_string(), geometry),
        (part("frame"), part("geometry"), frame),
        (part("layer"), part("frame"), "css-gbkia9"),
        (part("fx"), part("layer"), "css-75d7zy _fx_e9c441f"),
    ] {
        let mut node = el(key, Some(&parent), "div");
        if class == geometry {
            node = node
                .class("tidal-ui__geometry")
                .class(class)
                .class("_geometry_ade1caf");
        } else {
            node = node.class(class);
        }
        out.push(node.at(at));
    }
    out.push(
        el(part("icon"), Some(&part("fx")), "svg")
            .class("_icon_77f3f89")
            .at(at.map(|[x, y, w, h]| [x + (w - 14.0) / 2.0, y + (h - 14.0) / 2.0, 14.0, 14.0])),
    );
}

fn card_buttons(out: &mut Vec<HostNode>, i: usize, card: &GridCard, collection: bool, cover: Rect) {
    let overlay = keys::card_overlay(i);
    let play = |test: String, parent: &str| {
        el(keys::card_play(i), Some(parent), "button")
            .class("_noPadding_9cb3eea _iconButton_4b3ed40")
            .test(test)
            .attr("aria-label", "Play")
            .attr("title", "Play")
            .attr("type", "button")
            .at(card.play)
    };
    if collection && card.shelf.is_none() {
        if card.artist {
            return;
        }
        out.push(
            el(overlay.clone(), Some(&keys::card_cover(i)), "div")
                .class("fx-hover-controls _fxHoverControls_cb86dc6")
                .at(Some(cover)),
        );
        // TIDAL 2.47.0's stacks round them (captured): `fx-hover-controls >
        // h-stack._hstackContainer_ > spacer._fullWidth_ > h-stack > play,
        // h-stack > (menu, spacer, favourite)`, wrappers that paint nothing.
        let part = |name: &str| format!("{overlay}:{name}");
        for (key, parent, class) in [
            (
                part("stack"),
                overlay.clone(),
                "tidal-ui__h-stack css-v2ddo2 _hstackContainer_eeb2adf",
            ),
            (
                part("spacer"),
                part("stack"),
                "tidal-ui__spacer css-1jmlup9 _fullWidth_8cc26cb",
            ),
            (part("row"), part("spacer"), "tidal-ui__h-stack css-v2ddo2"),
        ] {
            out.push(el(key, Some(&parent), "div").class(class));
        }
        out.push(play("play-button".into(), &part("row")).attr("data-type", "button__play"));
        play_glyph(out, &keys::card_play(i), card.play);
        out.push(el(part("end"), Some(&part("row")), "div").class("tidal-ui__h-stack css-6p5vpy"));
        out.push(
            el(keys::card_menu(i), Some(&part("end")), "button")
                .class("tidal-ui__button css-bzw2lh")
                .test("context-menu-button")
                .attr("aria-label", "Show options")
                .attr("title", "Show options")
                .attr("type", "button")
                .attr("data-type", "contextmenu-open"),
        );
        out.push(
            el(part("menu-icon"), Some(&keys::card_menu(i)), "svg")
                .class("_icon_77f3f89 _icon_028d232"),
        );
        out.push(el(part("gap"), Some(&part("end")), "div").class("tidal-ui__spacer css-1athhm5"));
        out.push(
            el(keys::card_favorite(i), Some(&part("end")), "button")
                .class("tidal-ui__button css-bzw2lh _button_98ab3d0")
                .test("favorite-button")
                .attr("aria-label", "Remove from My Collection")
                .attr("title", "Remove from My Collection")
                .attr("type", "button")
                .attr("aria-checked", "true")
                .attr("role", "switch"),
        );
        out.push(
            el(part("favorite-icon"), Some(&keys::card_favorite(i)), "svg")
                .class("_icon_77f3f89 _icon_dc74fc7"),
        );
        return;
    }
    let Some(item) = card.item.as_ref().filter(|_| card.shelf.is_some()) else {
        return;
    };
    let (test, favorite) = match item.kind {
        CardKind::Album => (format!("play-button-{}", item.id), true),
        CardKind::Artist => (format!("play-button-{}", item.id), false),
        CardKind::Playlist => (format!("playlist-play-button-{}", item.id), true),
        CardKind::Mix => (format!("mix-card-{}-play-button", item.id), true),
        CardKind::Video => (format!("video-play-button-{}", item.id), true),
        CardKind::Track => return,
    };
    out.push(
        el(overlay.clone(), Some(&keys::card_cover(i)), "div")
            .class("_overlay_91ba65b")
            .at(Some(cover)),
    );
    // TIDAL 2.47.0 (captured): the play button in its box, centred over an
    // artist's picture (the box the picture's), at the foot of another
    // cover (the box the button's); the favourite button in its own.
    let play_box = keys::card_play_box(i);
    out.push(
        el(play_box.clone(), Some(&overlay), "div")
            .class("_playButtonContainer_5ab95ff")
            .class(if card.artist {
                "_playButtonCentered_0941dc7"
            } else {
                "_playButtonBottomLeft_96b9bbf"
            })
            .at(if card.artist { Some(cover) } else { card.play }),
    );
    out.push(play(test, &play_box).attr("data-type", "button__play"));
    play_glyph(out, &keys::card_play(i), card.play);
    if favorite {
        let favorite_box = keys::card_favorite_box(i);
        out.push(
            el(favorite_box.clone(), Some(&overlay), "div")
                .class("_favoriteButtonContainer_9320e1a"),
        );
        out.push(
            el(keys::card_favorite(i), Some(&favorite_box), "button")
                .class("_button_c372e89")
                .test(format!("favorite-button-{}", item.id))
                .attr(
                    "aria-label",
                    if item.saved == Some(true) {
                        "Remove from My Collection"
                    } else {
                        "Add to My Collection"
                    },
                )
                .attr("type", "button"),
        );
    }
}

/// A collection cell's words as TIDAL 2.46.0 has them (captured): the
/// title link (`a[data-test=grid-item-detail-text-title-link]._header_c7b694c
/// ._link_6a45a19 > div._titleContainer_7908df3 > span._title_e58df15` with
/// the title), the description (`span._descriptionText_f6de630 > span`, then
/// for each artist `span.artist-link > a[data-test=grid-item-detail-text-
/// title-artist]`, or a `span` with a playlist's creator or a mix's line) and
/// the meta line (`div._metaContainer_3980a6e.meta > span.meta-title`, an
/// album's year `[data-test=meta-release-date]`). The words are where
/// [`card_word_nodes`] keeps them, so plugins' words reach the cell the same
/// way.
fn cell_word_nodes(out: &mut Vec<HostNode>, i: usize, card: &GridCard, words: &CardWords) {
    let item = card.item.as_ref();
    let href = item.and_then(|item| Some(format!("/{}/{}", item.kind.word()?, item.id)));
    // The link and its box are the cell's width on the title's 20-point
    // line, the span the words (TIDAL 2.47.0, measured).
    let line = match (card.cover, words.title_rect) {
        (Some(c), Some(t)) => Some([c[0], t[1] + t[3] / 2.0 - 10.0, c[2], 20.0]),
        _ => words.title_rect,
    };
    let mut link = el(keys::card_title(i), Some(&keys::card(i)), "a")
        .class("_header_c7b694c _link_6a45a19")
        .test("grid-item-detail-text-title-link")
        .attr("aria-label", words.title.clone())
        .attr("title", words.title.clone())
        .at(line);
    if let Some(href) = href {
        link = link.attr("href", href);
    }
    out.push(link);
    out.push(
        el(keys::card_title_text(i), Some(&keys::card_title(i)), "div")
            .class("_titleContainer_7908df3")
            .at(line),
    );
    out.push(
        el(
            keys::card_title_link(i),
            Some(&keys::card_title_text(i)),
            "span",
        )
        .class("wave-text-description-demi _title_e58df15")
        .attr("data-wave-color", "textDefault")
        .attr("data-wave-number-of-lines", "1")
        .text(words.title.clone())
        .at(words.title_rect),
    );
    // TIDAL's E after the title (captured, 2.47.0): `i._badge_57d1ccb.
    // _badge_4b2a5b6._explicitBadge_b93510b[data-test=explicit-badge] > svg`.
    if let Some(badge) = card.explicit {
        let key = format!("{}:explicit", keys::card_title_text(i));
        out.push(
            el(key.clone(), Some(&keys::card_title_text(i)), "i")
                .class("_badge_57d1ccb _badge_4b2a5b6 _explicitBadge_b93510b")
                .test("explicit-badge")
                .attr("title", "Explicit")
                .at(Some(badge)),
        );
        out.push(el(format!("{key}-icon"), Some(&key), "svg").at(Some(badge)));
    }
    if !words.subtitle.is_empty() {
        let subtitle = keys::card_subtitle(i);
        out.push(
            el(subtitle.clone(), Some(&keys::card(i)), "span")
                .class("wave-text-description-demi _descriptionText_f6de630")
                .attr("data-wave-color", "textSecondary")
                .attr("data-wave-number-of-lines", "1")
                .at(words.subtitle_rect),
        );
        let inner = keys::card_subtitle_inner(i);
        out.push(el(inner.clone(), Some(&subtitle), "span").at(words.subtitle_rect));
        match item {
            Some(item) if !item.artists.is_empty() => {
                for (n, (id, name)) in item.artists.iter().enumerate() {
                    let wrap = keys::card_subtitle_link(i, n);
                    out.push(
                        el(wrap.clone(), Some(&inner), "span")
                            .class("artist-link")
                            .at(words.subtitle_rect),
                    );
                    out.push(
                        el(keys::card_subtitle_part(i, n), Some(&wrap), "a")
                            .class("_item_39605ae _link_6a45a19")
                            .test("grid-item-detail-text-title-artist")
                            .attr("aria-label", name.clone())
                            .attr("href", format!("/artist/{id}"))
                            .attr("title", name.clone())
                            .text(name.clone())
                            .at(words.subtitle_rect),
                    );
                }
            }
            _ => out.push(
                el(keys::card_subtitle_part(i, 0), Some(&inner), "span")
                    .text(words.subtitle.clone())
                    .at(words.subtitle_rect),
            ),
        }
    }
    if !words.meta.is_empty() {
        out.push(
            el(keys::card_meta(i), Some(&keys::card(i)), "div")
                .class("_metaContainer_3980a6e meta")
                .at(words.meta_rect),
        );
        let mut meta = el(keys::card_meta_text(i), Some(&keys::card_meta(i)), "span")
            .class("wave-text-capital-demi meta-title")
            .attr("data-wave-color", "textSecondary")
            .text(words.meta.clone())
            .at(words.meta_rect);
        if item.is_some_and(|item| item.kind == CardKind::Album) {
            meta = meta.test("meta-release-date");
        }
        out.push(meta);
    }
}

/// A card's words as TIDAL 2.46.0's card has them:
/// `div._contentContainer_6f8427a > div._title_3b8740e > span._titleText_9e9bb51
/// > a._titleLink_3c0fcd3` with the title, then `div._subtitle_8f7e568` with
/// a link for each artist (`a[data-test=grid-item-detail-text-title-artist]`),
/// a playlist's creator (`span[data-test=playlist-creator-text]`) or a mix's
/// line (`span`).
fn card_word_nodes(out: &mut Vec<HostNode>, i: usize, card: &GridCard, words: &CardWords) {
    let content = keys::card_content(i);
    let span = match (words.title_rect, words.subtitle_rect) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    };
    // TIDAL's words' box and title line are as wide as the card (192 on
    // a shelf at 1600 by 900), the words in them as wide as they are.
    let card_wide = |r: Option<Rect>| match (r, card.rect) {
        (Some([_, y, _, h]), Some([x, _, w, _])) => Some([x, y, w, h]),
        (r, _) => r,
    };
    out.push(
        el(content.clone(), Some(&keys::card(i)), "div")
            .class("_contentContainer_6f8427a")
            .at(card_wide(span)),
    );
    out.push(
        el(keys::card_title(i), Some(&content), "div")
            .class("_title_3b8740e")
            .at(card_wide(words.title_rect)),
    );
    out.push(
        el(keys::card_title_text(i), Some(&keys::card_title(i)), "span")
            .class("_marketText_1lyag_1 _medium20_1lyag_192 _titleText_9e9bb51")
            .attr("data-title-lines", "1")
            .at(words.title_rect),
    );
    let mut link = el(
        keys::card_title_link(i),
        Some(&keys::card_title_text(i)),
        "a",
    )
    .class("_titleLink_3c0fcd3")
    .text(words.title.clone())
    .at(words.title_rect);
    if let Some(item) = &card.item
        && let Some(word) = item.kind.word()
    {
        link = link.attr("href", format!("/{word}/{}", item.id));
    }
    out.push(link);
    if let Some(badge) = card.explicit {
        let key = format!("{}:explicit", keys::card_title_text(i));
        out.push(
            el(key.clone(), Some(&keys::card_title(i)), "i")
                .class("_badge_57d1ccb _badge_4b2a5b6 _explicitBadge_b93510b")
                .test("explicit-badge")
                .attr("title", "Explicit")
                .at(Some(badge)),
        );
        out.push(el(format!("{key}-icon"), Some(&key), "svg").at(Some(badge)));
    }
    if words.subtitle.is_empty() {
        return;
    }
    let subtitle = keys::card_subtitle(i);
    out.push(
        el(subtitle.clone(), Some(&content), "div")
            .class("_marketText_1lyag_1 _paragraph20_1lyag_138 _text20_1lyag_291 _subtitle_8f7e568")
            .at(words.subtitle_rect),
    );
    match card.item.as_ref() {
        Some(item) if !item.artists.is_empty() => {
            for (n, (id, name)) in item.artists.iter().enumerate() {
                out.push(
                    el(keys::card_subtitle_part(i, n), Some(&subtitle), "a")
                        .class("_item_39605ae _link_6a45a19")
                        .test("grid-item-detail-text-title-artist")
                        .attr("href", format!("/artist/{id}"))
                        .attr("title", name.clone())
                        .text(name.clone())
                        .at(words.subtitle_rect),
                );
            }
        }
        Some(item) if item.kind == CardKind::Playlist => out.push(
            el(keys::card_subtitle_part(i, 0), Some(&subtitle), "span")
                .test("playlist-creator-text")
                .text(words.subtitle.clone())
                .at(words.subtitle_rect),
        ),
        _ => out.push(
            el(keys::card_subtitle_part(i, 0), Some(&subtitle), "span")
                .text(words.subtitle.clone())
                .at(words.subtitle_rect),
        ),
    }
}

/// A new host node.
pub fn el(key: impl Into<String>, parent: Option<&str>, tag: &'static str) -> HostNode {
    HostNode {
        key: key.into(),
        parent: parent.map(str::to_string),
        tag: tag.into(),
        ..HostNode::default()
    }
}

/// Builder methods on [`HostNode`].
pub trait NodeBuild: Sized {
    fn attr(self, name: &'static str, value: impl Into<std::borrow::Cow<'static, str>>) -> Self;
    /// Append CSS-module classes (`_name_<hash>`), in order.
    fn modules(self, names: &[&str]) -> Self;
    /// Append plain classes (`nowPlayingVisible`, `mainContent`).
    fn class(self, class: impl Into<std::borrow::Cow<'static, str>>) -> Self;
    fn text(self, text: impl Into<String>) -> Self;
    fn at(self, rect: Option<Rect>) -> Self;
    fn value(self, value: impl Into<String>) -> Self;
    /// See [`HostNode::stand_in`].
    fn stand_in(self) -> Self;
    fn test(self, value: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        self.attr("data-test", value)
    }
    fn id(self, value: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        self.attr("id", value)
    }
}

impl NodeBuild for HostNode {
    fn attr(
        mut self,
        name: &'static str,
        value: impl Into<std::borrow::Cow<'static, str>>,
    ) -> Self {
        let value = value.into();
        match self.attrs.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value,
            None => self.attrs.push((name.into(), value)),
        }
        self
    }

    fn modules(mut self, names: &[&str]) -> Self {
        if names.is_empty() {
            return self;
        }
        let existing = self.attrs.iter().position(|(n, _)| n == "class");
        if existing.is_none()
            && names.len() == 1
            && let Some(lit) = literal_module_class(names[0])
        {
            self.attrs.push((
                std::borrow::Cow::Borrowed("class"),
                std::borrow::Cow::Borrowed(lit),
            ));
            return self;
        }
        let at = match existing {
            Some(at) => at,
            None => {
                self.attrs.push((
                    std::borrow::Cow::Borrowed("class"),
                    std::borrow::Cow::Owned(String::new()),
                ));
                self.attrs.len() - 1
            }
        };
        let class = self.attrs[at].1.to_mut();
        for name in names {
            if !class.is_empty() {
                class.push(' ');
            }
            push_module_class(class, name);
        }
        self
    }

    fn class(mut self, class: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        let class = class.into();
        match self.attrs.iter_mut().find(|(n, _)| n == "class") {
            Some(slot) if !slot.1.is_empty() => {
                let s = slot.1.to_mut();
                s.push(' ');
                s.push_str(&class);
            }
            Some(slot) => slot.1 = class,
            None => self
                .attrs
                .push((std::borrow::Cow::Borrowed("class"), class)),
        }
        self
    }

    fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    fn at(mut self, rect: Option<Rect>) -> Self {
        self.rect = rect;
        self
    }

    fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    fn stand_in(mut self) -> Self {
        self.stand_in = true;
        self
    }
}

/// An attribute of a node, for tests and lookups.
pub fn attr<'a>(node: &'a HostNode, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_ref())
}

/// `m:ss` (or `h:mm:ss`), as TIDAL shows times.
pub fn format_time(secs: f32) -> String {
    let total = secs.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// An id and a display name (artist, album).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub id: String,
    pub name: String,
}

/// A row the open play queue drew.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueRow {
    /// `history:<i>`, `current` or `next:<i>` ([`keys::queue_item`]).
    pub id: String,
    /// TIDAL's `data-test-priority`: `priority_history`, `priority_keep`
    /// (a song the user queued) or `priority_none`.
    pub priority: &'static str,
    /// The playing song's row.
    pub now_playing: bool,
    pub track_id: String,
    pub title: String,
    pub artists: Vec<Link>,
    pub cover_url: Option<String>,
    /// TIDAL's cross for a song still to come, else its "..." menu.
    pub removable: bool,
    pub rect: Option<Rect>,
    pub cover_rect: Option<Rect>,
    pub title_rect: Option<Rect>,
    /// The title's words in its line.
    pub title_words: Option<Rect>,
    pub artist_rect: Option<Rect>,
    /// Each artist's name as drawn (none past the ones that fit).
    pub artist_links: Vec<Option<Rect>>,
    pub action_rect: Option<Rect>,
    /// The heading drawn just above this row: History above the first
    /// song played, "Playing from" above the playing song, "Next up from"
    /// above the first song still to come.
    pub heading: Option<QueueHeading>,
}

/// A heading of the open queue's list, as drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueHeading {
    /// History, which TIDAL 2.47.0 keeps in `div._stickyHeader_0f9c6bc >
    /// p` above the scroll box; the others are group titles in the list.
    pub sticky: bool,
    /// The heading's line, as wide as the list.
    pub rect: Option<Rect>,
    /// Its words (with the context's link after them).
    pub words: Option<Rect>,
    /// The `"Playing from: "` prefix before [`Self::link`].
    pub prefix: Option<Rect>,
    pub label: String,
    /// The context's name and its link's box.
    pub link: Option<(String, Option<Rect>)>,
    /// Clear's box, when it is shown.
    pub clear: Option<Rect>,
}

/// The app frame around pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shell {
    /// The whole window.
    pub rect: Option<Rect>,
    /// The top window bar (`[class^=_bar]`).
    pub bar: Option<Rect>,
    /// The app's name in it (`._title_a453dad`).
    pub bar_title: Option<Rect>,
    /// The bar's menu button and its icon, where the app draws them.
    pub bar_menu: Option<[Rect; 2]>,
    /// The bar's minimize, maximize and close buttons, each with its
    /// icon, where the app draws its own.
    pub bar_buttons: [Option<[Rect; 2]>; 3],
    /// Sidebar + page row.
    pub main: Option<Rect>,
    /// The page header (`[data-test=main-layout-header]`).
    pub header: Option<Rect>,
    pub nav_arrows: Option<Rect>,
    /// Back and forward have nowhere to go (`button[disabled]`).
    pub nav_disabled: [bool; 2],
    pub search: Option<Rect>,
    pub search_text: String,
    /// The open search suggestions popover (`div[data-test=query-suggestions]`).
    pub search_popover: Option<Rect>,
    /// The account button, with its picture inside.
    pub profile: Option<Rect>,
    /// The account picture's address, the `img`'s `src`.
    pub profile_src: Option<String>,
    /// TIDAL 2.49.0 replaces the top-right avatar button with a settings gear
    /// (`button[data-test=header-settings-menu-button]._settingsMenuButton_eeb5de2`).
    pub settings_menu_button: bool,
    /// Window fullscreen (`#wimp > div.is-fullscreen`).
    pub fullscreen: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarItem {
    /// `data-test` (`sidebar-music`, `sidebar-collection-tracks`, ...).
    pub test: String,
    pub label: String,
    pub href: Option<String>,
    pub selected: bool,
    pub rect: Option<Rect>,
}

/// A page of the Collection submenu (TIDAL's
/// `a[data-test=sidebar-collection-albums]._submenuItem_3d0e609`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubmenuItem {
    /// `data-test` (`sidebar-collection-albums`, ...).
    pub test: String,
    pub label: String,
    pub href: String,
    /// The page shown (`_active_c099c70`).
    pub active: bool,
    /// Where the open submenu drew it; `None` while it is closed.
    pub rect: Option<Rect>,
}

/// The collection's pages in the sidebar (TIDAL's "Show collection in
/// sidebar", `pinCollectionToSidebar`): a heading and a navigation row for
/// each page, where TIDAL has no Collection submenu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollectionSection {
    /// The heading's words ("Collection").
    pub title: String,
    /// The heading's box.
    pub heading: Option<Rect>,
    /// The pages (`data-test` `sidebar-collection-albums`, ...).
    pub rows: Vec<SidebarItem>,
}

/// The Feed row's counter (TIDAL's `span[data-test=feed-counter]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedCounter {
    /// The number it shows.
    pub text: String,
    /// Its pill, `None` while it is not drawn.
    pub rect: Option<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sidebar {
    pub rect: Option<Rect>,
    /// The sidebar's width in its slot, 0 when unknown. The wrapper's
    /// inline `style="width: 240px;"` (which themes match) is TIDAL's own
    /// fixed width, not this one, which the user can drag; the real width is
    /// `--sidebarWidth` on the container row.
    pub width: f32,
    /// Narrowed to the icon rail.
    pub collapsed: bool,
    pub items: Vec<SidebarItem>,
    /// The art of the library rows (`._thumbnail_f82abfa > img`), in
    /// drawing order.
    pub thumbs: Vec<Option<Rect>>,
    /// The library rows themselves (`._contentItem_`, `_selected_` for the
    /// open page), in drawing order.
    pub rows: Vec<(Option<Rect>, bool)>,
    /// Each library row's name and second line, by row (the texts of its
    /// `_title_` and `_subtitle_` spans, which plugins read and rewrite).
    pub row_words: Vec<(String, String)>,
    /// Each library row's name and second line boxes, by row, as TIDAL lays
    /// out its `_textContent_` column beside the art: the name's line above
    /// the second line's. `None` for a row whose words were not drawn (the
    /// row's own box stands in).
    pub row_text: Vec<Option<(Rect, Rect)>>,
    /// The library row whose playlist is playing: its name carries the
    /// playing song's quality class, whose TIDAL rule makes it teal.
    pub playing: Option<usize>,
    /// The "All playlists" heading's box.
    pub heading: Option<Rect>,
    /// Its create and sort buttons' boxes (their 16-point icons), as drawn.
    pub heading_buttons: [Option<Rect>; 2],
    /// The heading's own box round its words and buttons (TIDAL's
    /// `_sectionHeader_`, 54 high), where it is laid out.
    pub heading_box: Option<Rect>,
    /// The header's mark and collapse arrow, as drawn.
    pub header: [Option<Rect>; 2],
    /// The Feed row's counter while some activity is unseen.
    pub feed_counter: Option<FeedCounter>,
    /// The Collection submenu's pages, there whether it is open or not.
    pub submenu: Vec<SubmenuItem>,
    /// The submenu's box while it is open.
    pub submenu_rect: Option<Rect>,
    /// With the collection in the sidebar: its section of rows, and no
    /// submenu.
    pub collection: Option<CollectionSection>,
}

/// The page shown in `main`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub rect: Option<Rect>,
    /// `data-track--page-id` (`mycollection_tracks`, `album`, ...).
    pub page_id: Option<String>,
    /// `data-test` of the page root (`my-tracks-page`).
    pub test: Option<String>,
    /// The `h1`.
    pub title: Option<String>,
    pub title_rect: Option<Rect>,
    /// Album/playlist header (`div._dataContainer_`).
    pub data: Option<Rect>,
    /// Its details box (`div._detailContainer_`) round the title, byline
    /// and meta lines, where a theme gives it a box of its own; else the
    /// title's.
    pub detail: Option<Rect>,
    /// The compact header pinned at the top once the big one has scrolled
    /// away (`div.content-header > div._smallHeader_._showHeader_`), while
    /// it shows.
    pub small_header: Option<Rect>,
    /// The pinned header's cover, while the header shows.
    pub small_header_cover: Option<Rect>,
    /// The header's meta line (`_metaLine_`) with its release date.
    pub meta: Option<MetaLine>,
    /// The page's filter field (`input[data-test=playlist-filter-input]`).
    pub filter: Option<FilterInput>,
    /// The page's track list as one panel, behind its rows.
    pub list_panel: Option<Rect>,
    /// The header's Play pill (album, playlist, mix, radio, artist).
    pub play: Option<HeaderButton>,
    /// The header's Shuffle pill.
    pub shuffle: Option<HeaderButton>,
    /// The header's captioned buttons (Add, Credits, Share, More, ...), as
    /// drawn; a hidden one keeps its place with no box.
    pub actions: Vec<HeaderAction>,
    /// The visible cards (albums, playlists, mixes, artists) of shelves
    /// and grids, in drawing order.
    pub cards: Vec<GridCard>,
    /// A collection page's grid of cards, all its rows
    /// (`section._grid_97562f5[data-test=grid]`).
    pub grid: Option<Rect>,
    /// The home page (TIDAL's `div._feed_412931c`).
    pub feed: bool,
    /// The album, playlist or mix header's art.
    pub hero: Option<Rect>,
    /// The header is a track or artist radio's (TIDAL's `_coverArt_88c4d74`
    /// and `_coverArt_68a3984` art, not an album's `_coverArt_79d862c`).
    pub hero_radio: bool,
    /// The header byline's picture and its address.
    pub byline_picture: Option<(Rect, Option<String>)>,
    /// The byline's names after the picture, as drawn: words, box, and
    /// whether the name is a link.
    pub byline_names: Vec<(String, Option<Rect>, bool)>,
    /// A profile page's round picture.
    pub profile_picture: Option<Rect>,
    /// The home page's shortcut tiles, in drawing order.
    pub tiles: Vec<Tile>,
    /// The visible shelves' rows of cards, in drawing order.
    pub shelves: Vec<Option<Rect>>,
    /// TIDAL's module id of each shelf (`YOUR_FAVORITE_ARTISTS`), empty
    /// when the shelf has none; the row's `data-test` names it.
    pub shelf_modules: Vec<String>,
    /// The module id of the shelf about to be drawn.
    pub next_shelf_module: Option<String>,
    /// Each shelf's header (its title, buttons and View all), when drawn.
    pub shelf_headers: Vec<Option<ShelfHeader>>,
    /// The header of the shelf about to be registered.
    pub next_shelf_header: Option<ShelfHeader>,
    /// TIDAL's own title of the page module the shelf about to be drawn
    /// is ([`ShelfHeader::page_module`]).
    pub next_shelf_page_module: Option<String>,
    /// What the card about to be drawn shows (its kind and id, its
    /// artists), when its page says so.
    pub next_card: Option<CardItem>,
    /// The grid cell of the My Collection card about to be drawn.
    pub next_cell: Option<Rect>,
    /// The shelf being drawn (its cards take it as their parent).
    pub open_shelf: Option<usize>,
    /// The artist page's header (`div._artistHeader_`): the portrait's box.
    pub artist_header: Option<Rect>,
    /// The artist's name in that header, as drawn.
    pub artist_name: Option<Rect>,
    /// The fan count's line and the biography under the artist's name.
    pub artist_meta: Option<ArtistMeta>,
    /// The heading of a section that is not a shelf (Top Tracks).
    pub section_heading: Option<SectionHeading>,
    /// The search filters, as drawn.
    pub search_pills: Vec<SearchPill>,
    /// An artist's pinned header.
    pub pinned_artist: Option<PinnedArtist>,
    /// The search page's top results, the rows on screen.
    pub search_hits: Vec<SearchHit>,
    /// Explore's icon links (`PAGE_LINKS`): each link's box, its words'
    /// and its title (TIDAL's `data-test=page-link-<title>`).
    pub page_links: Vec<(Option<Rect>, Option<Rect>, String)>,
    /// The header's meta lines before the release date's ([`MetaCount`]).
    pub meta_counts: Vec<MetaCount>,
    /// The headers of the page's modules that are not shelves (Explore's
    /// Genres over its pills, a song table's title), in drawing order.
    pub section_headers: Vec<ShelfHeader>,
    /// Explore's rows of pills (genres, moods, decades): each row's box.
    pub cloud_rows: Vec<Option<Rect>>,
    /// The pills of those rows: the row each sits in and its box.
    pub cloud_pills: Vec<(usize, Option<Rect>)>,
    /// Home's vibe tabs, as drawn.
    pub vibe_tabs: Vec<VibeTab>,
    /// The settings page, as drawn.
    pub settings: Option<SettingsPage>,
    /// The Featured promotions on screen, in drawing order.
    pub promos: Vec<PromoCard>,
    /// An album's credits page's tabs and cards, as drawn.
    pub credits: Option<CreditsPage>,
    /// An artist page's modules box (`div._moduleContainer_c7ad3d9`), as drawn.
    pub artist_modules_rect: Option<Rect>,
    /// TIDAL 2.49.0 profile poster image (`img[data-test=profile-poster]`).
    pub profile_poster: Option<Rect>,
    /// TIDAL 2.49.0 profile section tabs (`div[data-test=profile-sections]`),
    /// each `(id, label, selected, rect)`.
    pub profile_sections: Vec<(String, String, bool, Option<Rect>)>,
    /// TIDAL 2.49.0 Studio page, as drawn.
    pub studio: Option<StudioPage>,
    /// TIDAL 2.49.0 Studio Insights / Stats page, as drawn.
    pub studio_stats: Option<StudioStatsPage>,
    /// TIDAL 2.49.0 Edit Profile & colors editor, when open.
    pub profile_editor: Option<ProfileEditor>,
    /// TIDAL 2.49.0 Your Uploads browser and folder grid, as drawn.
    pub uploads: Option<UploadsPage>,
    /// TIDAL 2.49.0 Settings Blocked Content page, as drawn.
    pub blocked: Option<BlockedPage>,
}

/// TIDAL 2.49.0 Studio landing page (`section[data-test=studio-page]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StudioPage {
    pub rect: Option<Rect>,
    pub title: Option<(String, Option<Rect>)>,
    pub theme_rect: Option<Rect>,
    pub avatar: Option<(Option<String>, Option<Rect>)>,
    pub view_profile: Option<(String, Option<Rect>)>,
    pub uploads_tile: Option<Rect>,
    pub stats_card: Option<Rect>,
}

/// TIDAL 2.49.0 Studio Insights / Stats page (`section[data-test=studio-stats-page]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StudioStatsPage {
    pub rect: Option<Rect>,
    pub title: Option<(String, Option<Rect>)>,
    pub range_label: Option<(String, Option<Rect>)>,
    pub streams_rect: Option<Rect>,
    pub streams_chart_rect: Option<Rect>,
}

/// TIDAL 2.49.0 Edit Profile section and theme color editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileEditor {
    pub rect: Option<Rect>,
    pub edit_colors_button: Option<Rect>,
    pub colors_editor: Option<Rect>,
    pub save_colors_button: Option<Rect>,
}

/// A folder card on TIDAL 2.49.0's Your Uploads grid (`div[data-test=folder-card]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderCard {
    pub rect: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    pub subtitle: Option<(String, Option<Rect>)>,
}

/// TIDAL 2.49.0 Your Uploads page (`div[data-test=your-uploads-page]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UploadsPage {
    pub rect: Option<Rect>,
    pub browser_rect: Option<Rect>,
    pub grid_rect: Option<Rect>,
    pub folders: Vec<FolderCard>,
}

/// TIDAL 2.49.0 Settings Blocked Content page (`/settings/blocks/{tracks|videos|artists}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockedPage {
    pub rect: Option<Rect>,
    pub title: Option<(String, Option<Rect>)>,
    pub tab_row: Option<Rect>,
    /// Active tab name: `"tracks"`, `"videos"`, or `"artists"`.
    pub active_tab: &'static str,
    pub tab_rects: [Option<Rect>; 3],
}

/// An album's credits page below its header, which the tree marks up as
/// TIDAL 2.47.0's (captured): `div._defaultStyles_a1b9da9 >
/// div._tabs_4428a34 > div.react-tabs`, its `ul[role=tablist]` of
/// `li[role=tab][data-test=album-info-tab-*]` and a `div[role=tabpanel]`
/// for each tab, the open Credits one holding
/// `div[data-test=album-info-track-credits]` with a card per song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditsPage {
    /// The tabs' row.
    pub tabs: Option<Rect>,
    /// Credits and Info: the words, the tab's box and whether it is open.
    pub tab: [(String, Option<Rect>, bool); 2],
    /// The open Credits tab's grid of cards.
    pub grid: Option<Rect>,
    /// The cards on screen, in drawing order.
    pub cards: Vec<CreditsCard>,
}

/// A song's card on the credits tab: TIDAL's `div[data-test=
/// album-info-item]` with its band (number, title, artists, menu) and a
/// cell per role.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditsCard {
    /// The song's index in the credits.
    pub index: usize,
    pub rect: Option<Rect>,
    /// The band over the cells.
    pub band: Option<Rect>,
    pub number: (String, Option<Rect>),
    /// The title's line and the title's words.
    pub title_line: Option<Rect>,
    pub title: (String, Option<Rect>),
    /// The artists' line, with their names.
    pub artists: (String, Option<Rect>),
    /// The "..." button.
    pub menu: Option<Rect>,
    /// The cells' block under the band.
    pub body: Option<Rect>,
    pub cells: Vec<CreditsCell>,
}

/// A role on a [`CreditsCard`]: its label, its people's line, the artists
/// among them (name, box), and the line under it before the next role.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditsCell {
    pub rect: Option<Rect>,
    pub role: (String, Option<Rect>),
    pub names: Option<Rect>,
    pub artists: Vec<(String, Option<Rect>)>,
    pub divider: Option<Rect>,
}

/// Tidalfast's settings page as drawn, which the tree marks up as TIDAL
/// 2.47.0's (captured): `div[data-test=settings-page]._container_9884061 >
/// div._header_385c52d > h1`, the tabs' `div._container_f0930d0 >
/// a[data-test=settings-tab--NAME]._tab_8819e3e._link_6a45a19 > span`, and
/// the open tab's `div[data-test=settings-page-NAME]` with its sections.
/// Tidalfast's rows are its own; each takes TIDAL's row markup for its kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsPage {
    /// The settings column.
    pub column: Option<Rect>,
    /// The title's words and box.
    pub title: Option<(String, Option<Rect>)>,
    /// The row of tabs (the filter field sits at its right).
    pub tab_row: Option<Rect>,
    /// The settings search input's placeholder and box.
    pub search: Option<(String, Option<Rect>)>,
    pub tabs: Vec<SettingsTab>,
    /// The open tab's name (`general`, `account`, ...).
    pub panel: &'static str,
    /// Optional profile display name on the Account settings tab (`span[data-test=profile-name]`).
    pub profile_name: Option<(String, Option<Rect>)>,
    pub sections: Vec<SettingsSection>,
    /// A row is being drawn: what its control draws is noted in it.
    pub open_row: bool,
}

/// A settings tab: its name, words, box, the words' box, and whether it is
/// the open one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsTab {
    pub name: &'static str,
    pub words: String,
    pub rect: Option<Rect>,
    pub words_rect: Option<Rect>,
    pub active: bool,
}

/// A settings section: its heading (none over a card drawn on its own),
/// its card and the card's rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsSection {
    pub heading: Option<(String, Option<Rect>)>,
    pub card: Option<Rect>,
    /// The card has been started (its rows go in this section).
    pub carded: bool,
    /// TIDAL wraps the section in `div._sectionScrollTarget_5939b6e` (its
    /// Playback section, which a link scrolls to).
    pub scroll_target: bool,
    pub rows: Vec<SettingsRow>,
}

/// A row in a settings card, as drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsRow {
    /// The row's box: the card's width, between the lines round it.
    pub rect: Option<Rect>,
    pub title: Option<(String, Option<Rect>)>,
    pub description: Option<(String, Option<Rect>)>,
    /// The `data-test` of TIDAL's same setting, where TIDAL has it.
    pub test: Option<&'static str>,
    pub controls: Vec<SettingsControl>,
}

/// What a settings row's control is, where the UI says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsControlKind {
    /// A switch, on or off.
    Switch(bool),
    /// An audio quality choice (the whole row): selected, and TIDAL's
    /// level (`Low`, `High`, `Max`).
    Radio(bool, &'static str),
    /// A dropdown.
    Select,
    /// One of a picker's choices: selected, and its name.
    Option(bool, &'static str),
    /// A button with words (TIDAL's Last.fm Connect): primary or not.
    Button(bool),
}

/// A settings row's control: its kind, box, the box of its glyph (a
/// dropdown's chevron, a choice's swatch) and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsControl {
    pub kind: SettingsControlKind,
    pub rect: Option<Rect>,
    pub glyph: Option<Rect>,
    pub words: Option<(String, Option<Rect>)>,
}

impl SettingsPage {
    /// A section with a heading starts.
    pub fn section(&mut self, heading: String, rect: Option<Rect>) {
        self.sections.push(SettingsSection {
            heading: Some((heading, rect)),
            ..SettingsSection::default()
        });
    }

    /// A card starts: the open section's, or a section of its own.
    pub fn card(&mut self) {
        match self.sections.last_mut() {
            Some(s) if !s.carded => s.carded = true,
            _ => self.sections.push(SettingsSection {
                carded: true,
                ..SettingsSection::default()
            }),
        }
    }

    /// The card drawn last ends at `rect`.
    pub fn card_rect(&mut self, rect: Option<Rect>) {
        if let Some(s) = self.sections.last_mut() {
            s.card = rect;
        }
    }

    /// A row starts in the last card.
    pub fn row(&mut self, test: Option<&'static str>) {
        if self.sections.last().is_none_or(|s| !s.carded) {
            self.card();
        }
        if let Some(s) = self.sections.last_mut() {
            s.rows.push(SettingsRow {
                test,
                ..SettingsRow::default()
            });
        }
        self.open_row = true;
    }

    /// The row being drawn.
    pub fn open(&mut self) -> Option<&mut SettingsRow> {
        if !self.open_row {
            return None;
        }
        self.sections.last_mut()?.rows.last_mut()
    }

    /// The control drawn last in the open row.
    pub fn control(&mut self, kind: SettingsControlKind, rect: Option<Rect>) {
        if let Some(row) = self.open() {
            row.controls.push(SettingsControl {
                kind,
                rect,
                glyph: None,
                words: None,
            });
        }
    }

    /// A dropdown's chevron, drawn while the dropdown is (before its box
    /// is known).
    pub fn chevron(&mut self, rect: Option<Rect>) {
        self.select_part(|c| c.glyph = rect);
    }

    /// A dropdown's box, once drawn.
    pub fn select(&mut self, rect: Option<Rect>) {
        self.select_part(|c| c.rect = rect);
    }

    fn select_part(&mut self, f: impl FnOnce(&mut SettingsControl)) {
        let Some(row) = self.open() else {
            return;
        };
        let pending = row
            .controls
            .last()
            .is_some_and(|c| c.kind == SettingsControlKind::Select && c.rect.is_none());
        if !pending {
            row.controls.push(SettingsControl {
                kind: SettingsControlKind::Select,
                rect: None,
                glyph: None,
                words: None,
            });
        }
        if let Some(c) = row.controls.last_mut() {
            f(c);
        }
    }
}

/// An artist's fan count and biography, as drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistMeta {
    /// The fan count's words and box.
    pub fans: Option<(String, Option<Rect>)>,
    /// The biography's box and its paragraphs, plain.
    pub biography: Option<(Option<Rect>, Vec<String>)>,
    /// "Read more", while the biography is cut.
    pub read_more: Option<(String, Option<Rect>)>,
}

/// A heading with View all that is not a shelf's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionHeading {
    pub rect: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    pub view_all: Option<(String, Option<Rect>)>,
}

/// A row of the search page's top results.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchHit {
    /// Its place in the list.
    pub index: usize,
    /// TIDAL's id of the item.
    pub id: String,
    /// `artist`, `track`, `album`, `playlist` or `video`.
    pub kind: &'static str,
    /// `None`: a plugin hid the row.
    pub rect: Option<Rect>,
    pub image: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    pub href: String,
    pub explicit: bool,
    /// The song's or album's quality (`audio-quality--LOSSLESS`).
    pub quality: Option<String>,
    /// The kind in words, the line's first ("Album"); none on an artist.
    pub kind_words: Option<String>,
    /// The names after it, with where they lead.
    pub names: Vec<(String, Option<String>)>,
    pub detail_rect: Option<Rect>,
    /// The line under them: a year, a track count, a length.
    pub meta: Option<String>,
    pub meta_rect: Option<Rect>,
    /// The meta words' own box in that line.
    pub meta_words: Option<Rect>,
    /// The title's words, and the words with the badges after them (the
    /// link's box).
    pub title_words: Option<Rect>,
    pub title_box: Option<Rect>,
    /// The line's words as drawn: all of them, the kind's, the dot's, the
    /// names' and each name's.
    pub detail_words: Option<Rect>,
    pub kind_rect: Option<Rect>,
    pub dot_rect: Option<Rect>,
    pub names_rect: Option<Rect>,
    pub name_rects: Vec<Option<Rect>>,
}

/// An artist's pinned header: boxes only while it shows (TIDAL keeps it in
/// the page, out of sight, the rest of the time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinnedArtist {
    pub rect: Option<Rect>,
    pub cover: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    /// In TIDAL's order, More last.
    pub buttons: Vec<PinnedButton>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinnedButton {
    pub test: &'static str,
    pub label: String,
    pub rect: Option<Rect>,
    pub icon: Option<Rect>,
    pub caption: Option<Rect>,
}

/// A search filter: `a[data-test=search-pill-<name>]._marketButton_`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchPill {
    pub test: &'static str,
    pub label: String,
    pub rect: Option<Rect>,
    /// Drawn as chosen (`_primary_`, else `_secondary_`).
    pub lit: bool,
}

/// A tab of Home's vibe switcher: `div[data-test=vibe-tab-<name>]
/// ._marketPagingTab_wl3o7_1._small_wl3o7_73 > button._button_wl3o7_17`,
/// `._selected_wl3o7_125` on the tab shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VibeTab {
    /// TIDAL's name for it: `static` (For you), `editorial` (Staff Picks)
    /// or `uploads`.
    pub name: String,
    /// Its words, as the app draws them.
    pub label: String,
    pub rect: Option<Rect>,
    pub selected: bool,
}

/// A Featured promotion as drawn (TIDAL's `article[data-test=promo-cell]`):
/// its card, picture and lines of words, each with its box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PromoCard {
    /// The shelf whose row holds it.
    pub shelf: Option<usize>,
    pub rect: Option<Rect>,
    pub image: Option<Rect>,
    /// The words' block under the picture.
    pub text: Option<Rect>,
    /// The capital label, the title and the line of text, each with the
    /// line's box and the words' box, as drawn; empty words are left out.
    pub lines: [Option<PromoLine>; 3],
}

/// A line of a [`PromoCard`]: its words, the line's box and the words'.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PromoLine {
    pub words: String,
    pub line: Option<Rect>,
    pub rect: Option<Rect>,
}

/// A shortcut tile of the home page: `a._disableUnderline_8e517ad._link_ >
/// div._shortcutItem_6c8e7b4 > img`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub rect: Option<Rect>,
    /// The picture's box.
    pub image: Option<Rect>,
    /// The playlist is the user's own ("Created by me"): TIDAL's link
    /// carries another `_link_` class for it than for a playlist the
    /// editors or other users made (the cotton candy family's tiles are
    /// pink for the first, blue-to-pink for the rest).
    pub owned: bool,
    /// What the tile opens: TIDAL's link and tile carry it in their class
    /// and id.
    pub kind: TileKind,
    /// Its words as the app has them: the name, and the line under it
    /// ("Created by me"; empty for none).
    pub title: String,
    pub title_rect: Option<Rect>,
    pub subtitle: String,
    pub subtitle_rect: Option<Rect>,
    /// Where its play button shows under the pointer.
    pub play: Option<Rect>,
}

/// What a shortcut tile opens. TIDAL gives each kind its own `_link_`
/// class (an artist's link `_link_0c5cc7e`, which the cotton candy family
/// paints in its second colour) and id (`#mix-shortcut`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileKind {
    #[default]
    Playlist,
    Mix,
    Album,
    Artist,
}

/// A card of a shelf or grid: `div[data-test=grid-item]._card_38c6c04`
/// (`+ ._artistVariant_63c8c96` for an artist), the classes themes name;
/// a shelf card whose item is known carries TIDAL 2.46.0's own id
/// (`album-card-<id>`, `playlist-card-<uuid>`, `mix-card-<id>`,
/// `artist-card-<id>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridCard {
    pub rect: Option<Rect>,
    pub artist: bool,
    /// The cover's box inside the card, once it is laid out.
    pub cover: Option<Rect>,
    /// The shelf (index into [`Page::shelves`]) whose row holds the card;
    /// none for a card of a grid.
    pub shelf: Option<usize>,
    /// What the card shows, when its page said so.
    pub item: Option<CardItem>,
    /// Its title and subtitle as drawn.
    pub words: Option<CardWords>,
    /// Where its play button shows under the pointer.
    pub play: Option<Rect>,
    /// A My Collection card's grid cell, round the card.
    pub cell: Option<Rect>,
    /// The explicit badge drawn after its title.
    pub explicit: Option<Rect>,
}

/// What a card shows: TIDAL's card id is `<kind>-card-<id>`, and its
/// subtitle holds a link for each artist (an album's, a track's) or a
/// playlist's creator.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardItem {
    pub kind: CardKind,
    pub id: String,
    /// `(id, name)` of each artist the subtitle names.
    pub artists: Vec<(String, String)>,
    /// Whether the item is in the user's collection, when known: its
    /// favourite button says Remove from (or Add to) My Collection.
    pub saved: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardKind {
    #[default]
    Album,
    Playlist,
    Mix,
    Artist,
    Track,
    Video,
}

impl CardKind {
    /// The word TIDAL's card id and link start with (`album-card-<id>`,
    /// `/album/<id>`); a track's card is no card of TIDAL's.
    fn word(self) -> Option<&'static str> {
        match self {
            CardKind::Album => Some("album"),
            CardKind::Playlist => Some("playlist"),
            CardKind::Mix => Some("mix"),
            CardKind::Artist => Some("artist"),
            CardKind::Video => Some("video"),
            CardKind::Track => None,
        }
    }
}

/// A card's words as drawn: the title and the subtitle, each with the box
/// of its line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardWords {
    pub title: String,
    pub title_rect: Option<Rect>,
    pub subtitle: String,
    pub subtitle_rect: Option<Rect>,
    /// A collection cell's meta line (an album's year), when it has one.
    pub meta: String,
    pub meta_rect: Option<Rect>,
}

/// A shelf's header as drawn: its title, the Previous and Next buttons
/// (each with whether it can be used) and View all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShelfHeader {
    pub rect: Option<Rect>,
    pub title: String,
    pub title_rect: Option<Rect>,
    pub previous: Option<(Option<Rect>, bool)>,
    pub next: Option<(Option<Rect>, bool)>,
    /// View all's words and box.
    pub view_all: Option<(String, Option<Rect>)>,
    /// TIDAL's own title of the page module the shelf is, on a page whose
    /// shelves are modules of TIDAL's page (an album's: Other versions,
    /// More Albums by, Related Albums, Related Artists). The header then
    /// has that module's markup, `div._headers_ > div.tidal-ui__h-stack >
    /// div.tidal-ui__v-stack > h2.wave-text-subheadline-bold` with these
    /// words, and View all in `div._arrowsContainer_ > div.tidal-ui__spacer`.
    pub page_module: Option<String>,
}

/// A header's meta line before the release date's, as drawn (an album's
/// count of songs and their length): its box, the count's words and box
/// and, where shown, the length's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaCount {
    pub rect: Option<Rect>,
    pub count: (String, Option<Rect>),
    pub time: Option<(String, Option<Rect>)>,
}

/// `div._metaLine_ > span[data-test=meta-release-date]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaLine {
    pub rect: Option<Rect>,
    /// The box of the release date's words.
    pub words: Option<Rect>,
    pub release_date: String,
    /// The album's quality badge after the release date, where drawn.
    pub badge: Option<MetaBadge>,
}

/// An album header's quality badge as TIDAL 2.46.0 draws it after the
/// release date: `span.wave-badge.wave-badge-text.wave-text-badge-bold
/// .wave-badge-color-<colour>[data-test=quality-badge-<tier>]` with its
/// words (`Max`, `High` or `Low`; the sheet makes them capitals).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MetaBadge {
    pub rect: Option<Rect>,
    /// `max`, `high` or `low`.
    pub tier: &'static str,
}

impl MetaBadge {
    /// TIDAL's words for the tier (`quality_max`, `quality_high`,
    /// `quality_low`).
    pub fn words(&self) -> &'static str {
        match self.tier {
            "max" => "Max",
            "high" => "High",
            _ => "Low",
        }
    }

    /// The badge's colour class: `max`, `high`, else `default`.
    fn colour(&self) -> &'static str {
        match self.tier {
            "max" | "high" => self.tier,
            _ => "default",
        }
    }
}

/// A pill in a page header: `button._marketButton_` with its label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderButton {
    pub rect: Option<Rect>,
    pub label: String,
}

/// A captioned button in a page header (`button._buttonStates_` with its
/// caption): `test` is TIDAL's `data-test`, `label` the caption shown, and
/// `checked` the switch state of Add and Private (`role=switch`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderAction {
    pub test: String,
    pub label: String,
    pub rect: Option<Rect>,
    /// The button's 20-point icon (`svg._icon_`) and its caption's line,
    /// each where it is drawn (`None` while not drawn: a caption the
    /// header leaves out where it is narrow).
    pub icon: Option<Rect>,
    pub caption: Option<Rect>,
    pub checked: Option<bool>,
}

/// A page's native filter text field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilterInput {
    pub rect: Option<Rect>,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackRow {
    /// Position in the whole list (`data-index`), not on screen.
    pub index: usize,
    pub track_id: String,
    pub title: String,
    pub artists: Vec<Link>,
    pub album: Option<Link>,
    pub duration: Option<f32>,
    pub selected: bool,
    pub playing: bool,
    pub rect: Option<Rect>,
    pub title_rect: Option<Rect>,
    /// The title's words, and the words with the badges after them.
    pub title_words: Option<Rect>,
    pub title_wrap: Option<Rect>,
    pub artist_rect: Option<Rect>,
    /// The artists' words in their cell, and each artist's link.
    pub artist_words: Option<Rect>,
    pub artist_links: Vec<Option<Rect>>,
    /// The album cell and its link's words, as drawn.
    pub album_rect: Option<Rect>,
    pub album_words: Option<Rect>,
    pub duration_rect: Option<Rect>,
    /// The duration's words in its cell.
    pub duration_words: Option<Rect>,
    /// The BPM and KEY cells, when audio metadata columns are shown.
    pub bpm_rect: Option<Rect>,
    pub bpm_text: Option<String>,
    pub key_rect: Option<Rect>,
    pub key_text: Option<String>,
    /// The Camelot `MarketPill` badge inside the KEY cell (only when
    /// Alphanumeric keys is on and the track has a known key).
    pub key_pill_rect: Option<Rect>,
    pub key_pill_status: Option<&'static str>,
    /// The Date added cell and its words.
    pub added_rect: Option<Rect>,
    pub added_words: Option<Rect>,
    /// The explicit badge after the title.
    pub explicit_rect: Option<Rect>,
    /// The actions column (`_contextColumn_`).
    pub actions_rect: Option<Rect>,
    /// The row's thumbnail (`_imageColumn_ > _imageContainer_ > img`), when
    /// the row shows one.
    pub image_rect: Option<Rect>,
    /// The Added by cell's text, while the row shows that column.
    pub added_by: Option<String>,
    /// The Date added cell's text ("Feb 22, 2025"), while the row shows
    /// that column.
    pub added: Option<String>,
    /// The number the row's index column shows (an album's track number, a
    /// playlist's position), when the row has that column.
    pub number: Option<usize>,
    /// The index column, where the number and its play button are drawn.
    pub number_rect: Option<Rect>,
    /// The number's words in it.
    pub number_words: Option<Rect>,
    /// Whether the song is in the collection, when known (the row's heart).
    pub saved: Option<bool>,
    /// The song is explicit (TIDAL's `explicit-badge` after the title).
    pub explicit: bool,
    /// Where the row's "…", add to playlist and heart buttons are drawn.
    pub buttons: [Option<Rect>; 3],
    /// Optional TIDAL 2.49.0 block button (`button[data-test=block]`) when
    /// shown in track row actions.
    pub block_rect: Option<Rect>,
    /// The boxes TIDAL holds the row in, when a theme's border makes them
    /// larger than the row (`div._nativeRowWrapper_` round
    /// `div[data-type=mediaItem]` round `div._tableRow_`): the outer box
    /// and the one inside it. `None` where they are the row's own rect.
    pub wrapper_rects: Option<[Rect; 2]>,
}

/// One track table; only the rows on screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackList {
    /// Stable list id (`album:<id>`, `collection`, `queue`, ...); a page's
    /// second table under the same id is `<id>#2`, and so on.
    pub id: String,
    pub rect: Option<Rect>,
    pub header_rect: Option<Rect>,
    /// The header's time column (Tidal Tags inserts columns before it).
    pub time_header_rect: Option<Rect>,
    /// The album and date-added headings, where the list has them (a
    /// playlist's, the collection's songs).
    pub album_header_rect: Option<Rect>,
    pub added_header_rect: Option<Rect>,
    /// The BPM and KEY headings, on a table that shows them.
    pub bpm_header_rect: Option<Rect>,
    pub key_header_rect: Option<Rect>,
    /// Each heading drawn (`index-col`, `title-col`, ...): its box and its
    /// words' box.
    pub header_cells: Vec<(String, Rect, Rect)>,
    pub rows: Vec<TrackRow>,
}

/// Parts of the player bar whose rects the UI reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlayerPart {
    TrackInfo,
    Cover,
    Title,
    Artist,
    Quality,
    Favorite,
    Controls,
    Shuffle,
    Previous,
    Play,
    Next,
    Repeat,
    Progress,
    CurrentTime,
    Duration,
    Utility,
    UtilityButtons,
    Slider,
    Mute,
    Queue,
    /// The sound output button, after the queue's.
    SoundOutput,
    /// The compact mode button, after the volume.
    MiniPlayer,
    /// Where the quality pill's label is drawn (its own width, not the
    /// pill's): plugins size the badge from `offsetWidth` of the label span.
    QualityLabel,
    /// The volume popup while it is open: TIDAL's `input.native-range`
    /// shows above the speaker, never over it.
    VolumeRange,
    /// The "..." after the heart (`[data-test=footer-context-menu]`).
    TrackMore,
    /// The "playing from" line under the artists (TIDAL's
    /// `span._playingFrom_`), its source icon and its words' link.
    PlayingFrom,
    SourceIcon,
    SourceText,
}

impl PlayerPart {
    pub const COUNT: usize = PlayerPart::SourceText as usize + 1;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerBar {
    pub rect: Option<Rect>,
    /// `nowPlayingVisible` on `#footerPlayer`.
    pub now_playing_visible: bool,
    pub track_id: Option<String>,
    pub title: String,
    pub artists: Vec<Link>,
    pub cover_url: Option<String>,
    /// TIDAL's audio quality (`HI_RES_LOSSLESS`, `LOSSLESS`, `HIGH`, ...).
    pub quality: Option<String>,
    /// The quality TIDAL's badge names while no stream here says one (its
    /// selector: the playback context's, else the user's streaming quality
    /// capped by the song's), for every song.
    pub expected_quality: Option<String>,
    /// What TIDAL's badge reads for the stream here when it has figures:
    /// a lossless stream's bit depth and sample rate (`16-bit 44.1kHz`),
    /// a video's height (`1080P`). None: TIDAL's words for the quality
    /// alone (a lossy one's bit rate, else "LOW").
    pub quality_words: Option<String>,
    pub favorite: bool,
    pub playing: bool,
    pub shuffle: bool,
    /// `off`, `all` or `one`.
    pub repeat: String,
    /// Seconds played, in whole seconds as the time shows them.
    pub position: f32,
    pub duration: f32,
    /// 0..=1
    pub volume: f32,
    pub muted: bool,
    /// The play queue panel is open (its button is pressed).
    pub queue_open: bool,
    /// The sound output list is open (its button is pressed).
    pub sound_output_open: bool,
    pub rects: [Option<Rect>; PlayerPart::COUNT],
    /// Each artist's name on the artist line, as drawn.
    pub artist_links: Vec<Option<Rect>>,
    /// What plays from (a playlist's or album's name) and its address.
    pub playing_from: Option<(String, Option<String>)>,
    /// TIDAL 2.49.0 narrow tab bar Studio link (`a[data-test=tab-bar-studio]`).
    pub studio_tab: bool,
    /// Optional player bar block button (`button[data-test=block]`).
    pub block_rect: Option<Rect>,
}

impl PlayerBar {
    pub fn rect(&self, part: PlayerPart) -> Option<Rect> {
        self.rects[part as usize]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricLine {
    pub text: String,
    pub current: bool,
    pub rect: Option<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub rect: Option<Rect>,
    pub header_rect: Option<Rect>,
    pub artwork_rect: Option<Rect>,
    pub cover_url: Option<String>,
    /// The cover's lean under the pointer, degrees about x and y (TIDAL's
    /// `transform: perspective(1000px) rotateX() rotateY()` on `_tilt_`).
    pub tilt: [f32; 2],
    /// An animated cover plays: TIDAL's artwork is then a `<video>`.
    pub video: bool,
    /// Lyrics shown (`None`: another tab or none).
    pub lyrics_rect: Option<Rect>,
    /// The credits tab shown with credits in it (`None`: another tab, or
    /// none to show, where TIDAL draws no box).
    pub credits_rect: Option<Rect>,
    /// The lyrics' scroll position and content height: the lyrics box
    /// (`[data-test=now-playing-lyrics]`) is the scroll container plugins
    /// that place the sung line themselves scroll.
    pub lyrics_scroll: Option<[f32; 2]>,
    pub lines: Vec<LyricLine>,
    /// The lyrics are timed (TIDAL's `cues`): the lines' box carries
    /// `_hasCues_`, and each line is a button that seeks to it.
    pub synced: bool,
    pub sync_rect: Option<Rect>,
    /// The close chevron in the header (`[data-test=new-now-playing-close]`).
    pub close_rect: Option<Rect>,
    /// The full screen button left of the close chevron
    /// (`[data-test=new-now-playing-expand]`), when drawn.
    pub expand_rect: Option<Rect>,
    /// The bottom strip of the view (`[class*=_footer_]`).
    pub footer_rect: Option<Rect>,
    /// The header's tabs in TIDAL's order, as shown.
    pub tabs: Vec<NowPlayingTab>,
}

/// One of the now-playing header's tabs (`button[data-test=toggle-lyrics]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlayingTab {
    /// `similar-tracks`, `credits` or `lyrics` (`data-test=toggle-<name>`).
    pub name: &'static str,
    pub label: String,
    /// The open tab.
    pub pressed: bool,
    pub rect: Option<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfirmModal {
    pub rect: Option<Rect>,
    pub title: String,
    /// The message under the title.
    pub body: String,
    pub buttons: Vec<(String, Option<Rect>)>,
    /// True for general modal dialogs (Create Playlist, Shortcuts, Track
    /// Credits, etc.) rather than TIDAL's duplicate-track confirm modal.
    pub is_dialog: bool,
}

/// Everything the UI drew this frame that plugins can see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub viewport: [f32; 2],
    pub path: String,
    /// The app shows its Light theme.
    pub light: bool,
    /// The desktop asks for less motion.
    pub reduced_motion: bool,
    pub shell: Shell,
    pub sidebar: Sidebar,
    pub page: Option<Page>,
    pub lists: Vec<TrackList>,
    pub player: Option<PlayerBar>,
    pub now_playing: Option<NowPlaying>,
    /// The play queue panel's title, while the panel is open.
    pub queue_title: Option<(String, Option<Rect>)>,
    /// The panel header's Save as a playlist (while offered) and Close
    /// buttons, as drawn.
    pub queue_header_buttons: [Option<Rect>; 2],
    /// The open play queue panel's box, and whether it is over the
    /// now-playing view.
    pub queue_panel: Option<(Option<Rect>, bool)>,
    /// The window has the play queue's side panel (open or not), and
    /// whether it is open.
    pub queue_sidebar: Option<bool>,
    /// The rows the open queue drew.
    pub queue_rows: Vec<QueueRow>,
    pub context_menu: Option<ContextMenu>,
    pub modal: Option<ConfirmModal>,
    /// `main`'s scroll: [scrollTop, scrollHeight].
    pub main_scroll: Option<[f32; 2]>,
    /// Where plugin elements whose box a script read were drawn
    /// ([`HostTree::node_rects`]).
    pub node_rects: Vec<(u64, [f32; 4])>,
    /// The page and the sidebar are the ones drawn before the now-playing
    /// view covered them ([`keep_under_now_playing`]): their anchors are
    /// there with no boxes.
    pub under_now_playing: bool,
}

/// TIDAL 2.47.0 keeps the page and the sidebar mounted under the open
/// now-playing view (captured: an album's header and rows, the sidebar's
/// rows), so a theme's rules for them, and its sibling rules across the
/// view, match as in TIDAL. Tidalfast draws neither while the view covers
/// them: the last frame's notes of the same page stand in, and [`build`]
/// gives their anchors no boxes, so nothing is painted or hit for them.
pub fn keep_under_now_playing(frame: &mut Frame, last: Option<&Frame>) {
    frame.under_now_playing = false;
    let Some(last) = last else {
        return;
    };
    if frame.now_playing.is_none() || last.path != frame.path {
        return;
    }
    // Only while the view covers the page (nothing of it drawn).
    if frame.page.as_ref().is_some_and(|p| p.rect.is_some()) || !frame.lists.is_empty() {
        return;
    }
    if last.page.as_ref().is_some_and(|p| p.rect.is_some()) {
        frame.page.clone_from(&last.page);
        frame.lists.clone_from(&last.lists);
        frame.under_now_playing = true;
    }
    if frame.sidebar.items.is_empty() && !last.sidebar.items.is_empty() {
        let (rect, width) = (frame.sidebar.rect, frame.sidebar.width);
        frame.sidebar.clone_from(&last.sidebar);
        (frame.sidebar.rect, frame.sidebar.width) = (rect, width);
        frame.under_now_playing = true;
    }
}

/// Puts the children of `parent` among `out[from..]` in the order of their
/// places on the page, top to bottom: each child's place is the top of the
/// highest box in it; one with no box keeps the place of the child before
/// it. The children move up to where the first of them was, before all
/// that they hold.
fn order_by_place(out: &mut Vec<HostNode>, from: usize, parent: &str) {
    // Each node's child of `parent` it is in, and each child's top.
    let mut owner: HashMap<&str, usize> = HashMap::with_capacity(out.len() - from);
    let mut children: Vec<(usize, Option<f32>)> = Vec::new();
    for (i, n) in out.iter().enumerate().skip(from) {
        let slot = match n.parent.as_deref() {
            Some(p) if p == parent => {
                children.push((i, None));
                Some(children.len() - 1)
            }
            Some(p) => owner.get(p).copied(),
            None => None,
        };
        if let Some(slot) = slot {
            owner.insert(n.key.as_str(), slot);
            if let Some(r) = n.rect {
                let top = &mut children[slot].1;
                *top = Some(top.map_or(r[1], |t| t.min(r[1])));
            }
        }
    }
    let Some(&(first, _)) = children.first() else {
        return;
    };
    let mut place = f32::MIN;
    let mut order: Vec<(f32, usize)> = children
        .iter()
        .map(|&(i, top)| {
            place = top.unwrap_or(place);
            (place, i)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    if order.iter().zip(&children).all(|(o, c)| o.1 == c.0) {
        return;
    }
    // The children in their order where the first was, then the rest as
    // they were.
    let mut rest: Vec<Option<HostNode>> = out.drain(first..).map(Some).collect();
    out.extend(order.iter().filter_map(|&(_, i)| rest[i - first].take()));
    out.extend(rest.into_iter().flatten());
}

/// Takes the boxes off `nodes` (anchors kept under the now-playing view).
fn unboxed(nodes: &mut [HostNode]) {
    for n in nodes {
        n.rect = None;
    }
}

impl Frame {
    /// The settings page drawn this frame.
    pub fn settings(&mut self) -> Option<&mut SettingsPage> {
        self.page.as_mut()?.settings.as_mut()
    }
}

/// Fast in-place update when only `PlayerBar::position` changed (1 Hz
/// playback clock tick), avoiding a full ~1,000-node `build(&frame)`.
/// Returns `true` if both clock and progress-bar nodes were found and updated.
pub fn patch_player_position(tree: &mut HostTree, p: &PlayerBar) -> bool {
    let whole = p.position.max(0.0).floor();
    let fraction = if p.duration > 0.0 {
        (whole / p.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut hit_time = false;
    let mut hit_bar = false;
    for node in &mut tree.nodes {
        if node.key == keys::CURRENT_TIME {
            node.text = Some(format_time(p.position));
            hit_time = true;
        } else if node.key == keys::PROGRESS_BAR {
            let now_str = format!("{}", whole as u64);
            let style_str = format!("--progress: {:.4}", fraction);
            for (k, v) in &mut node.attrs {
                if k == "aria-valuenow" {
                    *v = std::borrow::Cow::Owned(now_str.clone());
                } else if k == "style" {
                    *v = std::borrow::Cow::Owned(style_str.clone());
                }
            }
            hit_bar = true;
        }
        if hit_time && hit_bar {
            break;
        }
    }
    hit_time && hit_bar
}

/// TIDAL 2.48.0's three playing-quality display buckets for Luna DOM classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QualityTier {
    Max,
    High,
    Low,
}

impl QualityTier {
    fn of(player: Option<&PlayerBar>) -> Self {
        let q = player.and_then(|p| p.quality.as_deref().or(p.expected_quality.as_deref()));
        match q {
            Some("HI_RES_LOSSLESS" | "HI_RES") => Self::Max,
            // Synthetic test frames without a player quality keep Lossless
            // (`High` in TIDAL's class naming) so existing theme tests stay stable.
            Some("LOSSLESS") | None => Self::High,
            Some(_) => Self::Low,
        }
    }

    fn sidebar_class(self) -> Option<&'static str> {
        match self {
            Self::Max => Some("_qualityMax_749cef8"),
            Self::High => Some("_qualityHigh_39ef787"),
            Self::Low => None,
        }
    }

    fn track_title_class(self) -> Option<&'static str> {
        match self {
            Self::Max => Some("_textMax_002bfe5"),
            Self::High => Some("_textHigh_bbc1075"),
            Self::Low => None,
        }
    }

    fn queue_title_class(self) -> Option<&'static str> {
        match self {
            Self::Max => Some("_textMax_26ee91a"),
            Self::High => Some("_textHigh_ee6a2ff"),
            Self::Low => None,
        }
    }

    fn queue_icon_class(self) -> Option<&'static str> {
        match self {
            Self::Max => Some("_iconMax_a30a60b"),
            Self::High => Some("_iconHigh_968d0ec"),
            Self::Low => None,
        }
    }
}

/// The anchor tree for `frame`, parents before children.
pub fn build(frame: &Frame) -> HostTree {
    let tier = QualityTier::of(frame.player.as_ref());
    let mut out =
        Vec::with_capacity(64 + frame.lists.iter().map(|l| l.rows.len() * 8).sum::<usize>());
    shell(&mut out, frame);
    let page_start = out.len();
    // A page's track list sits in its list panel's
    // `div._tableContainer_556e9aa` (TIDAL 2.46.0), so a theme's rules
    // nested in that container reach its rows (the cotton candy family's
    // row words and the playing title's colour).
    let list_parent = match &frame.page {
        Some(page) => {
            page_root(&mut out, page);
            if page.list_panel.is_some() {
                keys::LIST_PANEL_INNER
            } else if out.iter().any(|n| n.key == keys::ARTIST_TOP_TRACKS) {
                // An artist's top tracks' table, after their heading.
                keys::ARTIST_TOP_TRACKS
            } else {
                keys::PAGE
            }
        }
        None => keys::MAIN_CONTENT,
    };
    let artist_page = frame
        .page
        .as_ref()
        .is_some_and(|p| p.page_id.as_deref() == Some("artist"));
    // An album's and a playlist's panel holds TIDAL's media table itself.
    let container = list_parent == keys::LIST_PANEL_INNER
        && frame.page.as_ref().is_some_and(|p| {
            matches!(
                p.page_id.as_deref(),
                Some("album" | "playlist" | "mycollection_tracks")
            )
        });
    for list in &frame.lists {
        if artist_page && list.id.starts_with("artist:") {
            artist_track_table(&mut out, list_parent, list);
        } else {
            track_list_with_quality(&mut out, list_parent, list, container, tier);
        }
    }
    // A page of TIDAL's modules has them in the order it shows them
    // (Explore, captured: its title, then each module's header and module).
    if frame.page.as_ref().is_some_and(is_modules_page) {
        order_by_place(&mut out, page_start, keys::PAGE);
    }
    if frame.under_now_playing {
        unboxed(&mut out[page_start..]);
    }
    // After the page: TIDAL's page box is `div.mainContent`'s first child.
    theme_roles(&mut out);
    if let Some(np) = &frame.now_playing {
        now_playing(&mut out, np, frame.shell.fullscreen);
    }
    let mut title_parent = keys::SHELL;
    // TIDAL 2.46.0 keeps `aside#playQueueSidebar._container_` in the page
    // whether the queue is open or not: `_isOpen_` says which, and what it
    // holds is there while it shows (a closed one is empty).
    // TIDAL 2.47.0 (captured, open and closed): `div._playQueueWrapper_` is
    // the container row's last child and holds the aside.
    let open = frame.queue_sidebar.unwrap_or(frame.queue_panel.is_some());
    let row = if out.iter().any(|n| n.key == keys::CONTAINER_ROW) {
        keys::CONTAINER_ROW
    } else {
        keys::MAIN_CONTAINER
    };
    if frame.queue_sidebar.is_some() && frame.queue_panel.is_none() {
        // The wrapper is there closed too, 0 wide, round the empty aside:
        // a theme's margins on it still move `main`'s slot (Lunallena's
        // `margin-left: calc(var(--playQueueWidth) * -1 - 480px)`, -480
        // closed).
        out.push(el(keys::QUEUE_WRAPPER, Some(row), "div").modules(&["playQueueWrapper"]));
        let mut panel = el(keys::QUEUE_PANEL, Some(keys::QUEUE_WRAPPER), "aside")
            .modules(&["container"])
            .id("playQueueSidebar");
        if open {
            panel = panel.modules(&["isOpen"]);
        }
        if frame.now_playing.is_some() {
            panel = panel.modules(&["nowPlayingVisible"]);
        }
        out.push(panel);
    }
    if let Some((rect, over_now_playing)) = &frame.queue_panel {
        // TIDAL 2.46.0's `aside#playQueueSidebar[data-type=module]` (a
        // theme's `div`-chain rule, the cotton candy family's `div:nth-child(1)
        // > div > div { border-style: none }`, leaves it alone).
        out.push(
            el(keys::QUEUE_WRAPPER, Some(row), "div")
                .modules(&["playQueueWrapper"])
                .at(*rect),
        );
        let mut panel = el(keys::QUEUE_PANEL, Some(keys::QUEUE_WRAPPER), "aside")
            .modules(&["container"])
            .id("playQueueSidebar")
            .attr("data-type", "module")
            .at(*rect);
        if open {
            panel = panel.modules(&["isOpen"]);
        }
        if *over_now_playing {
            panel = panel.modules(&["nowPlayingVisible"]);
        }
        out.push(panel);
        title_parent = keys::QUEUE_HEADER;
    }
    // TIDAL's queue rows' words as a theme's rules colour them
    // (`div._playQueueItemsContainer_01c88fe` round a title's market text
    // and an artist line), in the open panel; while it is closed the same
    // stand-ins wait in the main container, so the panel opens in the
    // theme's colours.
    let roles_parent = if frame.queue_panel.is_some() {
        out.push(
            el(keys::QUEUE_DROP, Some(keys::QUEUE_PANEL), "div").class("_dropContainer_2e280ea"),
        );
        keys::QUEUE_DROP
    } else {
        keys::MAIN_CONTAINER
    };
    // In the open panel it is TIDAL's container round the queue's list too
    // ([`queue_rows`]), so the rules a theme nests under it reach the rows
    // (the cotton candy family's `[class="_playQueueItemsContainer_
    // 01c88fe"] { ._marketText_1lyag_1._medium20_1lyag_192, ._artistText_
    // 73966a1 { font-weight: 600; font-size: 94% } }`).
    let mut roles = el(keys::QUEUE_ROLES, Some(roles_parent), "div")
        .class("_playQueueItemsContainer_01c88fe")
        .test("playqueue");
    let mut role_items =
        el(keys::QUEUE_ROLE_ITEMS, Some(keys::QUEUE_ROLES), "div").class("_playQueueItems_84488b2");
    if frame.queue_panel.is_none() {
        roles = roles.attr("aria-hidden", "true").stand_in();
    } else {
        role_items = role_items.stand_in();
    }
    out.push(roles);
    out.push(role_items);
    out.push(
        el(keys::QUEUE_ROLE_TEXT, Some(keys::QUEUE_ROLE_ITEMS), "span")
            .class("_marketText_1lyag_1")
            .class("_medium20_1lyag_192"),
    );
    out.push(
        el(
            keys::QUEUE_ROLE_SECONDARY,
            Some(keys::QUEUE_ROLE_ITEMS),
            "span",
        )
        .class("_artistText_73966a1")
        .class("_text20_1lyag_291")
        .class("_paragraph20_1lyag_138")
        .class("_marketText_1lyag_1"),
    );
    out.push(
        el(
            keys::QUEUE_ROLE_PLAYING_ROW,
            Some(keys::QUEUE_ROLE_ITEMS),
            "div",
        )
        .class("_container_aab70e3")
        .test("playqueue-item")
        .attr("role", "row"),
    );
    out.push(
        el(
            keys::QUEUE_ROLE_PLAYING_LINK,
            Some(keys::QUEUE_ROLE_PLAYING_ROW),
            "a",
        )
        .class("_titleLink_712223c")
        .test("playqueue-item-title"),
    );
    let mut queue_role_playing = el(
        keys::QUEUE_ROLE_PLAYING,
        Some(keys::QUEUE_ROLE_PLAYING_LINK),
        "p",
    )
    .class("_marketText_1lyag_1")
    .class("_medium20_1lyag_192")
    .class("_titleText_6563d98");
    if let Some(cls) = tier.queue_title_class() {
        queue_role_playing = queue_role_playing.class(cls);
    }
    out.push(queue_role_playing);
    for key in [keys::QUEUE_ROLE_ROW, keys::QUEUE_ROLE_HOVER_ROW] {
        out.push(
            el(key, Some(keys::QUEUE_ROLE_ITEMS), "div")
                .class("_container_aab70e3")
                .test("playqueue-item")
                .attr("role", "row"),
        );
    }
    // The title is TIDAL's market heading text (the cotton candy family's
    // `._marketText_1lyag_1._heading20_1lyag_75 { color: white }` in the
    // queue, Lunallena's `[class*="heading"]` lime), not a section's
    // `headerContainer > h2`: Lunallena's 30px rule for those leaves it small.
    // In the open panel the title and the buttons sit in TIDAL 2.47.0's
    // header, the items container's first child (captured).
    if frame.queue_panel.is_some() {
        let [save, close] = frame.queue_header_buttons;
        let span = [frame.queue_title.as_ref().and_then(|t| t.1), save, close]
            .into_iter()
            .flatten()
            .reduce(union);
        out.push(
            el(keys::QUEUE_HEADER, Some(keys::QUEUE_ROLES), "div")
                .class("_header_f4bacf5")
                .test("playqueue-header")
                .at(span),
        );
    }
    if let Some((text, rect)) = &frame.queue_title {
        let mut title = el(keys::QUEUE_TITLE, Some(title_parent), "h2")
            .class("_marketText_1lyag_1")
            .class("_heading20_1lyag_75");
        let mut rect = *rect;
        if title_parent == keys::QUEUE_HEADER {
            title = title.class("_title_776ac91");
            // In the open panel's header the title fills the row up to the
            // buttons, 8 before them (TIDAL 2.47.0, measured: 204 of 300).
            if let (Some([x, y, _, h]), Some([bx, ..])) = (rect, frame.queue_header_buttons[0]) {
                rect = Some([x, y, (bx - 8.0 - x).max(0.0), h]);
            }
        }
        out.push(title.test("playqueue-title").text(text.clone()).at(rect));
    }
    if frame.queue_panel.is_some() {
        for (key, test, rect) in [
            (
                keys::QUEUE_SAVE,
                "playqueue-save-button",
                frame.queue_header_buttons[0],
            ),
            (
                keys::QUEUE_CLOSE,
                "playqueue-close-button",
                frame.queue_header_buttons[1],
            ),
        ] {
            if rect.is_none() {
                continue;
            }
            out.push(
                el(key, Some(keys::QUEUE_HEADER), "button")
                    .class(
                        "_marketButton_1d16h_1 _tertiary_1d16h_8 _small_1d16h_3 _iconOnly_1d16h_1",
                    )
                    .class("_headerButton_6b608c2")
                    .test(test)
                    .at(rect),
            );
            // Its 16-point glyph, centred: `span._icon_1d16h_1` (TIDAL
            // 2.47.0, captured).
            out.push(
                el(format!("{key}:icon"), Some(key), "span")
                    .class("_icon_1d16h_1")
                    .at(rect.map(|[x, y, w, h]| {
                        [x + (w - 16.0) / 2.0, y + (h - 16.0) / 2.0, 16.0, 16.0]
                    })),
            );
        }
    }
    if frame.queue_panel.is_some() && !frame.queue_rows.is_empty() {
        queue_rows_with_quality(&mut out, &frame.queue_rows, tier);
    }
    // TIDAL's order in the items container: the header, then the list; the
    // hidden stand-ins for the rows' words follow them.
    move_before(&mut out, keys::QUEUE_HEADER, keys::QUEUE_ROLE_ITEMS);
    move_before(&mut out, keys::QUEUE_STICKY, keys::QUEUE_ROLE_ITEMS);
    move_before(&mut out, keys::QUEUE_LIST, keys::QUEUE_ROLE_ITEMS);
    if let Some(player) = &frame.player {
        player_bar(&mut out, player, frame.shell.fullscreen);
    }
    if let Some(menu) = &frame.context_menu {
        context_menu(&mut out, menu);
    }
    if let Some(modal) = &frame.modal {
        confirm_modal(&mut out, modal);
    }
    HostTree {
        nodes: out,
        viewport: frame.viewport,
        path: frame.path.clone(),
        light: frame.light,
        reduced_motion: frame.reduced_motion,
        laid_out: 0,
        node_rects: frame.node_rects.clone(),
        moved: Vec::new(),
        menu: frame.context_menu.as_ref().map_or(0, |menu| menu.id),
    }
}

/// Elements themes colour on every TIDAL page, for the palette's text and
/// menu roles (no rect: they take their parent's).
pub fn theme_roles(out: &mut Vec<HostNode>) {
    use keys::*;
    out.push(
        el(THEME_ROLES, Some(MAIN_CONTENT), "div")
            .attr("aria-hidden", "true")
            .stand_in(),
    );
    out.push(
        el(THEME_TEXT, Some(THEME_ROLES), "span")
            .class("wave-text-body-medium")
            .attr("data-wave-color", "textDefault"),
    );
    out.push(
        el(THEME_SECONDARY, Some(THEME_ROLES), "span")
            .class("wave-text-body-medium")
            .attr("data-wave-color", "textSecondary"),
    );
    out.push(el(THEME_H1, Some(THEME_ROLES), "h1"));
    out.push(el(THEME_HEADLINE, Some(THEME_H1), "span").class("wave-text-headline-bold"));
    out.push(el(THEME_TITLE, Some(THEME_ROLES), "h2"));
    out.push(el(THEME_TITLE_TEXT, Some(THEME_TITLE), "span").class("wave-text-headline-bold"));
    out.push(el(THEME_ARTIST_NAME, Some(THEME_ROLES), "h2").test("artist-name"));
    out.push(el(THEME_SECTION, Some(THEME_ROLES), "div").modules(&["headerContainer"]));
    out.push(el(THEME_H2, Some(THEME_SECTION), "h2"));
    out.push(el(THEME_SUBHEADLINE, Some(THEME_H2), "span").class("wave-text-subheadline-bold"));
    out.push(
        el(THEME_MENU_BOX, Some(THEME_ROLES), "div")
            .class("_container_d3060bb")
            .class("_visible_4bed23e"),
    );
    // TIDAL's context menu is `div[role=menu]` (Tidal TUI and Lunallena
    // style menus by `[role="menu"]`).
    out.push(
        el(THEME_MENU, Some(THEME_MENU_BOX), "div")
            .modules(&["contextMenu"])
            .test("contextmenu")
            .attr("role", "menu"),
    );
    out.push(el(THEME_MENU_HEADER, Some(THEME_MENU), "div").class("_header_2f58a49"));
    out.push(
        el(THEME_MENU_TITLE_GROUP, Some(THEME_MENU_HEADER), "div").class("_titleGroup_208d294"),
    );
    out.push(
        el(THEME_MENU_TITLE, Some(THEME_MENU_TITLE_GROUP), "div")
            .class("_title_2bc5e10")
            .test("contextmenu-title"),
    );
    out.push(el(THEME_MENU_TEXT, Some(THEME_MENU), "span").modules(&["actionTextInner"]));
    out.push(el(THEME_SUBMENU_LIST, Some(THEME_MENU), "ul").class("_actionList_1cd4298"));
    out.push(el(THEME_SUBMENU_ITEM, Some(THEME_SUBMENU_LIST), "li"));
    out.push(
        el(THEME_SUBMENU_ROW, Some(THEME_SUBMENU_ITEM), "div")
            .modules(&["actionItem"])
            .attr("data-type", "contextmenu-item__submenu")
            .attr("role", "menuitem"),
    );
    out.push(
        el(THEME_SUBMENU_CONTAINER, Some(THEME_SUBMENU_ROW), "div")
            .class("_subMenuContainer_c2e42e7"),
    );
    out.push(el(THEME_SUBMENU, Some(THEME_SUBMENU_CONTAINER), "div").class("_subMenu_706d970"));
    out.push(
        el(THEME_MENU_ROW_TEXT, Some(THEME_SUBMENU_ROW), "button").class("_actionText_d77b98b"),
    );
    out.push(
        el(THEME_MENU_ICON_WRAP, Some(THEME_MENU_ROW_TEXT), "span")
            .class("_extraLeftIconContainer_894e612")
            .class("_extraIcon_56196ff"),
    );
    out.push(
        el(THEME_MENU_ICON, Some(THEME_MENU_ICON_WRAP), "svg")
            .class("_icon_77f3f89")
            .class("_iconSize_1974b07")
            .class("_iconColor_9d6052f"),
    );
    out.push(el(THEME_MENU_ICON_USE, Some(THEME_MENU_ICON), "use"));
    out.push(
        el(THEME_MENU_CHEVRON_WRAP, Some(THEME_MENU_ROW_TEXT), "span")
            .class("_subMenuIcon_fbc18e3"),
    );
    out.push(el(THEME_MENU_CHEVRON, Some(THEME_MENU_CHEVRON_WRAP), "svg").class("_icon_77f3f89"));
    out.push(el(THEME_MENU_CHEVRON_USE, Some(THEME_MENU_CHEVRON), "use"));
    // The playlist chooser's search field and the plugin store's (see the
    // keys). The chooser's box carries `[data-type=search-field]`, which
    // Catppuccin Mocha Blue's rule for TIDAL's search fields names (its
    // surface and border on both in TIDAL, captured).
    out.push(el(CHOOSER_SEARCH_WRAP, Some(THEME_ROLES), "div").class("_searchField_8094337"));
    out.push(
        el(CHOOSER_SEARCH_FIELD, Some(CHOOSER_SEARCH_WRAP), "div")
            .attr("data-type", "search-field")
            .class("_container_f1be359")
            .class("_searchInput_79eecb3"),
    );
    out.push(
        el(CHOOSER_SEARCH_INPUT, Some(CHOOSER_SEARCH_FIELD), "input")
            .attr("type", "text")
            .attr("placeholder", "Search")
            .test("search-input")
            .class("_searchField_4b7fbda"),
    );
    out.push(
        el(STORE_SEARCH_WRAP, Some(THEME_ROLES), "div")
            .class("MuiFormControl-root")
            .class("MuiFormControl-fullWidth")
            .class("MuiTextField-root")
            .class("css-1vbfw84"),
    );
    out.push(
        el(STORE_SEARCH_FIELD, Some(STORE_SEARCH_WRAP), "div")
            .class("MuiInputBase-root")
            .class("MuiOutlinedInput-root")
            .class("MuiInputBase-colorPrimary")
            .class("MuiInputBase-fullWidth")
            .class("MuiInputBase-formControl")
            .class("css-1xqp9nb"),
    );
    out.push(
        el(STORE_SEARCH_INPUT, Some(STORE_SEARCH_FIELD), "input")
            .attr("type", "text")
            .attr("placeholder", "Search plugins...")
            .class("MuiInputBase-input")
            .class("MuiOutlinedInput-input")
            .class("css-15v65ck"),
    );
    out.push(el(THEME_MENU_HOVER_ITEM, Some(THEME_SUBMENU_LIST), "li"));
    out.push(
        el(THEME_MENU_HOVER_ROW, Some(THEME_MENU_HOVER_ITEM), "div")
            .modules(&["actionItem"])
            .class("_actionItemHover_b281718")
            .attr("data-type", "contextmenu-item")
            .attr("role", "menuitem"),
    );
    out.push(
        el(THEME_MENU_HOVER_TEXT, Some(THEME_MENU_HOVER_ROW), "button")
            .class("_actionText_d77b98b"),
    );
}

/// `#wimp > div > div` (in TIDAL 2.46.0's market theme box) with the main
/// container, its title bar, `#main`, header and search.
/// Its classes are TIDAL's exactly (`has-footer-player is-desktop-app`, then
/// `is-fullscreen` and `is-now-playing`): themes nest their floating player
/// bar under `[class="has-footer-player is-desktop-app"]`.
pub fn shell(out: &mut Vec<HostNode>, frame: &Frame) {
    use keys::*;
    let s = &frame.shell;
    // TIDAL 2.46.0 marks its layout with the view's state: the docked view
    // open (`showNowPlaying && !isFullscreen`), fullscreen, a player.
    let docked_view = frame.now_playing.is_some() && !s.fullscreen;
    let has_player = frame.player.is_some();
    out.push(
        el(MARKET, None, "div")
            .attr(
                "data-market-theme",
                if frame.light {
                    "tidal light-mode"
                } else {
                    "tidal dark-mode"
                },
            )
            .attr(
                "data-market-mode",
                if frame.light { "light" } else { "dark" },
            )
            .attr("style", "display: contents;"),
    );
    // TIDAL declares `--playQueueWidth` on this box: its open play queue
    // panel's width, `0px` while the panel is closed (its captures: 350 on
    // the album and menu pages, queue open; 0 on the playlist and the
    // collection, queue closed).
    let queue_open = frame.queue_sidebar.unwrap_or(frame.queue_panel.is_some());
    let mut root = el(SHELL, Some(MARKET), "div")
        .class("has-footer-player is-desktop-app")
        .attr(
            "style",
            format!(
                "--playQueueWidth: {}px;",
                if queue_open { PLAY_QUEUE_WIDTH } else { 0.0 }
            ),
        )
        .at(s.rect);
    if s.fullscreen {
        root = root.class("is-fullscreen");
    }
    if frame.now_playing.is_some() {
        root = root.class("is-now-playing");
    }
    out.push(root);
    // TIDAL 2.46.0's main container (`_hasPlayer_57557c6` with the player
    // bar) holds the title bar, `div._bar_5b9ac59._smallText_a636ed6` (the
    // cotton candy family's `#wimp > div > div > div._mainContainer_
    // 6519c30._hasPlayer_57557c6 > div._bar_5b9ac59._smallText_a636ed6 {
    // backdrop-filter: blur(3px) }`).
    if frame.context_menu.is_some() {
        out.push(el(CONTEXT_MENU_LINE, Some(SHELL), "span").class("context-menu"));
    }
    let mut container = el(MAIN_CONTAINER, Some(SHELL), "div").modules(&["mainContainer"]);
    if has_player {
        container = container.class("_hasPlayer_57557c6");
    }
    container = container.class("enable-scrollbar-styles").at(s.main);
    if s.fullscreen {
        container = container.class("_isFullscreen_75c1ba4");
    }
    out.push(container);
    out.push(
        el(BAR, Some(MAIN_CONTAINER), "div")
            .modules(&["bar"])
            .class("_smallText_a636ed6")
            .at(s.bar),
    );
    // Its menu button comes first, `button._button_8536ec0 > svg`.
    if let Some([button, icon]) = s.bar_menu {
        out.push(
            el(BAR_MENU, Some(BAR), "button")
                .class("_button_8536ec0")
                .at(Some(button)),
        );
        out.push(el(BAR_MENU_ICON, Some(BAR_MENU), "svg").at(Some(icon)));
    }
    // TIDAL's title bar names the app in `div._title_a453dad`.
    out.push(
        el(BAR_TITLE, Some(BAR), "div")
            .modules(&["title"])
            .class("_smallText_a636ed6")
            .text("Tidalfast")
            .at(s.bar_title),
    );
    // The window's buttons end the bar, in `div._controls_7a73a1e`.
    if s.bar_buttons.iter().any(Option::is_some) {
        out.push(el(BAR_CONTROLS, Some(BAR), "div").class("_controls_7a73a1e"));
        for (i, (key, icon_key)) in BAR_BUTTONS.iter().enumerate() {
            let Some([button, icon]) = s.bar_buttons[i] else {
                continue;
            };
            let mut node = el(*key, Some(BAR_CONTROLS), "button");
            if i == 2 {
                node = node.modules(&["closeButton"]);
            }
            out.push(node.class("_button_8536ec0").at(Some(button)));
            out.push(el(*icon_key, Some(key), "svg").at(Some(icon)));
        }
    }
    // TIDAL 2.46.0's fullscreen view, after the main container: always
    // there, covering the window (`position: fixed; inset: 0`) while the
    // view is fullscreen, its `section#nowPlaying` then holding the view's
    // parts ([`now_playing`]).
    let fullscreen_view = s.fullscreen && frame.now_playing.is_some();
    out.push(
        el(NP_FULLSCREEN, Some(SHELL), "section")
            .modules(&["fullscreen"])
            .at(if fullscreen_view { s.rect } else { None }),
    );
    out.push(
        el(NP_FULLSCREEN_VIEW, Some(NP_FULLSCREEN), "section")
            .class("_container_ad3e54e")
            .class("_nowPlaying_5cd5533")
            .id("nowPlaying")
            .test("new-now-playing")
            .at(if fullscreen_view {
                frame.now_playing.as_ref().and_then(|np| np.rect)
            } else {
                None
            }),
    );
    // The docked view: a child of the root, there while closed (hidden)
    // and taken out while the view is fullscreen, as TIDAL 2.46.0 does. That
    // is a change to the root's own children, which Luna's `observe`
    // reports with the root: betterFullscreen waits for
    // `.is-fullscreen.is-now-playing` so. TIDAL puts it after the player
    // bar, which has no lyrics button there; this one stays before the
    // bar, so the first `[data-test^=toggle-lyrics]` is still the view's
    // tab (LangRomanizer).
    // TIDAL 2.47.0 keeps a `div._background_42cea4e` in each section the
    // view's parts are not in (captured).
    if !fullscreen_view {
        out.push(
            el(NP_FULLSCREEN_BACKGROUND, Some(NP_FULLSCREEN_VIEW), "div")
                .class("_background_42cea4e"),
        );
    }
    if frame.now_playing.is_none() {
        out.push(docked_now_playing(None).class("_nowPlayingHidden_7e74506"));
        out.push(el(NP_BACKGROUND, Some(NOW_PLAYING), "div").class("_background_42cea4e"));
    }
    let mut row = el(CONTAINER_ROW, Some(MAIN_CONTAINER), "div")
        .modules(&["containerRow"])
        .at(s.main);
    if has_player {
        row = row.class("_hasPlayer_57557c6");
    }
    if frame.sidebar.width > 0.0 {
        // TIDAL's variables for the sidebar's width, read by the sidebar
        // and by `#main` (a theme that lays the page under the sidebar sets
        // `left: calc(var(--sidebarWidth) * -1)`).
        row = row.attr(
            "style",
            format!(
                "--sidebarWidth: {}px; --collapsedSidebarWidth: {}px;",
                frame.sidebar.width.round(),
                crate::ui::sidebar::RAIL_WIDTH,
            ),
        );
    }
    out.push(row);
    let start = out.len();
    sidebar_with_quality(
        out,
        &frame.sidebar,
        docked_view,
        QualityTier::of(frame.player.as_ref()),
    );
    if frame.under_now_playing {
        // The sidebar's wrapper and aside keep the boxes noted this frame;
        // what they hold was drawn before the view covered it.
        for n in &mut out[start..] {
            if n.key != keys::SIDEBAR && n.key != keys::SIDEBAR_NAV {
                n.rect = None;
            }
        }
    }
    // TIDAL 2.46.0 keeps the header out of `main`: `div._contentArea_` in
    // the row, before `main`'s slot, holds it, and `main` keeps room for it
    // by its top padding. In TIDAL 2.47.0 `_contentArea_` is a `width: 0px`
    // flex wrapper around `#mainHeader`, so its box is the header's rect
    // (`s.header`), not the full main column (as a sibling of `SCROLL_SLOT`,
    // giving it `main_rect` steals un-anchored shapes inside `PAGE` whenever
    // `PAGE` extends beneath a floating player bar).
    out.push(
        el(CONTENT_AREA, Some(CONTAINER_ROW), "div")
            .modules(&["contentArea"])
            .at(s.header),
    );
    out.push(el(CONTENT_AREA_SPACER, Some(CONTENT_AREA), "div"));
    // TIDAL 2.47.0's page box beside the sidebar, under the title bar, is
    // `main`'s slot, `_hasDockedPlayer_` (`_nowPlayingVisible_` over the
    // now-playing view): Tidal TUI labels it `Main` in its `::before`.
    let mut slot = el(SCROLL_SLOT, Some(CONTAINER_ROW), "div")
        .class("_scrollSlot_9510e9e")
        .class("_main_20ab8b1")
        .class("_hasDockedPlayer_b3ed021")
        .at(main_rect(frame));
    if docked_view {
        slot = slot.class("_nowPlayingVisible_b1bf3e8");
    }
    out.push(slot);
    let mut main = el(MAIN, Some(SCROLL_SLOT), "main")
        .id("main")
        .test("main")
        .modules(&["main"])
        .at(main_rect(frame));
    if let Some(name) = frame
        .page
        .as_ref()
        .and_then(|p| p.page_id.as_deref())
        .and_then(page_test_name)
    {
        main = main.attr("data-test-page-name", name.to_string());
    }
    main.scroll = frame.main_scroll;
    out.push(main);
    out.push(
        el(MUSIC_ASSISTANT, Some(CONTAINER_ROW), "div").class("_musicAssistantWrapper_8ef6e77"),
    );
    let mut header = el(HEADER, Some(CONTENT_AREA), "div")
        .id("mainHeader")
        .test("main-layout-header")
        .class("_header_3fe665f")
        .modules(&["solidHeader"])
        .at(s.header);
    if !s.fullscreen {
        header = header.class("_newPlayerEnabled_9fcbb36");
    }
    if docked_view {
        header = header.class("_nowPlayingVisible_03bf437");
    }
    if frame.main_scroll.is_some_and(|[top, _]| top > 0.5) {
        header = header.class("_scrolled_38d655a");
    }
    out.push(header);
    out.push(
        el(HEADER_BAR, Some(HEADER), "div")
            .class("_container_cb5cbe4")
            .test("header")
            .at(s.header),
    );
    out.push(el(HEADER_LOGO, Some(HEADER_BAR), "a").class("_logo_be7e755 _logoVisible_8b04f1c"));
    // TIDAL 2.46.0's `div._container_bb78f1d[data-test=navigation-arrows]`
    // (the cotton candy family's `[class="_container_bb78f1d"] {
    // transform: translateY(-7em) }` lifts it out of the window).
    out.push(
        el(NAV_ARROWS, Some(HEADER_BAR), "div")
            .test("navigation-arrows")
            .class("_container_bb78f1d")
            .at(s.nav_arrows),
    );
    // Its two 32-point buttons, 2 in and 2 apart (Abyss Neptune's
    // `[data-test="navigation-arrows"] > button` light boxes, grey when
    // `:disabled`), `button._button_6808704` in TIDAL 2.46.0, "Back" and
    // "Next" (captured).
    for (i, (key, label)) in [(NAV_BACK, "Back"), (NAV_FORWARD, "Next")]
        .into_iter()
        .enumerate()
    {
        let mut button = el(key, Some(NAV_ARROWS), "button")
            .class("_button_6808704")
            .attr("aria-label", label)
            .at(s
                .nav_arrows
                .map(|[x, y, _, _]| [x + 2.0 + i as f32 * 34.0, y + 2.0, 32.0, 32.0]));
        if s.nav_disabled[i] {
            button = button.attr("disabled", "");
        }
        out.push(button);
        // Its arrow, TIDAL 2.47.0's market icon (captured).
        out.push(
            el(format!("{key}:icon"), Some(key), "svg")
                .attr("role", "img")
                .class("_marketIcon_1664p_1 _singleColor_1664p_6 _small_1664p_11"),
        );
    }
    out.push(
        el(SEARCH, Some(HEADER_BAR), "div")
            .test("search-popover-container")
            .class("_container_5116191 _isLoggedIn_9399dce")
            .modules(&["searchPopoverContainer", "searchFieldWithPopover"])
            .at(s.search),
    );
    out.push(
        el(SEARCH_FIELD, Some(SEARCH), "div")
            .attr("data-type", "search-field")
            .class("_container_f1be359")
            .class("searchFieldWithinSearchFieldWithPopover")
            .modules(&["searchField"])
            .at(s.search),
    );
    // The magnifier before it, TIDAL 2.47.0's market icon (captured).
    out.push(
        el(SEARCH_ICON, Some(SEARCH_FIELD), "svg")
            .attr("role", "img")
            .class("_marketIcon_1664p_1 _searchIcon_4f33772 _singleColor_1664p_6 _small_1664p_11"),
    );
    // TIDAL 2.46.0's input is `input._searchField_4b7fbda`, 2 points inside
    // the pill top and bottom (its `padding: 2px 0`): a theme's
    // `[class*="_searchField_"]` fill lies on both (Blur's pill is two
    // layers of its white there).
    out.push(
        el(SEARCH_INPUT, Some(SEARCH_FIELD), "input")
            .attr("type", "search")
            .attr("autocomplete", "off")
            .test("search-popover-search-field")
            .attr("data-type", "search-field__input")
            .attr("aria-label", "Search")
            .attr("data-trigger-search", "true")
            .attr("placeholder", "Search")
            .class("_searchField_4b7fbda")
            .value(s.search_text.clone())
            .at(s.search.map(|[x, y, w, h]| {
                let inset = (h / 2.0).min(2.0);
                [x, y + inset, w, h - 2.0 * inset]
            })),
    );
    if let Some(popover) = s.search_popover {
        out.push(
            el(SEARCH_POPOVER, Some(SEARCH), "div")
                .test("query-suggestions")
                .modules(&["popover", "searchPopover", "querySuggestions"])
                .at(Some(popover)),
        );
    }
    // TIDAL 2.46.0's account button (captured): `div._buttonContainer_
    // d207640 > button[data-test=header-profile-menu-button]._headerButton_
    // 6ea2754._profileMenuButton_c237480._enabled_d9eea2a > img.
    // _artworkImage_5bde5a4._profilePicture_1786ea0`. No class there starts
    // `_profilePicture_`, so rules for `[class^="_profilePicture_"]`
    // (Avatar's) reach nothing in the header, as in TIDAL; rules for
    // TIDAL's class reach the picture.
    out.push(
        el(PROFILE_CONTAINER, Some(HEADER_BAR), "div")
            .class("_buttonContainer_d207640")
            .at(s.profile),
    );
    let mut profile_btn = el(PROFILE, Some(PROFILE_CONTAINER), "button")
        .class("_headerButton_6ea2754")
        .class("_profileMenuButton_c237480")
        .class("_enabled_d9eea2a");
    if s.settings_menu_button {
        profile_btn = profile_btn
            .class("_settingsMenuButton_eeb5de2")
            .test("header-settings-menu-button")
            .attr("aria-label", "Settings");
    } else {
        profile_btn = profile_btn
            .test("header-profile-menu-button")
            .attr("aria-label", "Show options");
    }
    out.push(profile_btn.at(s.profile));
    let mut picture = el(PROFILE_IMG, Some(PROFILE), "img")
        .class("_artworkImage_5bde5a4")
        .class("_profilePicture_1786ea0")
        .at(s.profile);
    if let Some(src) = &s.profile_src {
        picture = picture.attr("src", src.clone());
    }
    out.push(picture);
    // TIDAL 2.46.0's `main` holds its scroll sentinel before the page's
    // content (captured), so `div.mainContent` is its second child: a
    // theme's `div:nth-child(1) > div > div` (the cotton candy family's
    // `{ border-style: none }` for the song rows' lines) reaches neither
    // the page's boxes nor the list panel there.
    out.push(
        el(MAIN_SENTINEL, Some(MAIN), "div")
            .class("_scrollSentinel_a7a9ac2")
            .attr("aria-hidden", "true"),
    );
    out.push(
        el(MAIN_CONTENT, Some(MAIN), "div")
            .class("mainContent")
            .at(main_rect(frame)),
    );
}

/// The page area: the main container minus the sidebar.
fn main_rect(frame: &Frame) -> Option<Rect> {
    let main = frame.shell.main?;
    match frame.sidebar.rect {
        Some(side) if side[2] < main[2] => {
            let right = side[0] + side[2];
            Some([right, main[1], main[0] + main[2] - right, main[3]])
        }
        _ => Some(main),
    }
}

/// The width of TIDAL's expanded sidebar, in its inline style.
const TIDAL_SIDEBAR_WIDTH: f32 = 240.0;
/// TIDAL's `--playQueueWidth` while the play queue is open: its panel's
/// wrapper, 350 points (TIDAL 2.46.0 and 2.47.0 on `div.has-footer-player`;
/// `0px` while the queue is closed, which the cotton candy singles'
/// collection grid, `calc(100.2% - var(--playQueueWidth) * .85)`, shows
/// 1474.9 of 1472 points wide in TIDAL's collection capture).
/// The size TIDAL 2.47.0's own script writes inline on an icon button
/// that is not a circle (`button._notCircleIcon_dad7d82`, `style: {height,
/// width}` from its size, 40 by default): a theme's ordinary width or
/// height loses there, an `!important` one wins. Captured 40 by 40 on song
/// rows and shortcut tiles.
const ICON_BUTTON_SIZE: &str = "height: 40px; width: 40px;";
/// The same in a credits card's header (captured 24 by 24).
const CREDITS_ICON_BUTTON_SIZE: &str = "height: 24px; width: 24px;";
/// The same in a search result's or the queue's hover controls (captured
/// 16 by 16 there).
const SMALL_ICON_BUTTON_SIZE: &str = "height: 16px; width: 16px;";
const PLAY_QUEUE_WIDTH: f32 = crate::ui::theme_layout::QUEUE_WRAPPER_WIDTH;

/// The sidebar; `docked_view`: the docked now-playing view is open, which
/// TIDAL 2.46.0 marks on the wrapper (`_nowPlayingVisible_03bf437`).
/// The sidebar's header as TIDAL 2.47.0 has it (captured), the aside's
/// first child: `div._header_82e98d0 > div._logoWrapper_0d415bd >
/// button._logoButton_50502fc[data-test=sidebar-logo] > span._versionBadge_,
/// svg._expandIcon_`, then `button._collapseButton_1c3c5e5
/// [data-test=sidebar-collapse] > svg`, with the mark's and the arrow's
/// boxes as drawn.
fn sidebar_header(out: &mut Vec<HostNode>, side: &Sidebar) {
    use keys::*;
    let [logo, collapse] = side.header;
    let span = [logo, collapse].into_iter().flatten().reduce(union);
    out.push(
        el(SIDEBAR_HEADER, Some(SIDEBAR_NAV), "div")
            .class("_header_82e98d0")
            .at(span),
    );
    let part = |name: &str| format!("{SIDEBAR_HEADER}:{name}");
    out.push(
        el(part("logo-wrapper"), Some(SIDEBAR_HEADER), "div")
            .class("_logoWrapper_0d415bd")
            .at(logo),
    );
    out.push(
        el(SIDEBAR_LOGO, Some(&part("logo-wrapper")), "button")
            .class("_logoButton_50502fc")
            .test("sidebar-logo")
            .attr("type", "button")
            .at(logo),
    );
    out.push(
        el(part("badge"), Some(SIDEBAR_LOGO), "span")
            .class("_versionBadge_9689d63 _typeProd_485d2e8")
            .at(logo),
    );
    // The mark itself, the badge's `svg._logoIcon_d04088f._logoIcon_895f95f`.
    out.push(
        el(part("logo-icon"), Some(&part("badge")), "svg")
            .class("_logoIcon_d04088f _logoIcon_895f95f")
            .at(logo),
    );
    out.push(
        el(part("expand-icon"), Some(SIDEBAR_LOGO), "svg")
            .class("_icon_77f3f89 _expandIcon_66ba3b9"),
    );
    out.push(
        el(SIDEBAR_COLLAPSE, Some(SIDEBAR_HEADER), "button")
            .class("_collapseButton_1c3c5e5")
            .test("sidebar-collapse")
            .attr("type", "button")
            .at(collapse),
    );
    out.push(
        el(part("collapse-icon"), Some(SIDEBAR_COLLAPSE), "svg")
            .class("_icon_77f3f89")
            .at(collapse),
    );
}

pub fn sidebar(out: &mut Vec<HostNode>, side: &Sidebar, docked_view: bool) {
    sidebar_with_quality(out, side, docked_view, QualityTier::High);
}

fn sidebar_with_quality(
    out: &mut Vec<HostNode>,
    side: &Sidebar,
    docked_view: bool,
    tier: QualityTier,
) {
    use keys::*;
    // TIDAL's wrapper and the navigation `aside` in it are two elements:
    // themes style them apart (`[class*=_sidebarWrapper_]` glass,
    // `[aria-label="Navigation sidebar"]` see-through, the wrapper's
    // `> *` faded), and plugins look the aside up by id and label.
    let mut node = el(SIDEBAR, Some(CONTAINER_ROW), "div")
        .modules(&["sidebarWrapper"])
        .test("main-layout-sidebar-wrapper")
        .at(side.rect);
    if side.width > 0.0 {
        // TIDAL's wrapper is a fixed 240 wide when expanded (it cannot be
        // dragged); the rail is its own width.
        let width = if side.collapsed {
            side.width.round()
        } else {
            TIDAL_SIDEBAR_WIDTH
        };
        node = node.attr("style", format!("width: {width}px;"));
    }
    if side.collapsed {
        node = node.class("_isCollapsed_4fb92c6");
    }
    if docked_view {
        node = node.class("_nowPlayingVisible_03bf437");
    }
    out.push(node);
    out.push(
        el(SIDEBAR_NAV, Some(SIDEBAR), "aside")
            .id("sidebar")
            .modules(&["sidebar", "newSidebar"])
            .attr("aria-label", "Navigation sidebar")
            .at(side.rect),
    );
    sidebar_header(out, side);
    // TIDAL's box round the navigation rows, `div#sidebar-content.
    // _fixedNavigation_00842ee` (Tidal TUI labels it `Tabs` at its corner;
    // the cotton candy family's `[class="_fixedNavigation_00842ee"] {
    // transform: translateY(-.5em) }` lifts the rows): their bounds, none
    // while they are not drawn (the now-playing view covering the window).
    let union = |a: Rect, b: Rect| {
        let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
        let (x1, y1) = (
            (a[0] + a[2]).max(b[0] + b[2]),
            (a[1] + a[3]).max(b[1] + b[3]),
        );
        [x0, y0, x1 - x0, y1 - y0]
    };
    let nav = side.items.iter().filter_map(|i| i.rect).reduce(union);
    out.push(
        el(SIDEBAR_CONTENT, Some(SIDEBAR_NAV), "div")
            .id("sidebar-content")
            .modules(&["fixedNavigation"])
            .at(nav),
    );
    for item in &side.items {
        // TIDAL's Collection entry is a button; the rest are links.
        let collection = item.test == "sidebar-collection-menu";
        let tag = if collection { "button" } else { "a" };
        // TIDAL wraps the Collection entry in `div._collectionWrapper_`
        // (AltPlay inserts its link after `button[...collection-menu]`'s
        // parent).
        if collection {
            out.push(
                el(COLLECTION_WRAPPER, Some(FIXED_NAV), "div")
                    .modules(&["collectionWrapper"])
                    .at(item.rect),
            );
        }
        let parent = if collection {
            COLLECTION_WRAPPER
        } else {
            FIXED_NAV
        };
        let mut node = el(keys::sidebar_item(&item.test), Some(parent), tag)
            // TIDAL 2.43.2's navigation rows are `_navigationItem_` (the
            // cotton candy family, Solo). Its older `_sidebarItem_` is
            // gone, so rules for it (Abyss Neptune's grey labels, Tidal
            // Light's hover) reach nothing in TIDAL.
            .modules(&["navigationItem"])
            .test(item.test.clone())
            .at(item.rect);
        if item.selected {
            // `selected` is too generic a module for a theme's class to
            // match whatever its hash: the navigation row's is TIDAL's own,
            // and the row's class list is TIDAL's exactly (TIDAL 2.46.0:
            // `_navigationItem_4e9deae _selected_29027d1`), which the cotton
            // candy family names whole (`[class="_navigationItem_4e9deae
            // _selected_29027d1"] { ._icon_77f3f89 { fill } }`).
            node = node.class("_selected_29027d1");
            // A link's mark; the Collection button has none (captured), and
            // a theme's `[aria-current="page"]` box does not reach it.
            if !collection {
                node = node.attr("aria-current", "page");
            }
        }
        if let Some(href) = &item.href {
            node = node.attr("href", href.clone());
        }
        out.push(node);
        // The row's icon, before its words, as TIDAL 2.46.0 marks them up
        // (captured: `svg._icon_77f3f89._icon_b8b52c1` and `span.
        // _marketText_1lyag_1._semibold20_1lyag_246._title_f46b277`): rules
        // for TIDAL's icons (the cotton candy family's nested
        // `._navigationItem_ { ._icon_77f3f89 { fill } }`) reach them.
        out.push(
            el(
                keys::sidebar_item_icon(&item.test),
                Some(&keys::sidebar_item(&item.test)),
                "svg",
            )
            .class("_icon_77f3f89 _icon_b8b52c1"),
        );
        // In the narrowed sidebar TIDAL 2.46.0 keeps the rows and hides
        // their words (`_hidden_7634c40`, `opacity: 0` in its sheet).
        let title = if side.collapsed {
            "_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277 _hidden_7634c40"
        } else {
            "_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277"
        };
        out.push(
            el(
                keys::sidebar_item_label(&item.test),
                Some(&keys::sidebar_item(&item.test)),
                "span",
            )
            .class(title)
            // The row's words are this span's text, as in TIDAL 2.46.0:
            // what reads or hides the span reads or hides the words.
            .text(item.label.clone())
            // The words' box, after the 24-point icon box and its gap.
            .at(item
                .rect
                .map(|[x, y, w, h]| [x + 40.0, y, (w - 40.0).max(0.0), h])),
        );
        // The Feed row's counter after its words, as TIDAL 2.46.0 marks it
        // up (captured: `span._marketText_1lyag_1._paragraph10_1lyag_156
        // ._badgeCounter_bd84d2f[data-test=feed-counter]`, with
        // `_collapsed_f4061d3` in the narrowed sidebar), the number its
        // text: TIDAL renders nothing at 0, and neither does this.
        if item.test == "sidebar-feed"
            && let Some(counter) = &side.feed_counter
        {
            let mut node = el(
                keys::FEED_COUNTER,
                Some(&keys::sidebar_item(&item.test)),
                "span",
            )
            .class("_marketText_1lyag_1 _paragraph10_1lyag_156 _badgeCounter_bd84d2f");
            if side.collapsed {
                node = node.class("_collapsed_f4061d3");
            }
            out.push(
                node.test("feed-counter")
                    .text(counter.text.clone())
                    .at(counter.rect),
            );
        }
        // Collection opens its menu: TIDAL's `svg._icon_77f3f89._icon_b8b52c1
        // ._arrowRight_f57b400`, an icon like the row's (with
        // `_visuallyHidden_ac6ece2` in the narrowed sidebar).
        if item.test == "sidebar-collection-menu" {
            if side.collection.is_none() {
                collection_submenu(out, side);
            }
            let arrow = if side.collapsed {
                "_icon_77f3f89 _icon_b8b52c1 _arrowRight_f57b400 _visuallyHidden_ac6ece2"
            } else {
                "_icon_77f3f89 _icon_b8b52c1 _arrowRight_f57b400"
            };
            out.push(
                el(
                    keys::sidebar_item_arrow(&item.test),
                    Some(&keys::sidebar_item(&item.test)),
                    "svg",
                )
                .class(arrow)
                // 16 points, centred 16 in from the row's right end.
                .at(item
                    .rect
                    .map(|[x, y, w, h]| [x + w - 24.0, y + h / 2.0 - 8.0, 16.0, 16.0])),
            );
        }
    }
    // The playlists' section, its heading and rows (their bounds).
    let list = side
        .heading
        .into_iter()
        .chain(side.rows.iter().filter_map(|(r, _)| *r))
        .reduce(union);
    out.push(
        el(LIST_SECTION, Some(SIDEBAR_NAV), "div")
            .class("_listSection_26d6dae")
            .at(list),
    );
    out.push(
        el(LIST_CONTAINER, Some(LIST_SECTION), "div")
            .class("_container_4454af7")
            .at(list),
    );
    out.push(
        el(LIST_SCROLL, Some(LIST_CONTAINER), "div")
            .class("_scrollableContent_4035207")
            .at(list),
    );
    out.push(el(LIST_INNER, Some(LIST_SCROLL), "div").at(list));
    if let Some(section) = &side.collection {
        collection_section(out, section, side.collapsed);
    }
    if let Some(rect) = side.heading {
        // Exactly TIDAL's class: the cotton candy family names it as
        // `[class="_sectionHeader_ca54638"]`.
        out.push(
            el(LIB_HEADING, Some(LIST_INNER), "div")
                .class("_sectionHeader_ca54638")
                .at(side.heading_box.or(Some(rect))),
        );
        out.push(
            el(LIB_HEADING_TITLE, Some(LIB_HEADING), "span")
                .class("_titleText_1d0e44e")
                .class("_medium20_1lyag_192")
                .class("_marketText_1lyag_1")
                .text("All playlists")
                .at(Some(rect)),
        );
        // The "+" and sort buttons beside it in TIDAL 2.47.0's `div.
        // _action_52b79ab` (captured): `button[data-test=create-folder-or-
        // playlist]._actionButton_cc5dee6 > svg._icon_77f3f89._icon_46e8aba`
        // and `button._actionButton_94d13f9._sortButton_38442a7 > svg.
        // _marketIcon_1664p_1._icon_797d521`, each 16 points. The sort icon
        // keeps 2.46.0's `_icon_77f3f89` too (Tidal Light colours it so).
        let [create, sort] = side.heading_buttons;
        out.push(
            el(LIB_ACTION, Some(LIB_HEADING), "div")
                .class("_action_52b79ab")
                .at(create.into_iter().chain(sort).reduce(union)),
        );
        out.push(
            el(LIB_CREATE, Some(LIB_ACTION), "button")
                .test("create-folder-or-playlist")
                .class("_actionButton_cc5dee6")
                .attr("aria-label", "Create a playlist")
                .at(create),
        );
        out.push(
            el(LIB_CREATE_ICON, Some(LIB_CREATE), "svg")
                .modules(&["icon"])
                .class("_icon_46e8aba")
                .at(create),
        );
        out.push(
            el(LIB_SORT, Some(LIB_ACTION), "button")
                .class("_actionButton_94d13f9")
                .class("_sortButton_38442a7")
                .test("folders-playlists-sort-menu")
                .attr("aria-label", "Sort playlists")
                .at(sort),
        );
        out.push(
            el(LIB_SORT_ICON, Some(LIB_SORT), "svg")
                .attr("role", "img")
                .class("_marketIcon_1664p_1")
                .class("_icon_797d521")
                .class("_singleColor_1664p_6")
                .class("_small_1664p_11")
                .modules(&["icon"])
                .at(sort),
        );
    }
    out.push(
        el(LIB_NAV, Some(LIST_INNER), "nav")
            .attr("aria-label", "Playlists")
            .test("sidebar-scrollable-nav")
            .at(side.rows.iter().filter_map(|(r, _)| *r).reduce(union)),
    );
    // Each row's art is the row's first child in TIDAL 2.46.0 (`a.
    // _contentItem_ > div._thumbnail_f82abfa > img._artworkImage_5bde5a4`),
    // so a theme's rules for the open or hovered row's art reach it (the
    // cotton candy family's `._contentItem_684cbbe._selected_ae83ba5 {
    // ._thumbnail_f82abfa img { filter: none } }` leaves it untinted). The
    // art goes in the row it is drawn in; art drawn outside every row stays
    // in the sidebar's content.
    let inside = |art: &Option<Rect>, row: &Option<Rect>| match (art, row) {
        (Some([x, y, w, h]), Some([rx, ry, rw, rh])) => {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            cx >= *rx && cx <= rx + rw && cy >= *ry && cy <= ry + rh
        }
        _ => false,
    };
    let home: Vec<Option<usize>> = side
        .thumbs
        .iter()
        .map(|art| side.rows.iter().position(|(row, _)| inside(art, row)))
        .collect();
    let thumb = |out: &mut Vec<HostNode>, j: usize, parent: &str| {
        out.push(
            el(keys::thumb(j), Some(parent), "div")
                .class("_thumbnail_f82abfa")
                .at(side.thumbs[j]),
        );
        out.push(
            el(keys::thumb_img(j), Some(&keys::thumb(j)), "img")
                .class("_artworkImage_5bde5a4")
                .at(side.thumbs[j]),
        );
        // The play button TIDAL shows over the picture under the pointer
        // (2.47.0, in its records): `div._overlay_aab3645 >
        // button._playButton_eb70a43`, titled Play. Tidalfast draws none.
        let overlay = format!("{}:overlay", keys::thumb(j));
        out.push(
            el(overlay.clone(), Some(&keys::thumb(j)), "div")
                .class("_overlay_aab3645")
                .at(side.thumbs[j]),
        );
        out.push(
            el(format!("{overlay}:play"), Some(&overlay), "button")
                .class("_playButton_eb70a43")
                .attr("aria-label", "Play")
                .attr("title", "Play")
                .attr("type", "button"),
        );
        out.push(
            el(
                format!("{overlay}:play:icon"),
                Some(&format!("{overlay}:play")),
                "svg",
            )
            .class("_icon_77f3f89 _playIcon_9cb789e"),
        );
    };
    for (i, (rect, selected)) in side.rows.iter().enumerate() {
        // A link in TIDAL (`a[href*='/playlist/']`): Black Glow's `a,
        // button { background: none }` clears the selected row's pill.
        let mut node = el(keys::lib_row(i), Some(LIB_NAV), "a")
            .modules(&["contentItem"])
            .at(*rect);
        if *selected {
            // TIDAL 2.46.0's open playlist is `_contentItem_684cbbe
            // _selected_ae83ba5` exactly, which the cotton candy family
            // names whole (`[class="_contentItem_684cbbe _selected_ae83ba5"]
            // { padding-bottom: 6px }`).
            node = node.class("_selected_ae83ba5");
        }
        out.push(node);
        // TIDAL's words in the row, which themes colour by their market
        // text classes (`#sidebar ._marketText_1lyag_1._medium20_1lyag_192`,
        // `._marketText_1lyag_1._text20_1lyag_291`, Tidal Light's
        // `._textContent_462c76e ._title_8b245d1`).
        let row = keys::lib_row(i);
        for j in (0..side.thumbs.len()).filter(|j| home[*j] == Some(i)) {
            thumb(out, j, &row);
        }
        // The words' column and its two lines have their own boxes, as
        // TIDAL's flex column beside the art lays them out.
        let text = side.row_text.get(i).copied().flatten();
        let column = text
            .map(|(t, s)| {
                let (x, y) = (t[0].min(s[0]), t[1].min(s[1]));
                let right = (t[0] + t[2]).max(s[0] + s[2]);
                let bottom = (t[1] + t[3]).max(s[1] + s[3]);
                Some([x, y, right - x, bottom - y])
            })
            .unwrap_or(*rect);
        let words = keys::lib_row_words(i);
        out.push(
            el(words.clone(), Some(&row), "div")
                .class("_textContent_462c76e")
                .at(column),
        );
        // TIDAL 2.46.0's names carry no `_textWhite_` class (2.43's did):
        // a theme's rule naming it leaves them alone there.
        let mut title = el(keys::lib_row_title(i), Some(&words), "span")
            .class("_marketText_1lyag_1")
            .class("_medium20_1lyag_192");
        if side.playing == Some(i) {
            // TIDAL 2.48.0 marks the playing playlist's name with the
            // playing song's quality (`_qualityMax_749cef8` for Max,
            // `_qualityHigh_39ef787` for lossless, plain for lossy), whose
            // rule keeps TIDAL's yellow/teal over a catch-all `* { color }`.
            if let Some(cls) = tier.sidebar_class() {
                title = title.class(cls);
            }
        }
        if let Some((name, _)) = side.row_words.get(i).filter(|(name, _)| !name.is_empty()) {
            title = title.text(name.clone());
        }
        out.push(
            title
                .class("_title_8b245d1")
                .at(text.map_or(*rect, |(t, _)| Some(t))),
        );
        // The second line is a paragraph of market text: TidalCustomTheme's
        // `[class^="_marketText_"][class*="_paragraph"]` makes it its blue
        // `#6f9bfb` in TIDAL. Not `_paragraph20_`: Cotton Candy Nights'
        // rule for that leaves TIDAL's second lines alone.
        let mut subtitle = el(keys::lib_row_subtitle(i), Some(&words), "span")
            .class("_marketText_1lyag_1")
            .class("_paragraph10_1lyag_156")
            .class("_text20_1lyag_291")
            .class("_subtitle_c0fd197")
            .at(text.map_or(*rect, |(_, s)| Some(s)));
        if let Some((_, second)) = side.row_words.get(i).filter(|(_, s)| !s.is_empty()) {
            subtitle = subtitle.text(second.clone());
        }
        out.push(subtitle);
    }
    for j in (0..side.thumbs.len()).filter(|j| home[*j].is_none()) {
        thumb(out, j, LIB_NAV);
    }
    // TIDAL's market text as the theme's rules colour it in the sidebar
    // (Tidal Light's `._marketText_1lyag_1 { color: var(--text-default) }`
    // makes the panel's words black), after the content so no structural
    // selector of the rows counts it.
    out.push(
        el(SIDEBAR_ROLES, Some(SIDEBAR_NAV), "div")
            .attr("aria-hidden", "true")
            .stand_in(),
    );
    out.push(el(SIDEBAR_TEXT, Some(SIDEBAR_ROLES), "span").class("_marketText_1lyag_1"));
    out.push(
        el(SIDEBAR_SECONDARY, Some(SIDEBAR_ROLES), "span")
            .class("_subtitle_c0fd197")
            .class("_text20_1lyag_291")
            .class("_paragraph10_1lyag_156")
            .class("_marketText_1lyag_1"),
    );
}

pub fn page_root(out: &mut Vec<HostNode>, page: &Page) {
    use keys::*;
    // TIDAL 2.46.0's collection pages (captured): the page is
    // `div._defaultStyles_a1b9da9._container_d43f21d[data-type=page]
    // [data-test=page-title-container]`, its first child `div._header_ >
    // h1.wave-text-headline-bold._title_d3f5c62` (LuckyLP puts its shuffle
    // after that `h1`, in the header).
    let collection = page
        .page_id
        .as_deref()
        .is_some_and(|id| id.starts_with("mycollection_"));
    let mut node = if collection {
        el(PAGE, Some(MAIN_CONTENT), "div")
            .class("_defaultStyles_a1b9da9")
            .class("_container_d43f21d")
            .attr("data-type", "page")
    } else {
        el(PAGE, Some(MAIN_CONTENT), "div").modules(&["page"])
    }
    .at(page.rect);
    if page.feed {
        node = node.class("_feed_412931c");
    }
    // An artist's page box (TIDAL 2.47.0, captured:
    // `div[data-test=artist-profile]._page_a286c2a._theme_4041340`).
    if page.page_id.as_deref() == Some("artist") {
        node = node.test("artist-profile").class("_theme_4041340");
    }
    if let Some(id) = &page.page_id {
        node = node.attr("data-track--page-id", id.clone());
    }
    if let Some(test) = &page.test {
        node = node.test(test.clone());
    } else if collection {
        node = node.test("page-title-container");
    }
    // TIDAL 2.47.0's page boxes (captured): an album's, a mix's and
    // Explore's `div[data-type=page]`, a playlist's `div[data-test=
    // playlist-page]`, home's feed `[data-test=home-page-feed]`.
    match page.page_id.as_deref() {
        Some("album" | "mix" | "explore" | "view") => node = node.attr("data-type", "page"),
        Some("playlist") if page.test.is_none() => node = node.test("playlist-page"),
        Some("home") if page.test.is_none() => node = node.test("home-page-feed"),
        Some("your_uploads") if page.test.is_none() => node = node.test("your-uploads-page"),
        Some("studio") if page.test.is_none() => node = node.test("studio-page"),
        Some("studio_stats") if page.test.is_none() => node = node.test("studio-stats-page"),
        _ => {}
    }
    if page.feed {
        // Home's own title, before its feed; TIDAL's CSS shows it only in a
        // narrow window, so it has no box here (korean-translation
        // translates it all the same).
        out.push(el(HOME_HEADER, Some(MAIN_CONTENT), "div").class("_pageHeader_1d2b3ad"));
        out.push(
            el(HOME_TITLE, Some(HOME_HEADER), "h1")
                .class("wave-text-headline-bold")
                .class("_title_2d8da11")
                .attr("data-wave-color", "textDefault")
                .text("Home"),
        );
    }
    if let Some(settings) = &page.settings {
        // TIDAL 2.47.0's settings page is the main content's box itself.
        out.push(
            el(PAGE, Some(MAIN_CONTENT), "div")
                .class("_container_9884061")
                .test("settings-page")
                .attr("data-track--page-id", "settings")
                .at(settings.column.or(page.rect)),
        );
        settings_nodes(out, settings);
        if let Some(editor) = &page.profile_editor {
            profile_editor_nodes(out, PAGE, editor);
        }
        return;
    }
    if let Some(studio) = &page.studio {
        studio_nodes(out, studio, page.rect);
        if let Some(editor) = &page.profile_editor {
            profile_editor_nodes(out, STUDIO_PAGE, editor);
        }
        return;
    }
    if let Some(stats) = &page.studio_stats {
        studio_stats_nodes(out, stats, page.rect);
        return;
    }
    if let Some(uploads) = &page.uploads {
        uploads_nodes(out, uploads, page.rect);
        return;
    }
    if let Some(blocked) = &page.blocked {
        blocked_nodes(out, blocked, page.rect);
        return;
    }
    out.push(node);
    // An album's credits page has the album's header (TIDAL 2.47.0,
    // captured): its markup is the album page's.
    let credits_page = page.page_id.as_deref() == Some("album_credits");
    let header_id = if credits_page {
        Some("album")
    } else {
        page.page_id.as_deref()
    };
    // TIDAL 2.47.0 lays an album's header in its `ALBUM_HEADER` module,
    // the page's first, whose bottom margin (`var(--pageBottomMargin)`,
    // 48) lies between the header and the songs' module: Tidalify's
    // `._defaultStyles_a1b9da9 { margin-bottom: 65px }` moves the songs 17
    // down. Its box is the header box's, set once that is laid out below.
    // The credits page has no module: its `div.content-header.
    // _creditsPage_69809ea` is the page's child.
    let header_module = header_id == Some("album")
        && (page.data.is_some()
            || page.meta.is_some()
            || page.hero.is_some()
            || page.play.is_some()
            || page.shuffle.is_some()
            || !page.actions.is_empty());
    if header_module && credits_page {
        out.push(
            el(keys::PAGE_CONTENT_HEADER, Some(PAGE), "div")
                .class("content-header")
                .class("_creditsPage_69809ea"),
        );
    } else if header_module {
        out.push(
            el(keys::PAGE_HEADER_MODULE, Some(PAGE), "div")
                .class("tidal-ui__occlusion")
                .class("ALBUM_HEADER")
                .class("_defaultStyles_a1b9da9")
                .class("_occlusion_de6b9d3")
                .test("occluded-module")
                .attr("data-test-module-type", "ALBUM_HEADER")
                .attr("data-type", "module"),
        );
        out.push(
            el(
                keys::PAGE_CONTENT_HEADER,
                Some(keys::PAGE_HEADER_MODULE),
                "div",
            )
            .class("content-header"),
        );
    }
    if page.feed && !page.vibe_tabs.is_empty() {
        let span = page.vibe_tabs.iter().filter_map(|t| t.rect).reduce(union);
        out.push(
            el(VIBE_SWITCHER, Some(PAGE), "div")
                .class("_vibeSwitcher_2728673")
                .at(span),
        );
        out.push(
            el(VIBE_TABS, Some(VIBE_SWITCHER), "div")
                .class("_marketPagingTabList_mibfb_1")
                .class("_small_mibfb_19")
                .attr("role", "tablist")
                .at(span),
        );
        for tab in &page.vibe_tabs {
            let mut node = el(vibe_tab(&tab.name), Some(VIBE_TABS), "div")
                .test(format!("vibe-tab-{}", tab.name))
                .class("_marketPagingTab_wl3o7_1")
                .class("_small_wl3o7_73");
            if tab.selected {
                node = node.class("_selected_wl3o7_125");
            }
            out.push(node.at(tab.rect));
            out.push(
                el(
                    vibe_tab_button(&tab.name),
                    Some(&vibe_tab(&tab.name)),
                    "button",
                )
                .class("_button_wl3o7_17")
                .attr("type", "button")
                .attr("role", "tab")
                .attr("aria-selected", if tab.selected { "true" } else { "false" })
                .text(tab.label.clone())
                .at(tab.rect),
            );
        }
    }
    if collection && let Some(title) = &page.title {
        out.push(el(PAGE_TITLE_HEADER, Some(PAGE), "div").class("_header_d2e600f"));
        out.push(
            el(PAGE_TITLE, Some(PAGE_TITLE_HEADER), "h1")
                .class("wave-text-headline-bold")
                .class("_title_d3f5c62")
                .attr("data-wave-color", "textDefault")
                .text(title.clone())
                .at(page.title_rect),
        );
    }
    if let Some(rect) = page.list_panel {
        // TIDAL 2.46.0 wraps an album's list in its `ALBUM_ITEMS` module and
        // a playlist's in `div._items_8615603`, each round the list's
        // `div._tableContainer_556e9aa[data-test=media-table]`; other
        // lists keep the `TRACK_LIST` module of earlier captures.
        let module = |name: &'static str| {
            el(LIST_PANEL, Some(PAGE), "div")
                .class("is-intersecting")
                .class("_occlusion_de6b9d3")
                .class("_defaultStyles_a1b9da9")
                .class(name)
                .class("tidal-ui__occlusion")
        };
        let panel = match page.page_id.as_deref() {
            Some("playlist") => el(LIST_PANEL, Some(PAGE), "div").class("_items_8615603"),
            // The Tracks page's `div._myTracks_cf06933` holds the filter
            // and the media table (TIDAL 2.47.0, captured).
            Some("mycollection_tracks") => {
                el(LIST_PANEL, Some(PAGE), "div").class("_myTracks_cf06933")
            }
            Some("album") => module("ALBUM_ITEMS")
                .test("occluded-module")
                .attr("data-test-module-type", "ALBUM_ITEMS"),
            _ => module("TRACK_LIST"),
        };
        let tracks = page.page_id.as_deref() == Some("mycollection_tracks");
        let held = match &page.filter {
            Some(filter) if tracks => filter.rect.map_or(rect, |f| union(f, rect)),
            _ => rect,
        };
        out.push(panel.at(Some(held)));
        let mut inner = el(LIST_PANEL_INNER, Some(LIST_PANEL), "div");
        if matches!(
            page.page_id.as_deref(),
            Some("album" | "playlist" | "mycollection_tracks")
        ) {
            inner = inner
                .class("_tableContainer_556e9aa")
                .test("media-table")
                .attr("data-type", "media-table");
        }
        out.push(inner.at(Some(rect)));
    }
    if let Some(rect) = page.artist_header {
        artist_header_nodes(out, page, rect);
    }
    artist_meta_nodes(out, page);
    // TIDAL 2.47.0's box round an artist's sections, after the header.
    let artist = page.page_id.as_deref() == Some("artist");
    if artist {
        out.push(
            el(keys::ARTIST_MODULES, Some(PAGE), "div")
                .class("_moduleContainer_c7ad3d9")
                .class("_refreshed_b4cf9c0")
                .class("_sectionHeadings_40f4027")
                .at(page.artist_modules_rect),
        );
        if !page.profile_sections.is_empty() {
            let tabs_rect = page
                .profile_sections
                .iter()
                .filter_map(|(_, _, _, r)| *r)
                .reduce(union);
            out.push(
                el(keys::PROFILE_SECTIONS, Some(keys::ARTIST_MODULES), "div")
                    .class("_tabs_996af98")
                    .test("profile-sections")
                    .attr("role", "tablist")
                    .at(tabs_rect),
            );
            for (id, label, selected, rect) in &page.profile_sections {
                out.push(
                    el(
                        keys::profile_section_tab(id),
                        Some(keys::PROFILE_SECTIONS),
                        "button",
                    )
                    .class("_marketPagingTab_wl3o7_1 _button_wl3o7_17")
                    .attr("role", "tab")
                    .attr("aria-selected", if *selected { "true" } else { "false" })
                    .attr("type", "button")
                    .text(label.clone())
                    .at(*rect),
                );
            }
        }
    }
    section_heading_nodes(out, page);
    search_nodes(out, page);
    // Shelves: `._feed_ > div > ._cardContainer_fac0dca` (2.49.0; keeps
    // `_cardContainer_8d57d95` and legacy `_cardContainer_092d53a` alongside
    // so both legacy and 2.49.0 theme selectors match), the row themes space
    // with `column-gap`, `margin-bottom` and `padding-top` and dim the covers
    // of (`[class*="cardContainer"] [class*="_imageContainer_"]`).
    let container = |feed: bool| {
        if feed {
            "_cardContainer_fac0dca _cardContainer_8d57d95 _cardContainer_092d53a"
        } else {
            "_cardContainer_8d57d95"
        }
    };
    let modules_page = is_modules_page(page);
    for (i, rect) in page.shelves.iter().enumerate() {
        let wrap = format!("shelf-wrap:{i}");
        let module = page.shelf_modules.get(i).filter(|m| !m.is_empty());
        let header = page.shelf_headers.get(i).and_then(Option::as_ref);
        let wrap_parent = if artist { keys::ARTIST_MODULES } else { PAGE };
        // A row of promotions is TIDAL 2.47.0's `section[data-test=
        // occluded-hscroll]`, not a row of cards.
        let promos = page.promos.iter().any(|p| p.shelf == Some(i));
        if modules_page {
            // A page of TIDAL's modules (Explore, captured): the module's
            // header is the page's child before the module, the module
            // (`div.FEATURED_PROMOTIONS[data-test=occluded-module]` round
            // promotions) holds the row alone.
            if let Some(header) = header {
                let words = header.page_module.as_deref().unwrap_or(&header.title);
                page_module_header_nodes(
                    out,
                    &ModuleHeaderKeys::shelf(i),
                    wrap_parent,
                    words,
                    header,
                );
            }
            let node = if promos {
                page_module(&wrap, wrap_parent, "FEATURED_PROMOTIONS")
                    .class("_FEATURED_PROMOTIONS_27fbcd2")
            } else {
                el(wrap.clone(), Some(wrap_parent), "div")
            };
            out.push(node.at(*rect));
        } else {
            let span = match (header.and_then(|h| h.rect), *rect) {
                (Some(h), Some(r)) => Some(union(h, r)),
                (h, r) => r.or(h),
            };
            out.push(el(wrap.clone(), Some(wrap_parent), "div").at(span));
            if let Some(header) = header {
                shelf_header_nodes(out, i, &wrap, module.map(String::as_str), header);
            }
        }
        let mut row = if promos {
            el(keys::shelf(i), Some(&wrap), "section")
                .class("tidal-ui__occlusion tidal-ui__hscroll _occlusion_de6b9d3")
                .test("occluded-hscroll")
        } else {
            el(keys::shelf(i), Some(&wrap), "div").class(container(page.feed))
        }
        .at(*rect);
        if let Some(module) = module.filter(|_| !promos) {
            row = row.test(format!("horizontal-list--{module}-scroll"));
        }
        out.push(row);
    }
    promo_nodes(out, page);
    if let Some(credits) = &page.credits {
        credits_nodes(out, credits);
    }
    // The collection's album, playlist and artist grids are TIDAL's
    // `_cellContainer_` cells (Solo's rounded, padded, hover-filled cells).
    let collection = page
        .page_id
        .as_deref()
        .is_some_and(|id| id.starts_with("mycollection_"));
    if collection && page.grid.is_some() {
        // TIDAL 2.46.0's collection grid is one `section`, the box the
        // cotton candy family makes a glass panel (`._grid_97562f5`).
        out.push(
            el(keys::CARD_GRID, Some(PAGE), "section")
                .class("_grid_97562f5")
                .test("grid")
                .attr("role", "grid")
                .at(page.grid),
        );
    } else if page.cards.iter().any(|c| c.shelf.is_none()) {
        out.push(
            el(keys::CARD_GRID, Some(PAGE), "div")
                .class(container(false))
                .at(page.rect),
        );
    }
    for (i, card) in page.cards.iter().enumerate() {
        // A collection cell is no `_card_` (TIDAL 2.46.0 and 2.47.0:
        // `article.cell.cell-album._cellContainer_19b23ad`, with no
        // `_card_38c6c04` anywhere on the page): a theme's rules for cards
        // (Meteor Night's `[class*="card"]` glass) leave it alone.
        let cell = collection && card.shelf.is_none();
        let modules: &[&str] = match (card.artist, cell) {
            (true, true) => &["artistVariant", "cellContainer"],
            (true, false) => &["card", "artistVariant"],
            (false, true) => &["cellContainer"],
            (false, false) => &["card"],
        };
        let mut parent = card
            .shelf
            .filter(|s| *s < page.shelves.len())
            .map_or_else(|| keys::CARD_GRID.to_string(), keys::shelf);
        // A shelf card whose item is known is TIDAL 2.46.0's
        // `<kind>-card-<id>` (`album-card-1234`, `playlist-card-<uuid>`), a
        // collection cell `grid-item-<kind>` with the item's id in
        // `data-test-element-id`.
        if cell {
            // TIDAL 2.46.0's collection grid holds each card in a cell,
            // `div._staticCell_d3a8e6a > div > article` (the cell is the
            // grid's track, the plain `div` the card's box): a theme boxes
            // the cells (`[class^="_staticCell_"]`).
            out.push(
                el(keys::card_cell(i), Some(&parent), "div")
                    .class("_staticCell_d3a8e6a")
                    .attr("role", "row")
                    .at(card.cell.or(card.rect)),
            );
            out.push(
                el(keys::card_cell_inner(i), Some(&keys::card_cell(i)), "div")
                    .attr("data-type", "cell")
                    .attr("role", "gridcell")
                    .at(card.rect),
            );
            parent = keys::card_cell_inner(i);
        } else if card.shelf.is_some() && parent != keys::CARD_GRID {
            // TIDAL 2.47.0 holds a shelf's card in a box of its own
            // (`._cardContainer_ > div._card_039393f > div._card_38c6c04`,
            // captured on home and an artist).
            out.push(
                el(keys::card_box(i), Some(&parent), "div")
                    .class("_card_039393f")
                    .at(card.rect),
            );
            parent = keys::card_box(i);
        }
        let item = card.item.as_ref();
        let id = item.and_then(|item| {
            let word = item.kind.word()?;
            Some(if cell {
                format!("grid-item-{word}")
            } else if card.shelf.is_some() {
                format!("{word}-card-{}", item.id)
            } else {
                return None;
            })
        });
        let has_id = id.is_some();
        let mut node = el(
            keys::card(i),
            Some(&parent),
            if cell { "article" } else { "div" },
        )
        .test(
            id.map(std::borrow::Cow::Owned)
                .unwrap_or(std::borrow::Cow::Borrowed("grid-item")),
        )
        .modules(modules)
        .attr("role", "presentation");
        if cell {
            // TIDAL's cell classes round its own hashed ones.
            node = node
                .class("cell")
                .class("_cellDragAndDropDefault_aac9411")
                .class("_isCellSelectedDefault_cb7847e")
                .attr("data-type", "cell");
            if let Some(word) = item.and_then(|item| item.kind.word()) {
                node = node.class(format!("cell-{word}"));
            }
        }
        if cell && let Some(item) = item.filter(|_| has_id) {
            node = node.attr("data-test-element-id", item.id.clone());
        }
        out.push(node.at(card.rect));
        if let Some(cover) = card.cover {
            out.push(
                el(keys::card_cover(i), Some(&keys::card(i)), "div")
                    .modules(if collection {
                        &["aspectRatio1x1", "imageContainer", "cellCoverContainer"][..]
                    } else {
                        &["aspectRatio1x1", "imageContainer"][..]
                    })
                    .at(Some(cover)),
            );
            // An artist's picture is round by TIDAL's `_rounded_` and
            // `_round_` classes, which themes reach as `[class*="round"]`
            // (Giorgeous) or beat with `!important` (Tidal TUI's square
            // portraits). No other card's picture has them.
            let mut wrapper = el(
                keys::card_cover_wrapper(i),
                Some(&keys::card_cover(i)),
                "div",
            )
            .modules(&["imageWrapper"]);
            if card.artist {
                wrapper = wrapper.class("_rounded_cc3b823 _round_5776dee");
            }
            out.push(wrapper.at(Some(cover)));
            // TIDAL 2.46.0's card picture is `img._image_145331a`, a mix's
            // `img[data-test=mix-image]` (uwu-ifier sets `object-fit` on
            // each picture it replaces).
            let img = el(
                keys::card_cover_img(i),
                Some(&keys::card_cover_wrapper(i)),
                "img",
            );
            let img = if item.is_some_and(|item| item.kind == CardKind::Mix) {
                img.test("mix-image")
            } else {
                img.class("_image_145331a")
            };
            out.push(img.at(Some(cover)));
            card_buttons(out, i, card, collection, cover);
        }
        if let Some(words) = &card.words {
            if collection && card.shelf.is_none() {
                cell_word_nodes(out, i, card, words);
            } else {
                card_word_nodes(out, i, card, words);
            }
        }
    }
    // The home page's shortcut tiles: `._feed_412931c > ._list_eaac7af >
    // ._container_2ff27fa > a._disableUnderline_8e517ad._link_ >
    // div._shortcutItem_6c8e7b4 > img`. `list`, `container` and `link` are
    // generic module names, so these carry TIDAL's exact hashes.
    if !page.tiles.is_empty() {
        let span = page.tiles.iter().filter_map(|t| t.rect).reduce(|a, b| {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = (
                (a[0] + a[2]).max(b[0] + b[2]),
                (a[1] + a[3]).max(b[1] + b[3]),
            );
            [x0, y0, x1 - x0, y1 - y0]
        });
        out.push(
            el(FEED_LIST, Some(PAGE), "div")
                .class("_list_eaac7af")
                .at(span),
        );
        out.push(
            el(FEED_TILES, Some(FEED_LIST), "div")
                .class("_container_2ff27fa _grid_3e11370")
                .at(span),
        );
        for (i, tile) in page.tiles.iter().enumerate() {
            out.push(
                el(keys::tile(i), Some(FEED_TILES), "a")
                    .class("_disableUnderline_8e517ad")
                    .class(match tile.kind {
                        TileKind::Artist => "_link_0c5cc7e",
                        _ if tile.owned => "_link_86815a7",
                        _ => "_link_5308097",
                    })
                    .at(tile.rect),
            );
            out.push(
                el(keys::tile_item(i), Some(&keys::tile(i)), "div")
                    .class("_shortcutItem_6c8e7b4")
                    // TIDAL's ids for the kinds: `playlist-shortcut`,
                    // `mix-shortcut`, `album-shortcut` (`#playlist-shortcut
                    // > img`) and `artist-shortcut`.
                    .id(match tile.kind {
                        TileKind::Playlist => "playlist-shortcut",
                        TileKind::Mix => "mix-shortcut",
                        TileKind::Album => "album-shortcut",
                        TileKind::Artist => "artist-shortcut",
                    })
                    .at(tile.rect),
            );
            out.push(
                el(keys::tile_img(i), Some(&keys::tile_item(i)), "img")
                    .class("_image_145331a")
                    .at(tile.image),
            );
            // The tile's words, as TIDAL 2.46.0 has them (the plugin
            // checker's TIDAL records): an artist's name alone, another
            // tile's name and second line in `div._textWrapper_da25926`.
            let text_box = match (tile.title_rect, tile.subtitle_rect) {
                (Some(a), Some(b)) => Some(union(a, b)),
                (a, b) => a.or(b),
            };
            let name = |key: String, parent: &str, r: Option<Rect>| {
                el(key, Some(parent), "div")
                    .class("_marketText_1lyag_1 _medium10_1lyag_210")
                    .text(tile.title.clone())
                    .at(r.or(tile.rect))
            };
            if tile.kind == TileKind::Artist {
                out.push(name(keys::tile_text(i), &keys::tile_item(i), text_box));
            } else {
                out.push(
                    el(keys::tile_text(i), Some(&keys::tile_item(i)), "div")
                        .class("_textWrapper_da25926")
                        .at(text_box.or(tile.rect)),
                );
                out.push(name(
                    keys::tile_title(i),
                    &keys::tile_text(i),
                    tile.title_rect,
                ));
                if !tile.subtitle.is_empty() {
                    let sub_key = keys::tile_subtitle(i);
                    let sub_rect = tile.subtitle_rect.or(tile.rect);
                    out.push(
                        el(sub_key.clone(), Some(&keys::tile_text(i)), "div")
                            .class("_marketText_1lyag_1 _paragraph10_1lyag_156 _text20_1lyag_291")
                            .text(tile.subtitle.clone())
                            .at(sub_rect),
                    );
                    if tile.kind == TileKind::Album {
                        let artist_rect = sub_rect.map(|[x, y, w, h]| {
                            if w > 4.0 {
                                let max_w = (w - 4.0).max(1.0);
                                let fit = (tile.subtitle.chars().count() as f32 * 6.5)
                                    .clamp(8.0_f32.min(max_w), max_w);
                                [x, y, fit, h]
                            } else {
                                [x, y, w, h]
                            }
                        });
                        out.push(
                            el(format!("{sub_key}:artist"), Some(&sub_key), "span")
                                .class("_artistText_a1c7611")
                                .text(tile.subtitle.clone())
                                .at(artist_rect),
                        );
                    }
                }
            }
            // Its play button (shown under the pointer), titled Play.
            out.push(
                el(keys::tile_play(i), Some(&keys::tile_item(i)), "button")
                    .class("_playButton_19e2b1e _noPadding_9cb3eea _iconButton_4b3ed40 _notCircleIcon_dad7d82")
                    .attr("style", ICON_BUTTON_SIZE)
                    .test("shortcut-play-button")
                    .attr("aria-label", "Play")
                    .attr("title", "Play")
                    .attr("type", "button")
                    .at(tile.play),
            );
        }
    }
    // Explore's link modules, in the order the page draws them.
    let links_first = page
        .page_links
        .iter()
        .find_map(|l| l.0)
        .zip(page.cloud_rows.iter().find_map(|r| *r))
        .is_some_and(|(link, row)| link[1] < row[1]);
    if links_first {
        page_link_nodes(out, page);
        cloud_nodes(out, page);
    } else {
        cloud_nodes(out, page);
        page_link_nodes(out, page);
    }
    // The headers of the modules that are not shelves (Explore's Genres,
    // Moods & Activities and Decades over their pills).
    if is_modules_page(page) {
        for (i, header) in page.section_headers.iter().enumerate() {
            page_module_header_nodes(
                out,
                &ModuleHeaderKeys::section(i),
                PAGE,
                &header.title,
                header,
            );
        }
    }
    let has_data = page.data.is_some() || page.meta.is_some() || page.hero.is_some();
    let header_title = header_title_markup(header_id).filter(|_| has_data);
    // TIDAL 2.47.0's Explore (captured) titles the page as its collection
    // pages do, in a box of its own: `div[data-test=page-title-container]
    // ._defaultStyles_a1b9da9._container_d43f21d > div._header_d2e600f >
    // h1.wave-text-headline-bold._title_d3f5c62`.
    let explore = page.page_id.as_deref() == Some("explore");
    if let Some(title) = page.title.as_ref().filter(|_| explore) {
        out.push(
            el(keys::PAGE_TITLE_BOX, Some(PAGE), "div")
                .test("page-title-container")
                .class("_defaultStyles_a1b9da9 _container_d43f21d")
                .at(page.title_rect),
        );
        out.push(
            el(PAGE_TITLE_HEADER, Some(keys::PAGE_TITLE_BOX), "div")
                .class("_header_d2e600f")
                .at(page.title_rect),
        );
        out.push(
            el(PAGE_TITLE, Some(PAGE_TITLE_HEADER), "h1")
                .class("wave-text-headline-bold")
                .class("_title_d3f5c62")
                .attr("data-wave-color", "textDefault")
                .text(title.clone())
                .at(page.title_rect),
        );
    }
    if let Some(title) = page
        .title
        .as_ref()
        .filter(|_| !collection && !explore && header_title.is_none())
    {
        out.push(
            el(PAGE_TITLE, Some(PAGE), "h1")
                .modules(&["pageTitle"])
                .test("title")
                .text(title.clone())
                .at(page.title_rect),
        );
    }
    if let Some(filter) = &page.filter {
        // TIDAL 2.46.0's filter boxes: the Tracks page's
        // `_myTracksFilter_`, the other collection pages'
        // `_contentFilter_`, a playlist's `_filter_f2e5a33` (the cotton
        // candy family names the first two exactly), each round
        // `input._searchField_d9ef617._searchFieldFilter_0f926aa`.
        let kind = match page.page_id.as_deref() {
            Some("mycollection_tracks") => "_myTracksFilter_bfc484b",
            Some(id) if id.starts_with("mycollection_") => "_contentFilter_2d85a1d",
            _ => "_filter_f2e5a33",
        };
        // The Tracks page's filter is the first thing in its list's box.
        let tracks = page.page_id.as_deref() == Some("mycollection_tracks")
            && out.iter().any(|n| n.key == keys::LIST_PANEL);
        out.push(
            el(
                PAGE_FILTER_BOX,
                Some(if tracks { keys::LIST_PANEL } else { PAGE }),
                "div",
            )
            .class("_container_080b5dc")
            .class(kind)
            .at(filter.rect),
        );
        if tracks {
            move_before(out, PAGE_FILTER_BOX, keys::LIST_PANEL_INNER);
        }
        out.push(
            el(keys::PAGE_FILTER_ICON, Some(PAGE_FILTER_BOX), "svg")
                .class("_icon_77f3f89 _icon_74fb190"),
        );
        out.push(
            // TIDAL 2.46.0's filter field is named Search
            // (korean-translation translates it).
            el(PAGE_FILTER, Some(PAGE_FILTER_BOX), "input")
                .attr("type", "search")
                .attr("aria-label", "Search")
                .test("playlist-filter-input")
                .class("_searchField_d9ef617")
                .class("_searchFieldFilter_0f926aa")
                .value(filter.value.clone())
                .at(filter.rect),
        );
    }
    // TIDAL's header pills are market buttons, classes themes name exactly
    // (the cotton candy family, Catppuccin Mocha Blue's `marketButton`).
    // TIDAL 2.43.2 builds them as `_marketButton_1d16h_1`, `_medium_1d16h_4`
    // and `_primary_1d16h_6`/`_secondary_1d16h_7` with `[data-test=play-all]`
    // and `[data-test=shuffle-all]` (the older `_1l1bl_` build is gone, so
    // rules naming it match nothing in TIDAL either). They sit in the
    // header's `div[data-test=header-controls]`, under which the cotton
    // candy family nests its rules for them. TIDAL 2.46.0 gives them no
    // `aria-label` (their label's words name them), so a rule for the
    // player bar's `[aria-label="Shuffle"]` (Lunallena's corners) leaves
    // the pill round there.
    let markup = header_markup(header_id);
    let around = |rects: &mut dyn Iterator<Item = Rect>| {
        rects.reduce(|a, b| {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = (
                (a[0] + a[2]).max(b[0] + b[2]),
                (a[1] + a[3]).max(b[1] + b[3]),
            );
            [x0, y0, x1 - x0, y1 - y0]
        })
    };
    let mut pill_rects = [&page.play, &page.shuffle]
        .into_iter()
        .flatten()
        .filter_map(|b| b.rect);
    let pills_rect = around(&mut pill_rects);
    let has_controls = page.play.is_some() || page.shuffle.is_some() || !page.actions.is_empty();
    // TIDAL 2.47.0 holds an album's and a playlist's header box and its
    // controls in one box (`div._headerContainer_e0cf17f`, a playlist's
    // `_headerContainer_2aeeef7`): the Cotton Candy Nights family nests
    // its caption colours in it (`[class^="_headerContainer_e0cf17f"] {
    // [data-wave-color="textDefault"] { color } }`).
    // TIDAL 2.47.0's header box (`_dataContainer_`) holds the art and the
    // details box, as tall as the art (1264 by 240 at 1600 by 900), and the
    // header container that box and the controls under its 24 points of top
    // padding (1264 by 360), the space the native header leaves above the
    // art too.
    let in_container = header_container_class(header_id).is_some();
    let data_rect = match (page.data, page.hero.filter(|_| in_container)) {
        (Some(data), Some(hero)) => Some(union(data, hero)),
        (data, hero) => data.or(hero),
    };
    let header_box = header_container_class(header_id)
        .filter(|_| has_data || has_controls)
        .map(|class| {
            let mut rects = [&page.play, &page.shuffle]
                .into_iter()
                .flatten()
                .filter_map(|b| b.rect)
                .chain(page.actions.iter().filter_map(|a| a.rect))
                .chain(data_rect)
                .chain(
                    page.hero
                        .map(|[x, y, w, _]| [x, y - HEADER_PAD_TOP, w, HEADER_PAD_TOP]),
                );
            let rect = around(&mut rects);
            let parent = if header_module {
                for n in out.iter_mut().filter(|n| {
                    n.key == keys::PAGE_HEADER_MODULE || n.key == keys::PAGE_CONTENT_HEADER
                }) {
                    n.rect = rect;
                }
                keys::PAGE_CONTENT_HEADER
            } else if header_id == Some("playlist") {
                out.push(
                    el(keys::PLAYLIST_HEADER_CONTAINER, Some(PAGE), "div")
                        .test("playlist-header-container")
                        .at(rect),
                );
                keys::PLAYLIST_HEADER_CONTAINER
            } else {
                PAGE
            };
            out.push(
                el(keys::PAGE_HEADER_BOX, Some(parent), "div")
                    .class(class)
                    .at(rect),
            );
            keys::PAGE_HEADER_BOX
        });
    let header_parent = header_box.unwrap_or(if page.artist_header.is_some() {
        keys::ARTIST_HEADER_BOX
    } else {
        PAGE
    });
    if has_controls {
        let mut all = [&page.play, &page.shuffle]
            .into_iter()
            .flatten()
            .filter_map(|b| b.rect)
            .chain(page.actions.iter().filter_map(|a| a.rect));
        let mut controls =
            el(PAGE_HEADER_CONTROLS, Some(header_parent), "div").at(around(&mut all));
        if !markup.controls_test.is_empty() {
            controls = controls.test(markup.controls_test);
        }
        if let Some(class) = markup.controls {
            controls = controls.class(class);
        }
        let rect = controls.rect;
        out.push(controls);
        // The Tracks page's buttons come before its list's box.
        if page.page_id.as_deref() == Some("mycollection_tracks") {
            move_before(out, PAGE_HEADER_CONTROLS, keys::LIST_PANEL);
        }
        // TIDAL 2.47.0 wraps an album's pills and captioned buttons in a box
        // of their own: `div[data-test=header-controls]._actionContainer_
        // 5bb1c14 > div._primaryActions_097c7f3 > div._container_84abbc3`,
        // `> div._smallButtons_5c1ea50`.
        if let Some(class) = markup.primary {
            out.push(
                el(
                    keys::PAGE_PRIMARY_ACTIONS,
                    Some(PAGE_HEADER_CONTROLS),
                    "div",
                )
                .class(class)
                .at(rect),
            );
        }
    }
    let controls_inner = if markup.primary.is_some() {
        keys::PAGE_PRIMARY_ACTIONS
    } else {
        PAGE_HEADER_CONTROLS
    };
    // The pills' own box (`div._container_84abbc3` on an album).
    let pills_parent = match markup.pills {
        Some(class) if page.play.is_some() || page.shuffle.is_some() => {
            out.push(
                el(PAGE_PILLS, Some(controls_inner), "div")
                    .class(class)
                    .at(pills_rect),
            );
            PAGE_PILLS
        }
        _ => controls_inner,
    };
    for (key, label_key, (icon, icon_use), button, primary) in [
        (
            PAGE_PLAY,
            PAGE_PLAY_LABEL,
            (PAGE_PLAY_ICON, PAGE_PLAY_ICON_USE),
            &page.play,
            true,
        ),
        (
            PAGE_SHUFFLE,
            PAGE_SHUFFLE_LABEL,
            (PAGE_SHUFFLE_ICON, PAGE_SHUFFLE_ICON_USE),
            &page.shuffle,
            false,
        ),
    ] {
        let Some(button) = button else { continue };
        let mut node = el(key, Some(pills_parent), "button")
            .class("_marketButton_1d16h_1")
            .class("_medium_1d16h_4")
            .class(if primary {
                "_primary_1d16h_6"
            } else {
                "_secondary_1d16h_7"
            })
            .test(if primary { "play-all" } else { "shuffle-all" })
            .at(button.rect);
        if let Some(class) = markup.pill {
            node = node.class(class);
        }
        out.push(node);
        // The icon before the label: TIDAL 2.47.0's `span._icon_1d16h_1 >
        // svg._icon_77f3f89` (captured), the svg with its sprite `use`.
        let icon_box = format!("{key}:icon-box");
        out.push(el(icon_box.clone(), Some(key), "span").class("_icon_1d16h_1"));
        out.push(el(icon, Some(&icon_box), "svg").modules(&["icon"]));
        out.push(el(icon_use, Some(icon), "use"));
        out.push(
            el(label_key, Some(key), "span")
                .class("_label_1d16h_1")
                .text(button.label.clone())
                .at(button.rect),
        );
    }
    header_actions(out, &page.actions, &markup);
    pinned_artist_nodes(out, page);
    if let Some(rect) = page.profile_picture {
        out.push(
            el(keys::PROFILE_PIC, Some(PAGE), "div")
                .class("_profilePicture_1786ea0")
                .class("_artworkImage_5bde5a4")
                .at(Some(rect)),
        );
        out.push(el(keys::PROFILE_PIC_IMG, Some(keys::PROFILE_PIC), "img").at(Some(rect)));
    }
    if has_data {
        let mut data = el(PAGE_DATA, Some(header_parent), "div")
            .class(page_data_class(header_id))
            .at(data_rect);
        // A playlist's header box is `[data-test=header-background]` in
        // TIDAL 2.46.0 (the cotton candy family nests its playlist title
        // rules in it).
        if page.page_id.as_deref() == Some("playlist") {
            data = data.test("header-background");
        }
        out.push(data);
    }
    // An album's or playlist's title is the header's `h2` in its details
    // box: the cotton candy family's `[class="_dataContainer_66f4f40"] {
    // [data-wave-color="textDefault"] { transform: translateY(-.4em) } }`
    // and `._title_c9bc1b1 { font-size: 30px }` are for it.
    if let (Some((detail, class)), Some(title)) = (header_title, &page.title) {
        // TIDAL's details box is as wide as its widest line and holds the
        // title, the byline and the meta line (161 by 144 on an album).
        let words = page
            .title_rect
            .into_iter()
            .chain(page.byline_picture.as_ref().map(|b| b.0))
            .chain(page.meta.iter().flat_map(|m| {
                // The meta line's height; its width is its words'.
                let line = m.rect.map(|[x, y, _, h]| [x, y, 0.0, h]);
                line.into_iter()
                    .chain(m.words)
                    .chain(m.badge.as_ref().and_then(|b| b.rect))
            }));
        out.push(
            el(keys::PAGE_DETAIL, Some(PAGE_DATA), "div")
                .class(detail)
                .at(page.detail.or_else(|| words.reduce(union))),
        );
        out.push(
            el(PAGE_TITLE, Some(keys::PAGE_DETAIL), "h2")
                .class("wave-text-title-bold")
                .class(class)
                .class("_selectableText_e3d7134")
                .test("title")
                .attr("data-wave-color", "textDefault")
                .attr("data-wave-number-of-lines", "2")
                .text(title.clone())
                .at(page.title_rect),
        );
    }
    // TIDAL 2.43: `div.content-header > div._smallHeader_f2c3791`, with
    // `_showHeader_1038dcf` while it is pinned; its `::before` holds the
    // blurred cover (NoPlaylistBackgroundImage tints it flat instead).
    // TIDAL 2.47.0 keeps an album's pinned header in the DOM, after the
    // header box in `div.content-header`, whether it shows or not.
    let small_parent = if header_module {
        keys::PAGE_CONTENT_HEADER
    } else if header_id == Some("playlist")
        && out.iter().any(|n| n.key == keys::PLAYLIST_HEADER_CONTAINER)
    {
        keys::PLAYLIST_HEADER_CONTAINER
    } else {
        PAGE
    };
    let small_class = if header_id == Some("playlist") {
        "_smallHeader_224566f"
    } else {
        "_smallHeader_f2c3791"
    };
    if page.small_header.is_none() && header_module {
        out.push(el(keys::PAGE_SMALL_HEADER, Some(small_parent), "div").class(small_class));
    }
    if let Some(bar) = page.small_header {
        let mut small = el(keys::PAGE_SMALL_HEADER, Some(small_parent), "div")
            .class(small_class)
            .modules(&["showHeader"])
            .at(Some(bar));
        if header_id == Some("playlist") {
            small = small.test("small-header");
        }
        out.push(small);
        if header_id == Some("playlist") {
            out.push(
                el(
                    keys::PAGE_SMALL_HEADER_BAR,
                    Some(keys::PAGE_SMALL_HEADER),
                    "div",
                )
                .class("_bar_21140dc")
                .at(Some(bar)),
            );
        }
        // An album's pinned header shows its cover first, as TIDAL 2.47.0
        // draws it (captured): Giorgeous's and Sunken Tidal's
        // `[class^="_smallHeader_"] [class*="tidal-ui__geometry"]
        // [class*="_coverArt_"] { scale: 1.3 }` are for it. A playlist's
        // is other markup (`_bar_ > _artwork_ > _smallCoverArt_`), which
        // those rules do not reach.
        if let Some(cover) = page.small_header_cover
            && header_id == Some("album")
        {
            out.push(
                el(
                    keys::PAGE_SMALL_HEADER_COVER,
                    Some(keys::PAGE_SMALL_HEADER),
                    "div",
                )
                .class("tidal-ui__geometry")
                .class("css-kb5cm1")
                .class("_coverArt_79d862c")
                .at(Some(cover)),
            );
            out.push(
                el(
                    keys::PAGE_SMALL_HEADER_COVER_IMG,
                    Some(keys::PAGE_SMALL_HEADER_COVER),
                    "img",
                )
                .class("_cellImage_0ef8dd3")
                .class("_image_145331a")
                .test("cover-art")
                .at(Some(cover)),
            );
        }
    }
    // The meta line is in the details box, in a box of its own (TIDAL
    // 2.47.0, captured on an album and a playlist).
    let meta_box = match header_id {
        Some("album") => Some("_meta_32e4194"),
        Some("playlist") => Some("_meta_e3bcec1"),
        _ => None,
    }
    .filter(|_| out.iter().any(|n| n.key == keys::PAGE_DETAIL));
    let meta_parent = match meta_box {
        Some(class) if page.meta.is_some() => {
            out.push(el(keys::PAGE_META_BOX, Some(keys::PAGE_DETAIL), "div").class(class));
            keys::PAGE_META_BOX
        }
        _ => PAGE_DATA,
    };
    // An album's count and length, the meta box's first line (TIDAL
    // 2.47.0, captured): `div._metaLine_ > span.wave-text-capital-demi.
    // _metaItem_[data-test=grid-item-meta-item-count]` "20 TRACKS", then
    // `span._metaItem_` "(1:16:10)".
    if meta_parent == keys::PAGE_META_BOX && header_id == Some("album") {
        for (i, line) in page.meta_counts.iter().enumerate() {
            let key = keys::page_meta_count(i);
            out.push(
                el(key.clone(), Some(meta_parent), "div")
                    .modules(&["metaLine"])
                    .at(line.rect),
            );
            out.push(
                el(format!("{key}:count"), Some(&key), "span")
                    .class("wave-text-capital-demi")
                    .modules(&["metaItem"])
                    .test("grid-item-meta-item-count")
                    .attr("data-wave-color", "textSecondary")
                    .text(line.count.0.clone())
                    .at(line.count.1),
            );
            if let Some((words, rect)) = &line.time {
                out.push(
                    el(format!("{key}:time"), Some(&key), "span")
                        .class("wave-text-capital-demi")
                        .modules(&["metaItem"])
                        .attr("data-wave-color", "textSecondary")
                        .text(words.clone())
                        .at(*rect),
                );
            }
        }
    }
    if let Some(meta) = &page.meta {
        // The line is as wide as what it holds (TIDAL 2.47.0, measured: the
        // words and the badge), on its own height.
        let held = meta
            .words
            .into_iter()
            .chain(meta.badge.as_ref().and_then(|b| b.rect))
            .reduce(union);
        let line = match (meta.rect, held) {
            (Some([_, y, _, h]), Some([x, _, w, _])) => Some([x, y, w, h]),
            (rect, _) => rect,
        };
        out.push(
            el(PAGE_META, Some(meta_parent), "div")
                .modules(&["metaLine"])
                .at(line),
        );
        // TIDAL 2.46.0's markup: the cotton candy family colours it by
        // `[data-wave-color=textSecondary]` inside the album's header. Only
        // an album's line is its release date; a playlist's holds its
        // items in `div[data-test=meta-row-item]._item_136d9af` boxes
        // (TIDAL 2.47.0, captured: `span._metaItem_1dfecf9` with "569
        // tracks"), here one for the words drawn as one run.
        let mut words = el(PAGE_RELEASE, Some(PAGE_META), "span").class("wave-text-capital-demi");
        match header_id {
            Some("album") => words = words.modules(&["metaItem"]).test("meta-release-date"),
            Some("playlist") => {
                let item = format!("{PAGE_RELEASE}:item");
                out.push(
                    el(item.clone(), Some(PAGE_META), "div")
                        .class("_item_136d9af")
                        .test("meta-row-item"),
                );
                words = words.class("_metaItem_1dfecf9");
                words.parent = Some(item);
            }
            _ => words = words.modules(&["metaItem"]),
        }
        out.push(
            words
                .attr("data-wave-color", "textSecondary")
                .text(meta.release_date.clone())
                .at(meta.words.or(meta.rect)),
        );
        if let Some(badge) = &meta.badge {
            out.push(
                el(PAGE_QUALITY, Some(PAGE_META), "span")
                    .class("wave-badge wave-badge-text wave-text-badge-bold")
                    .class(format!("wave-badge-color-{}", badge.colour()))
                    .test(format!("quality-badge-{}", badge.tier))
                    .text(badge.words())
                    .at(badge.rect),
            );
        }
    }
    // The header's art: `._coverArtContainer_2eafdf9 > ._coverArt_79d862c > img`
    // on an album; on a playlist TIDAL 2.47.0's `button._artwork_1d717fe >
    // div._image_d7a36dc._shadow_32a27bc > img._artworkImage_5bde5a4
    // ._coverImage_2169055[data-test=cover-art]` (captured), which the
    // album's rules do not reach (TIDAL shades it by `._shadow_32a27bc
    // ._coverImage_2169055`).
    if let Some(art) = page.hero
        && !page.hero_radio
        && page.page_id.as_deref() == Some("playlist")
    {
        let owned = page
            .actions
            .iter()
            .any(|a| matches!(a.test.as_str(), "edit-button" | "public-toggle-button"));
        let mut cover = el(keys::HERO_COVER, Some(PAGE_DATA), "button")
            .class("_button_94c5125")
            .class("_clean_af1ce7e")
            .class("_medium_c24bed2")
            .class("_artwork_1d717fe");
        if owned {
            cover = cover.class("_editable_28a13bc");
        }
        out.push(cover.attr("type", "button").at(Some(art)));
        if owned {
            let overlay = format!("{}:overlay", keys::HERO_COVER);
            out.push(
                el(overlay.clone(), Some(keys::HERO_COVER), "div")
                    .class("_overlay_e10407a")
                    .at(Some(art)),
            );
            let icon = format!("{overlay}:icon");
            out.push(el(icon.clone(), Some(&overlay), "svg"));
            out.push(el(format!("{icon}:use"), Some(&icon), "use"));
            out.push(
                el(format!("{overlay}:text"), Some(&overlay), "span")
                    .class("wave-text-body-medium")
                    .text("Change image"),
            );
        }
        out.push(
            el(keys::HERO_COVER_ART, Some(keys::HERO_COVER), "div")
                .class("tidal-ui__geometry")
                .class("css-szds1q")
                .class("_image_d7a36dc")
                .class("_shadow_32a27bc")
                .at(Some(art)),
        );
        out.push(
            el(keys::HERO_COVER_IMG, Some(keys::HERO_COVER_ART), "img")
                .class("_artworkImage_5bde5a4")
                .class("_coverImage_2169055")
                .test("cover-art")
                .at(Some(art)),
        );
    } else if let Some(art) = page.hero {
        out.push(
            el(keys::HERO_COVER, Some(PAGE_DATA), "div")
                .class("_coverArtContainer_2eafdf9")
                .at(Some(art)),
        );
        let mut art_box = el(keys::HERO_COVER_ART, Some(keys::HERO_COVER), "div").at(Some(art));
        art_box = if page.hero_radio {
            art_box
                .class("_coverArt_88c4d74")
                .class("_coverArt_68a3984")
        } else {
            // TIDAL 2.47.0's classes on an album's art (captured).
            art_box
                .class("tidal-ui__geometry")
                .class("css-szds1q")
                .class("_coverArt_79d862c")
        };
        out.push(art_box);
        if page.hero_radio {
            out.push(el(keys::HERO_COVER_IMG, Some(keys::HERO_COVER_ART), "img").at(Some(art)));
        } else {
            // TIDAL 2.47.0's image cell (captured on an album).
            out.push(
                el(keys::HERO_COVER_FRAME, Some(keys::HERO_COVER_ART), "div").class("css-1ksq8je"),
            );
            out.push(
                el(keys::HERO_COVER_FILL, Some(keys::HERO_COVER_FRAME), "div").class("css-1tk08rl"),
            );
            out.push(
                el(keys::HERO_COVER_IMG, Some(keys::HERO_COVER_FILL), "img")
                    .class("_cellImage_0ef8dd3")
                    .class("_image_145331a")
                    .test("cover-art")
                    .at(Some(art)),
            );
        }
    }
    // TIDAL 2.46.0's byline picture (captured on an album).
    if let Some((r, url)) = &page.byline_picture {
        let byline_parent =
            if header_id == Some("album") && out.iter().any(|n| n.key == keys::PAGE_DETAIL) {
                let byline_rect = std::iter::once(*r)
                    .chain(page.byline_names.iter().filter_map(|(_, rect, _)| *rect))
                    .reduce(union);
                let names_rect = page
                    .byline_names
                    .iter()
                    .filter_map(|(_, rect, _)| *rect)
                    .reduce(union);
                out.push(
                    el(keys::PAGE_BYLINE, Some(keys::PAGE_DETAIL), "div")
                        .class("_detailsContainerWithContribution_3630334")
                        .at(byline_rect),
                );
                out.push(
                    el(keys::PAGE_BYLINE_TEXT, Some(keys::PAGE_BYLINE), "span")
                        .class("wave-text-description-demi")
                        .class("_details_e94875f")
                        .class("_descriptionText_f6de630")
                        .at(names_rect),
                );
                keys::PAGE_BYLINE_TEXT
            } else {
                PAGE_DATA
            };
        out.push(
            el(keys::BYLINE_PIC, Some(byline_parent), "span")
                .class("_creatorImageContainer_274e19d")
                .at(Some(*r)),
        );
        out.push(
            el(
                format!("{}:images", keys::BYLINE_PIC),
                Some(keys::BYLINE_PIC),
                "div",
            )
            .class("_creatorImages_6cd6b4e")
            .at(Some(*r)),
        );
        out.push(
            el(
                format!("{}:avatar", keys::BYLINE_PIC),
                Some(&format!("{}:images", keys::BYLINE_PIC)),
                "div",
            )
            .class("tidal-ui__geometry")
            .class("_avatar_7c6d39c")
            .at(Some(*r)),
        );
        let mut img = el(
            keys::BYLINE_PIC_IMG,
            Some(&format!("{}:avatar", keys::BYLINE_PIC)),
            "img",
        )
        .class("_cellImage_0ef8dd3")
        .class("_image_145331a")
        .at(Some(*r));
        if let Some(url) = url {
            img = img.attr("src", url.clone());
        }
        out.push(img);
        // An album's artists follow the picture in its box (TIDAL 2.47.0,
        // captured): `span.artist-link._albumHeaderArtistLinks_4726853 >
        // a._item_39605ae._link_6a45a19[data-test=grid-item-detail-text-
        // title-artist]`.
        let links: Vec<&(String, Option<Rect>, bool)> = page
            .byline_names
            .iter()
            .filter(|(_, _, link)| *link)
            .collect();
        if header_id == Some("album") && !links.is_empty() {
            let names = format!("{}:names", keys::BYLINE_PIC);
            out.push(
                el(names.clone(), Some(keys::BYLINE_PIC), "span")
                    .class("artist-link _albumHeaderArtistLinks_4726853")
                    .at(links.iter().filter_map(|(_, r, _)| *r).reduce(union)),
            );
            for (i, (text, r, _)) in links.iter().enumerate() {
                out.push(
                    el(format!("{names}:{i}"), Some(&names), "a")
                        .class("_item_39605ae _link_6a45a19")
                        .test("grid-item-detail-text-title-artist")
                        .text(text.clone())
                        .at(*r),
                );
            }
        }
    }
    // A playlist's creator (TIDAL 2.47.0, captured): `div._creatorWith
    // Collaborators_b27ade1 > span.wave-text-description-demi._byline_
    // 7fe4e61._details_a0cea14 > span[data-test=playlist-creator-text].
    // _creatorText_4b3d852 > a._link_6a45a19` with the name, in the
    // details box after the title.
    if header_id == Some("playlist")
        && !page.byline_names.is_empty()
        && out.iter().any(|n| n.key == keys::PAGE_DETAIL)
    {
        let span = page
            .byline_names
            .iter()
            .filter_map(|(_, r, _)| *r)
            .reduce(union);
        out.push(
            el(keys::PAGE_BYLINE, Some(keys::PAGE_DETAIL), "div")
                .class("_creatorWithCollaborators_b27ade1")
                .at(span),
        );
        out.push(
            el(keys::PAGE_BYLINE_TEXT, Some(keys::PAGE_BYLINE), "span")
                .class("wave-text-description-demi _byline_7fe4e61 _details_a0cea14")
                .at(span),
        );
        let creator = format!("{}:creator", keys::PAGE_BYLINE);
        let mut node = el(creator.clone(), Some(keys::PAGE_BYLINE_TEXT), "span")
            .class("_creatorText_4b3d852")
            .test("playlist-creator-text")
            .at(span);
        // A name with no link (TIDAL's own playlists) is the span's words.
        if let Some((words, _, _)) = page.byline_names.iter().find(|(_, _, link)| !link) {
            node = node.text(words.clone());
        }
        out.push(node);
        for (i, (words, r, _)) in page.byline_names.iter().filter(|n| n.2).enumerate() {
            out.push(
                el(format!("{creator}:{i}"), Some(&creator), "a")
                    .class("_link_6a45a19")
                    .text(words.clone())
                    .at(*r),
            );
        }
    }
    // TIDAL 2.47.0's order (captured on an album and a playlist): the
    // header box before the controls in their box, the art before the
    // details box in it, the byline before the meta in that.
    if header_box.is_some() {
        move_before(out, PAGE_DATA, PAGE_HEADER_CONTROLS);
        move_before(out, keys::HERO_COVER, keys::PAGE_DETAIL);
        move_before(out, keys::PAGE_BYLINE, keys::PAGE_META_BOX);
    }
    if let Some(editor) = &page.profile_editor {
        profile_editor_nodes(out, PAGE, editor);
    }
}

/// TIDAL 2.49.0 Studio page (`section[data-test=studio-page]._page_d6229f8`).
fn studio_nodes(out: &mut Vec<HostNode>, studio: &StudioPage, fallback: Option<Rect>) {
    use keys::*;
    let rect = studio.rect.or(fallback);
    out.push(
        el(STUDIO_PAGE, Some(MAIN_CONTENT), "section")
            .class("_page_d6229f8")
            .test("studio-page")
            .attr("data-track--page-id", "studio")
            .at(rect),
    );
    if let Some((title, title_rect)) = &studio.title {
        out.push(
            el(STUDIO_HEADER, Some(STUDIO_PAGE), "header")
                .class("_header_5efa0f6")
                .at(*title_rect),
        );
        out.push(
            el(STUDIO_TITLE, Some(STUDIO_HEADER), "h1")
                .class("_marketText_1lyag_1 _heading30_1lyag_57")
                .text(title.clone())
                .at(*title_rect),
        );
    }
    out.push(
        el(STUDIO_THEME, Some(STUDIO_PAGE), "div")
            .test("studio-theme")
            .at(studio.theme_rect.or(rect)),
    );
    out.push(
        el(STUDIO_PROFILE_CARD, Some(STUDIO_THEME), "article")
            .class("_cardContainer_fac0dca _card_9079956 _profile_f61007c")
            .at(studio.theme_rect),
    );
    if let Some((src, avatar_rect)) = &studio.avatar {
        let mut img = el(STUDIO_AVATAR, Some(STUDIO_PROFILE_CARD), "img")
            .class("_avatar_03a06ab _artworkImage_5bde5a4")
            .test("studio-avatar")
            .at(*avatar_rect);
        if let Some(src) = src {
            img = img.attr("src", src.clone());
        }
        out.push(img);
    }
    if let Some((href, view_rect)) = &studio.view_profile {
        out.push(
            el(STUDIO_VIEW_PROFILE, Some(STUDIO_PROFILE_CARD), "a")
                .class("_action_406c676")
                .test("studio-view-profile")
                .attr("href", href.clone())
                .attr("aria-label", "View profile")
                .at(*view_rect),
        );
    }
    if studio.uploads_tile.is_some() {
        out.push(
            el(STUDIO_UPLOADS_TILE, Some(STUDIO_PAGE), "article")
                .class("_card_9079956 _card_3c9452f")
                .test("studio-uploads-tile")
                .at(studio.uploads_tile),
        );
    }
    if studio.stats_card.is_some() {
        out.push(
            el(STUDIO_STATS_CARD, Some(STUDIO_PAGE), "article")
                .class("_card_9079956")
                .test("studio-stats-card")
                .at(studio.stats_card),
        );
    }
}

/// TIDAL 2.49.0 Studio Insights / Stats page (`section[data-test=studio-stats-page]`).
fn studio_stats_nodes(out: &mut Vec<HostNode>, stats: &StudioStatsPage, fallback: Option<Rect>) {
    use keys::*;
    let rect = stats.rect.or(fallback);
    out.push(
        el(STUDIO_STATS_PAGE, Some(MAIN_CONTENT), "section")
            .class("_page_d6229f8")
            .test("studio-stats-page")
            .attr("data-track--page-id", "studio_stats")
            .at(rect),
    );
    if let Some((title, title_rect)) = &stats.title {
        out.push(
            el(STUDIO_TITLE, Some(STUDIO_STATS_PAGE), "h1")
                .class("_marketText_1lyag_1 _heading30_1lyag_57")
                .text(title.clone())
                .at(*title_rect),
        );
    }
    if let Some((range_label, range_rect)) = &stats.range_label {
        out.push(
            el(STUDIO_STATS_CONTROLS, Some(STUDIO_STATS_PAGE), "div")
                .class("_controls_7836eb2 _tabs_c410f8d")
                .at(*range_rect),
        );
        out.push(
            el(STUDIO_STATS_RANGE, Some(STUDIO_STATS_CONTROLS), "button")
                .class("_chip_5623bcf _range_30fc584")
                .test("studio-stats-range")
                .attr("type", "button")
                .text(range_label.clone())
                .at(*range_rect),
        );
    }
    if stats.streams_rect.is_some() || stats.streams_chart_rect.is_some() {
        out.push(
            el(STUDIO_STATS_STREAMS, Some(STUDIO_STATS_PAGE), "div")
                .class("_chart_7d6727c")
                .test("studio-stats-streams")
                .at(stats.streams_rect.or(stats.streams_chart_rect)),
        );
        out.push(
            el(
                STUDIO_STATS_STREAMS_CHART,
                Some(STUDIO_STATS_STREAMS),
                "svg",
            )
            .test("studio-stats-streams-chart")
            .attr("role", "slider")
            .at(stats.streams_chart_rect.or(stats.streams_rect)),
        );
    }
}

/// TIDAL 2.49.0 Edit Profile modal/section and profile colors editor.
fn profile_editor_nodes(out: &mut Vec<HostNode>, parent: &str, editor: &ProfileEditor) {
    use keys::*;
    out.push(
        el(EDIT_PROFILE_SECTION, Some(parent), "section")
            .test("edit-profile-section")
            .at(editor.rect),
    );
    if editor.edit_colors_button.is_some() {
        out.push(
            el(
                EDIT_PROFILE_COLORS_BUTTON,
                Some(EDIT_PROFILE_SECTION),
                "button",
            )
            .class("_editButton_7e1beb1")
            .test("edit-profile-colors-button")
            .attr("type", "button")
            .at(editor.edit_colors_button),
        );
    }
    if editor.colors_editor.is_some() || editor.save_colors_button.is_some() {
        out.push(
            el(PROFILE_COLORS_EDITOR, Some(EDIT_PROFILE_SECTION), "div")
                .class("_colors_40a1d8a")
                .test("profile-colors-editor")
                .at(editor.colors_editor),
        );
        if editor.save_colors_button.is_some() {
            out.push(
                el(SAVE_PROFILE_COLORS, Some(PROFILE_COLORS_EDITOR), "button")
                    .class("_save_acbd367")
                    .test("save-profile-colors")
                    .attr("type", "button")
                    .at(editor.save_colors_button),
            );
        }
    }
}

/// TIDAL 2.49.0 Your Uploads browser and folder cards.
fn uploads_nodes(out: &mut Vec<HostNode>, uploads: &UploadsPage, fallback: Option<Rect>) {
    use keys::*;
    let rect = uploads.rect.or(fallback);
    out.push(
        el(YOUR_UPLOADS_PAGE, Some(MAIN_CONTENT), "div")
            .class("_container_714e4d3")
            .test("your-uploads-page")
            .attr("data-track--page-id", "your_uploads")
            .at(rect),
    );
    out.push(
        el(UPLOADS_BROWSER, Some(YOUR_UPLOADS_PAGE), "div")
            .class("_container_4a0f509")
            .test("uploads-browser")
            .at(uploads.browser_rect.or(rect)),
    );
    out.push(
        el(UPLOADS_GRID, Some(UPLOADS_BROWSER), "div")
            .test("uploads-grid")
            .at(uploads.grid_rect.or(uploads.browser_rect)),
    );
    for (i, folder) in uploads.folders.iter().enumerate() {
        let card = folder_card(i);
        out.push(
            el(card.clone(), Some(UPLOADS_GRID), "div")
                .class("_container_1ed2a8c")
                .test("folder-card")
                .at(folder.rect),
        );
        out.push(
            el(folder_card_title(i), Some(&card), "span")
                .class("wave-text-description-demi")
                .test("folder-card-title")
                .text(folder.title.clone())
                .at(folder.title_rect),
        );
        if let Some((subtitle, sub_rect)) = &folder.subtitle {
            out.push(
                el(folder_card_subtitle(i), Some(&card), "span")
                    .class("wave-text-description-demi _subtitle_f49edee")
                    .test("folder-card-subtitle")
                    .text(subtitle.clone())
                    .at(*sub_rect),
            );
        }
    }
}

/// TIDAL 2.49.0 Settings Blocked Content page (`blocks--{tracks|videos|artists}`).
fn blocked_nodes(out: &mut Vec<HostNode>, blocked: &BlockedPage, fallback: Option<Rect>) {
    use keys::*;
    let rect = blocked.rect.or(fallback);
    out.push(
        el(BLOCKS_PAGE, Some(MAIN_CONTENT), "div")
            .class("_container_8a51650")
            .attr("data-track--page-id", "settings_blocks")
            .at(rect),
    );
    if let Some((title, title_rect)) = &blocked.title {
        out.push(
            el(PAGE_TITLE, Some(BLOCKS_PAGE), "h1")
                .class("wave-text-body-medium _titleSmallBold_7a76b65 _spacer_bb4815c")
                .text(title.clone())
                .at(*title_rect),
        );
    }
    out.push(
        el(BLOCKS_TABS, Some(BLOCKS_PAGE), "div")
            .class("_container_f0930d0")
            .at(blocked.tab_row),
    );
    for (i, (name, key, label)) in [
        ("tracks", BLOCKS_TRACKS, "Tracks"),
        ("videos", BLOCKS_VIDEOS, "Videos"),
        ("artists", BLOCKS_ARTISTS, "Profiles"),
    ]
    .into_iter()
    .enumerate()
    {
        let active = blocked.active_tab == name;
        let mut a = el(key, Some(BLOCKS_TABS), "a")
            .class("_tab_8819e3e")
            .test(format!("blocks--{name}"))
            .attr("href", format!("/settings/blocks/{name}"));
        let mut span = el(format!("{key}:text"), Some(key), "span")
            .class("wave-text-description-demi _text_f3f8751");
        if active {
            a = a.class("_active_669b28d");
            span = span.class("_active_669b28d");
        }
        out.push(a.class("_link_6a45a19").at(blocked.tab_rects[i]));
        out.push(span.text(label).at(blocked.tab_rects[i]));
    }
}

/// The settings page in TIDAL 2.47.0's markup (captured, General tab):
/// header and title, the tabs, then the open tab's sections, each
/// `div._container_d308b95._collectionOffset_cf5366e > h2._text_7013572,
/// div._container_b4f1e20._fillDark_a1e5896` (the card) round its rows
/// `div._container_9fe9c00`. A switch row holds its words' `div` and
/// `label._label_12bd8cc._checked_3422d33 > input._switch_93e68c7`; a
/// dropdown's row `div._container_9a0abb9 > select._select_ef84104,
/// svg._icon_ca2e100`; an audio quality row the choice's `button`; the
/// player background's row is `div[data-test=appearance-settings]
/// ._container_aa39eba` with its picker.
fn settings_nodes(out: &mut Vec<HostNode>, s: &SettingsPage) {
    use keys::*;
    let words_union = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    };
    let title_rect = s.title.as_ref().and_then(|t| t.1);
    out.push(
        el(SETTINGS_HEADER, Some(PAGE), "div")
            .class("_header_385c52d")
            .at(title_rect
                .zip(s.column)
                .map(|([_, y, _, h], [x, _, w, _])| [x, y, w, h])),
    );
    if let Some((words, rect)) = &s.title {
        out.push(
            el(SETTINGS_TITLE, Some(SETTINGS_HEADER), "h1")
                .class("wave-text-body-medium")
                .class("_titleSmallBold_7a76b65")
                .text(words.clone())
                .at(*rect),
        );
    }
    out.push(
        el(SETTINGS_TABS, Some(PAGE), "div")
            .class("_container_f0930d0")
            .at(s.tab_row),
    );
    for (i, tab) in s.tabs.iter().enumerate() {
        let key = settings_tab(i);
        let mut a = el(key.clone(), Some(SETTINGS_TABS), "a")
            .class("_tab_8819e3e")
            .test(format!("settings-tab--{}", tab.name))
            .attr("href", format!("/settings/{}", tab.name));
        let mut span = el(format!("{key}:text"), Some(key.as_str()), "span")
            .class("wave-text-description-demi")
            .class("_text_f3f8751");
        if tab.active {
            a = a.class("_active_669b28d");
            span = span.class("_active_669b28d");
        }
        out.push(a.class("_link_6a45a19").at(tab.rect));
        out.push(span.text(tab.words.clone()).at(tab.words_rect));
    }
    if let Some((placeholder, rect)) = &s.search {
        out.push(
            el(SETTINGS_SEARCH, Some(SETTINGS_TABS), "input")
                .attr("type", "search")
                .attr("placeholder", placeholder.clone())
                .class("_searchField_4b7fbda")
                .at(*rect),
        );
    }
    let panel_rect = s
        .sections
        .iter()
        .flat_map(|sec| [sec.heading.as_ref().and_then(|h| h.1), sec.card])
        .flatten()
        .reduce(union);
    out.push(
        el(SETTINGS_PANEL, Some(PAGE), "div")
            .test(format!("settings-page-{}", s.panel))
            .at(panel_rect),
    );
    if let Some((name, name_rect)) = &s.profile_name {
        out.push(
            el(PROFILE_NAME, Some(SETTINGS_PANEL), "span")
                .class("_profileName_1dccbfb")
                .attr("data-wave-color", "textDefault")
                .test("profile-name")
                .text(name.clone())
                .at(*name_rect),
        );
    }
    for (i, sec) in s.sections.iter().enumerate() {
        let key = settings_section(i);
        let parent = if sec.scroll_target {
            let wrap = format!("{key}:target");
            let rect = words_union(sec.heading.as_ref().and_then(|h| h.1), sec.card);
            out.push(
                el(wrap.clone(), Some(SETTINGS_PANEL), "div")
                    .class("_sectionScrollTarget_5939b6e")
                    .at(rect),
            );
            wrap
        } else {
            SETTINGS_PANEL.to_string()
        };
        let heading = sec.heading.as_ref().and_then(|h| h.1);
        out.push(
            el(key.clone(), Some(parent.as_str()), "div")
                .class("_container_d308b95")
                .class("_collectionOffset_cf5366e")
                .at(words_union(heading, sec.card)),
        );
        if let Some((words, rect)) = &sec.heading {
            out.push(
                el(format!("{key}:heading"), Some(key.as_str()), "h2")
                    .class("wave-text-body-demi")
                    .class("_text_7013572")
                    .text(words.clone())
                    .at(*rect),
            );
        }
        let card = format!("{key}:card");
        out.push(
            el(card.clone(), Some(key.as_str()), "div")
                .class("_container_b4f1e20")
                .class("_fillDark_a1e5896")
                .at(sec.card),
        );
        // The rows fill the card between its border and the lines between
        // them, as TIDAL's do.
        for (j, row) in sec.rows.iter().enumerate() {
            let next_top = sec.rows.get(j + 1).and_then(|r| r.rect).map(|r| r[1]);
            let rect = row.rect.map(|[x, y, w, h]| {
                let top = match (j, sec.card) {
                    (0, Some(card)) => card[1] + 1.0,
                    _ => y,
                };
                let bottom = match (next_top, sec.card) {
                    (Some(next), _) => next - 1.0,
                    (None, Some(card)) => card[1] + card[3] - 1.0,
                    (None, None) => y + h,
                };
                [x, top, w, (bottom - top).max(0.0)]
            });
            settings_row(out, &card, &settings_row_key(i, j), row, rect);
        }
    }
}

/// One settings row (`settings_nodes`).
fn settings_row(
    out: &mut Vec<HostNode>,
    card: &str,
    key: &str,
    row: &SettingsRow,
    rect: Option<Rect>,
) {
    let words = |out: &mut Vec<HostNode>,
                 parent: &str,
                 title: &[&'static str],
                 description: &[&'static str]| {
        if let Some((text, rect)) = &row.title {
            let mut n = el(format!("{key}:title"), Some(parent), "span");
            for c in title {
                n = n.class(*c);
            }
            out.push(n.text(text.clone()).at(*rect));
        }
        if let Some((text, rect)) = &row.description {
            let mut n = el(format!("{key}:description"), Some(parent), "span");
            for c in description {
                n = n.class(*c);
            }
            out.push(n.text(text.clone()).at(*rect));
        }
    };
    let words_box = [&row.title, &row.description]
        .into_iter()
        .filter_map(|w| w.as_ref().and_then(|w| w.1))
        .reduce(union);
    // An audio quality choice: the whole row is TIDAL's choice button.
    if let Some(SettingsControl {
        kind: SettingsControlKind::Radio(selected, level),
        rect: circle,
        ..
    }) = row.controls.first()
    {
        // A choice that is not one of TIDAL's audio levels (a video
        // quality) has no level's classes.
        let (gradient, radio) = match *level {
            "Max" => ("_gradientMax_0b20874", "_radioButtonMax_8828a54"),
            "High" => ("_gradientHigh_f54df85", "_radioButtonHigh_18cf923"),
            "Low" => ("_gradientLow_e4707e1", "_radioButtonLow_5a6ee43"),
            _ => ("", ""),
        };
        out.push(
            el(key, Some(card), "div")
                .class("_container_9fe9c00")
                .at(rect),
        );
        if !gradient.is_empty() {
            out.push(el(format!("{key}:gradient"), Some(key), "div").class(gradient));
        }
        let button = format!("{key}:choice");
        let mut b = el(button.clone(), Some(key), "button").class("_button_14b57a9");
        if let Some(test) = row.test {
            b = b.test(test);
        }
        out.push(b.at(rect));
        let label = format!("{key}:label");
        out.push(
            el(label.clone(), Some(button.as_str()), "label")
                .class("_label_c2ffdcf")
                .at(*circle),
        );
        let mut input = el(format!("{key}:input"), Some(label.as_str()), "input")
            .class("_radioButton_11d9ac2")
            .attr("type", "radio");
        if *selected {
            input = input.attr("checked", "");
        }
        if let Some(test) = row.test {
            input = input.id(test);
        }
        out.push(input);
        let mut custom = el(format!("{key}:radio"), Some(label.as_str()), "span")
            .class("_customRadioButton_10a3695");
        if !radio.is_empty() {
            custom = custom.class(radio);
        }
        out.push(custom.at(*circle));
        let text = format!("{key}:text");
        out.push(
            el(text.clone(), Some(button.as_str()), "div")
                .class("_audioQualityTextContainer_d5b5755")
                .at(words_box),
        );
        words(
            out,
            &text,
            &["wave-text-description-demi"],
            &["wave-text-body-medium", "_footnoteThin_fa61f81"],
        );
        for (k, c) in row.controls.iter().enumerate().skip(1) {
            if matches!(c.kind, SettingsControlKind::Select) {
                let control = format!("{key}:control:{k}");
                out.push(
                    el(control.clone(), Some(key), "div")
                        .class("_container_9a0abb9")
                        .at(c.rect),
                );
                let mut select = el(
                    format!("{control}:select"),
                    Some(control.as_str()),
                    "select",
                )
                .class("_select_ef84104");
                if let Some(test) = row.test {
                    select = select.test(format!("{test}-select"));
                }
                out.push(select.at(c.rect));
                out.push(
                    el(format!("{control}:icon"), Some(control.as_str()), "svg")
                        .class("_icon_77f3f89")
                        .class("_icon_ca2e100")
                        .at(c.glyph),
                );
            }
        }
        return;
    }
    // The player background's picker: TIDAL's appearance row.
    if row
        .controls
        .iter()
        .any(|c| matches!(c.kind, SettingsControlKind::Option(..)))
    {
        let mut n = el(key, Some(card), "div").class("_container_aa39eba");
        if let Some(test) = row.test {
            n = n.test(test);
        }
        out.push(n.at(rect));
        let info = format!("{key}:text");
        out.push(
            el(info.clone(), Some(key), "div")
                .class("_info_194664c")
                .at(words_box),
        );
        words(
            out,
            &info,
            &["_marketText_1lyag_1", "_semibold20_1lyag_246"],
            &[
                "_marketText_1lyag_1",
                "_medium10_1lyag_210",
                "_description_00ef9f1",
            ],
        );
        let picker = format!("{key}:picker");
        let options = row.controls.iter().filter_map(|c| c.rect).reduce(union);
        out.push(
            el(picker.clone(), Some(key), "div")
                .class("_picker_00eded8")
                .attr("role", "radiogroup")
                .at(options),
        );
        for (k, c) in row.controls.iter().enumerate() {
            let SettingsControlKind::Option(selected, name) = c.kind else {
                continue;
            };
            let option = format!("{key}:option:{k}");
            out.push(
                el(option.clone(), Some(picker.as_str()), "button")
                    .class("_option_9754b5d")
                    .test(format!("appearance-{name}"))
                    .attr("role", "radio")
                    .attr("aria-checked", if selected { "true" } else { "false" })
                    .at(c.rect),
            );
            let mut preview = el(format!("{option}:preview"), Some(option.as_str()), "span")
                .class("_preview_b484edb");
            if selected {
                preview = preview.class("_previewSelected_b2b1bc8");
            }
            out.push(preview.at(c.glyph));
            let inner = if name == "blur" {
                "_previewBlur_850f60e"
            } else {
                "_previewColor_226dacb"
            };
            out.push(
                el(
                    format!("{option}:inner"),
                    Some(format!("{option}:preview").as_str()),
                    "span",
                )
                .class("_previewInner_bf087c1")
                .class(inner)
                .at(c.glyph),
            );
            if let Some((text, rect)) = &c.words {
                out.push(
                    el(format!("{option}:text"), Some(option.as_str()), "span")
                        .class("_marketText_1lyag_1")
                        .class("_medium20_1lyag_192")
                        .class(if selected {
                            "_text10_1lyag_287"
                        } else {
                            "_text20_1lyag_291"
                        })
                        .text(text.clone())
                        .at(*rect),
                );
            }
        }
        return;
    }
    out.push(
        el(key, Some(card), "div")
            .class("_container_9fe9c00")
            .at(rect),
    );
    if row.controls.is_empty()
        && let Some(test) = row.test.filter(|t| t.starts_with("link-"))
    {
        let link = format!("{key}:link");
        let href = if test == "link-blocked-content" {
            "/settings/blocks"
        } else {
            "#"
        };
        out.push(
            el(link.clone(), Some(key), "a")
                .class("_link_6a45a19")
                .test(test)
                .attr("href", href)
                .at(rect),
        );
        let text = format!("{key}:text");
        out.push(el(text.clone(), Some(&link), "div").at(words_box));
        words(
            out,
            &text,
            &["wave-text-description-demi"],
            &["wave-text-body-medium", "_footnoteThin_fa61f81"],
        );
        return;
    }
    let text = format!("{key}:text");
    out.push(el(text.clone(), Some(key), "div").at(words_box));
    words(
        out,
        &text,
        &["wave-text-description-demi"],
        &["wave-text-body-medium", "_footnoteThin_fa61f81"],
    );
    for (k, c) in row.controls.iter().enumerate() {
        let control = format!("{key}:control:{k}");
        match c.kind {
            SettingsControlKind::Switch(on) => {
                out.push(
                    el(control.clone(), Some(key), "label")
                        .class("_label_12bd8cc")
                        .class(if on {
                            "_checked_3422d33"
                        } else {
                            "_unchecked_a1bcc16"
                        })
                        .at(c.rect),
                );
                let mut input = el(format!("{control}:input"), Some(control.as_str()), "input")
                    .class("_switch_93e68c7")
                    .attr("type", "checkbox");
                if on {
                    input = input.attr("checked", "");
                }
                if let Some(test) = row.test {
                    input = input.test(test);
                }
                out.push(input.at(c.rect));
            }
            SettingsControlKind::Select => {
                out.push(
                    el(control.clone(), Some(key), "div")
                        .class("_container_9a0abb9")
                        .at(c.rect),
                );
                let mut select = el(
                    format!("{control}:select"),
                    Some(control.as_str()),
                    "select",
                )
                .class("_select_ef84104");
                if let Some(test) = row.test {
                    select = select.test(test);
                }
                out.push(select.at(c.rect));
                out.push(
                    el(format!("{control}:icon"), Some(control.as_str()), "svg")
                        .class("_icon_77f3f89")
                        .class("_icon_ca2e100")
                        .at(c.glyph),
                );
            }
            // TIDAL 2.47.0 / 2.49.0: Account external actions (`button-manage-
            // profile`, `button-manage-subscription`) are `a._linkButton_92c2b5e`;
            // settings buttons (`button-lastfm`, `button-privacy-preferences`,
            // `button-desktop-release-notes`, `button-release-notes`) are
            // `button._button_94c5125._medium_c24bed2._secondary_ff6dcd8._customButton_e043d7d`.
            SettingsControlKind::Button(primary) => {
                if let Some(test @ ("button-manage-profile" | "button-manage-subscription")) =
                    row.test
                {
                    out.push(
                        el(control.clone(), Some(key), "a")
                            .class("_linkButton_92c2b5e")
                            .test(test)
                            .at(c.rect),
                    );
                } else {
                    let mut button = el(control.clone(), Some(key), "button")
                        .class("_button_94c5125")
                        .class("_medium_c24bed2");
                    if primary {
                        button = button.class("_primary_7ac4b44");
                    } else {
                        button = button.class("_secondary_ff6dcd8");
                    }
                    if let Some(test) = row.test.filter(|t| t.starts_with("button-")) {
                        button = button.test(test);
                    }
                    out.push(
                        button
                            .class("_customButton_e043d7d")
                            .attr("type", "button")
                            .at(c.rect),
                    );
                }
                if let Some((text, rect)) = &c.words {
                    out.push(
                        el(format!("{control}:text"), Some(control.as_str()), "span")
                            .class("wave-text-body-medium")
                            .text(text.clone())
                            .at(*rect),
                    );
                }
            }
            SettingsControlKind::Radio(..) | SettingsControlKind::Option(..) => {}
        }
    }
}

fn page_link_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::PAGE;
    // Explore's icon links, TIDAL 2.47.0's `PAGE_LINKS` module (captured):
    // `div.tidal-ui__occlusion.PAGE_LINKS[data-type=module] >
    // section._list_9479dd1[role=menu] > a._item_8056dae[data-test^=page-link-]
    // [role=menuitem] > svg._icon_, span._text_d2b2b39` (`item` and `text`
    // are generic module names, so these carry TIDAL's hashes).
    if !page.page_links.is_empty() {
        let span = page.page_links.iter().filter_map(|l| l.0).reduce(union);
        out.push(page_module(keys::PAGE_LINKS, PAGE, "PAGE_LINKS").at(span));
        let list = keys::page_links_list();
        out.push(
            el(list.clone(), Some(keys::PAGE_LINKS), "section")
                .class("_list_9479dd1")
                .attr("role", "menu")
                .at(span),
        );
        for (i, (link, text, title)) in page.page_links.iter().enumerate() {
            out.push(
                el(keys::page_link(i), Some(&list), "a")
                    .class("_item_8056dae")
                    .test(format!("page-link-{title}"))
                    .attr("role", "menuitem")
                    .at(*link),
            );
            out.push(
                el(keys::page_link_icon(i), Some(&keys::page_link(i)), "svg")
                    .class("_icon_77f3f89")
                    .class("_icon_87299e1"),
            );
            out.push(
                el(keys::page_link_text(i), Some(&keys::page_link(i)), "span")
                    .class("_text_d2b2b39")
                    .text(title.clone())
                    .at(*text),
            );
        }
    }
}

fn cloud_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::PAGE;
    // Explore's pills, TIDAL 2.47.0's `PAGE_LINKS_CLOUD` module (captured):
    // `div.tidal-ui__occlusion.PAGE_LINKS_CLOUD[data-type=module] > section >
    // div._container_30f0b4b > div._itemContainer_e880595 > div._item_e224eae
    // > div._rowWrapper_e46abd6[data-test=page-links-cloud] >
    // div._row_a98eae2[data-test=page-links-cloud-row] >
    // a._button_3357ce6[data-test=page-links-cloud-btn]` (TidalCustomTheme
    // and Abyss Neptune name the row and the pill; the cotton candy Nights
    // family's `._button_3357ce6 { background-color: rgb(var(--card)) }` is
    // the fill TIDAL shows on them). The wrappers paint nothing of their own.
    for (i, row) in page.cloud_rows.iter().enumerate() {
        let module = keys::cloud_module(i);
        out.push(page_module(&module, PAGE, "PAGE_LINKS_CLOUD"));
        let mut parent = module;
        for (part, tag, class, test) in [
            ("section", "section", None, None),
            ("container", "div", Some("_container_30f0b4b"), None),
            ("items", "div", Some("_itemContainer_e880595"), None),
            ("item", "div", Some("_item_e224eae"), None),
            (
                "wrapper",
                "div",
                Some("_rowWrapper_e46abd6"),
                Some("page-links-cloud"),
            ),
        ] {
            let key = format!("{}:{part}", keys::cloud_module(i));
            let mut node = el(key.clone(), Some(&parent), tag);
            if let Some(class) = class {
                node = node.class(class);
            }
            if let Some(test) = test {
                node = node.test(test);
            }
            out.push(node);
            parent = key;
        }
        out.push(
            el(keys::cloud_row(i), Some(&parent), "div")
                .class("_row_a98eae2")
                .test("page-links-cloud-row")
                .at(*row),
        );
    }
    for (i, (row, pill)) in page.cloud_pills.iter().enumerate() {
        if *row < page.cloud_rows.len() {
            out.push(
                el(keys::cloud_btn(i), Some(&keys::cloud_row(*row)), "a")
                    .class("_button_3357ce6")
                    .class("_subtitle_9a4d361")
                    .class("_button_11682af")
                    .class("_link_6a45a19")
                    .test("page-links-cloud-btn")
                    .at(*pill),
            );
        }
    }
}

/// Moves the node `key` to just before `before` (a sibling that comes
/// first in the list), so it is the earlier child, as in TIDAL's markup.
fn move_before(out: &mut Vec<HostNode>, key: &str, before: &str) {
    let at = |k: &str| out.iter().position(|n| n.key == k);
    if let (Some(from), Some(to)) = (at(key), at(before))
        && from > to
    {
        let node = out.remove(from);
        out.insert(to, node);
    }
}

/// The header's captioned buttons as TIDAL 2.46.0 builds them, after the
/// pills in `div[data-test=header-controls]`: `div._smallButtons_ >
/// div._overflowButtons_ > button._buttonStates_[data-test]` for all but
/// More, which follows the overflow box; each button holds `div.tidal-ui__
/// v-stack > svg + span.wave-text-caption-demi._buttonTextOffset_` with its
/// caption as the span's text (captured on an album and a playlist).
fn header_actions(out: &mut Vec<HostNode>, actions: &[HeaderAction], markup: &HeaderMarkup) {
    use keys::{
        PAGE_HEADER_CONTROLS, PAGE_OVERFLOW_BUTTONS, PAGE_PRIMARY_ACTIONS, PAGE_SMALL_BUTTONS,
    };
    if actions.is_empty() {
        return;
    }
    // TIDAL's order, whatever order the header drew them in.
    const ORDER: [&str; 11] = [
        "edit-button",
        "public-toggle-button",
        "download-button",
        "save-as-playlist-button",
        "favorite-button",
        "mix-button",
        "credits-button",
        "share-button",
        "report-button",
        "show-context-menu-button",
        "more-button",
    ];
    let mut sorted: Vec<&HeaderAction> = actions.iter().collect();
    sorted.sort_by_key(|a| {
        ORDER
            .iter()
            .position(|t| *t == a.test)
            .unwrap_or(ORDER.len())
    });
    let around = |list: &[&HeaderAction]| {
        list.iter().filter_map(|a| a.rect).reduce(|a, b| {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = (
                (a[0] + a[2]).max(b[0] + b[2]),
                (a[1] + a[3]).max(b[1] + b[3]),
            );
            [x0, y0, x1 - x0, y1 - y0]
        })
    };
    let parent = if markup.primary.is_some() {
        PAGE_PRIMARY_ACTIONS
    } else {
        PAGE_HEADER_CONTROLS
    };
    let mut small = el(PAGE_SMALL_BUTTONS, Some(parent), "div").at(around(&sorted));
    for class in markup.small {
        small = small.class(*class);
    }
    if let Some(test) = markup.small_test {
        small = small.test(test);
    }
    out.push(small);
    // An artist's Report stays with the overflow buttons (its More does not).
    let outside = |a: &&HeaderAction| {
        a.test == "show-context-menu-button"
            || a.test == "more-button"
            || (a.test == "report-button" && !markup.artist)
    };
    let overflow: Vec<&HeaderAction> = sorted.iter().copied().filter(|a| !outside(a)).collect();
    if !overflow.is_empty() {
        out.push(
            el(PAGE_OVERFLOW_BUTTONS, Some(PAGE_SMALL_BUTTONS), "div")
                .class(markup.overflow)
                .at(around(&overflow)),
        );
    }
    for a in sorted {
        let key = keys::page_action(&a.test);
        let parent = if outside(&a) {
            PAGE_SMALL_BUTTONS
        } else {
            PAGE_OVERFLOW_BUTTONS
        };
        if markup.artist {
            artist_action_nodes(out, a, &key, parent);
            continue;
        }
        let mut button = el(key.clone(), Some(parent), "button")
            .class("_buttonStates_91bed47")
            .test(a.test.clone())
            .attr("type", "button")
            .attr("data-type", "button")
            .at(a.rect);
        if a.test == "credits-button" {
            button = button
                .class("_creditsButton_7354af1")
                .class("_creditsOverlay_b234d8c");
        }
        if let Some(checked) = a.checked {
            button = button
                .attr("role", "switch")
                .attr("aria-checked", if checked { "true" } else { "false" });
        }
        out.push(button);
        let stack = format!("{key}:stack");
        out.push(
            el(stack.clone(), Some(&key), "div")
                .class("tidal-ui__v-stack")
                .class("css-j3v5ag")
                .at(a.rect),
        );
        // Each in its own box, as TIDAL 2.46.0 marks them up (`svg.
        // _icon_77f3f89` over `span._buttonTextOffset_`): a right-click on
        // the icon reaches the icon.
        out.push(
            el(format!("{key}:icon"), Some(&stack), "svg")
                .class("_icon_77f3f89")
                .at(a.icon),
        );
        out.push(
            el(keys::page_action_label(&a.test), Some(&stack), "span")
                .class("wave-text-caption-demi")
                .class("_buttonTextOffset_a700b81")
                .attr("data-wave-color", "textDefault")
                .text(a.label.clone())
                .at(a.caption),
        );
    }
}

/// An artist's pinned header (TIDAL 2.47.0, captured): `div._smallHeader_
/// 383424b` with `img[data-test=cover-art]`, `div._textContainer_a016e4d >
/// h2[data-test=title]`, an empty `div._primaryButtons_2b378d9` and
/// `div[data-test=header-controls-scrolled]._buttons_ff12873._scrolled_27b96eb`
/// holding `div._overflowButtons_bff78b0` with the buttons, More outside it. Play
/// and Shuffle are `play-all-scrolled` and `shuffle-all-scrolled`, their
/// words `span._marketText_1lyag_1._paragraph20_1lyag_138`. It comes after
/// the big header, whose Follow is the first `favorite-button` here too.
fn pinned_artist_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::*;
    let Some(pinned) = &page.pinned_artist else {
        return;
    };
    let parent = if page.artist_header.is_some() {
        PAGE_ARTIST_HEADER
    } else {
        PAGE
    };
    let mut header = el(PINNED_ARTIST, Some(parent), "div")
        .class("_smallHeader_383424b")
        .at(pinned.rect);
    if pinned.rect.is_some() {
        header = header.modules(&["showHeader"]);
    }
    out.push(header);
    out.push(
        el(PINNED_ARTIST_COVER, Some(PINNED_ARTIST), "img")
            .class("_image_7ba9b97")
            .class("_image_145331a")
            .test("cover-art")
            .at(pinned.cover),
    );
    out.push(
        el(PINNED_ARTIST_TEXT, Some(PINNED_ARTIST), "div")
            .class("_textContainer_a016e4d")
            .at(pinned.title_rect),
    );
    out.push(
        el(PINNED_ARTIST_TITLE, Some(PINNED_ARTIST_TEXT), "h2")
            .class("_marketText_1lyag_1 _heading20_1lyag_75 _titleText_57f26b9")
            .test("title")
            .text(pinned.title.clone())
            .at(pinned.title_rect),
    );
    out.push(
        el(PINNED_ARTIST_PRIMARY, Some(PINNED_ARTIST), "div").class("_primaryButtons_2b378d9"),
    );
    let buttons = pinned.buttons.iter().filter_map(|b| b.rect).reduce(union);
    out.push(
        el(PINNED_ARTIST_CONTROLS, Some(PINNED_ARTIST), "div")
            .class("_buttons_ff12873")
            .class("_scrolled_27b96eb")
            .test("header-controls-scrolled")
            .at(buttons),
    );
    let inside = pinned
        .buttons
        .iter()
        .filter(|b| b.test != "more-button")
        .filter_map(|b| b.rect)
        .reduce(union);
    out.push(
        el(PINNED_ARTIST_OVERFLOW, Some(PINNED_ARTIST_CONTROLS), "div")
            .class("_overflowButtons_bff78b0")
            .at(inside),
    );
    for b in &pinned.buttons {
        let key = pinned_button(b.test);
        let parent = if b.test == "more-button" {
            PINNED_ARTIST_CONTROLS
        } else {
            PINNED_ARTIST_OVERFLOW
        };
        let link = b.test == "mix-button";
        let mut button = el(key.clone(), Some(parent), if link { "a" } else { "button" })
            .test(b.test)
            .at(b.rect);
        button = if link {
            button.class("_button_b988d60").class("_link_6a45a19")
        } else {
            button
                .class("_button_94c5125")
                .class("_clean_af1ce7e")
                .class("_medium_c24bed2")
                .class("_button_b988d60")
                .attr("type", "button")
                .attr("data-type", "button")
        };
        out.push(button);
        out.push(
            el(format!("{key}:icon"), Some(&key), "svg")
                .class("_icon_77f3f89")
                .class("_icon_29252d0")
                .at(b.icon),
        );
        let mut label = el(pinned_button_label(b.test), Some(&key), "span");
        label = if b.test.ends_with("-scrolled") {
            label
                .class("_marketText_1lyag_1")
                .class("_paragraph20_1lyag_138")
        } else if link {
            label
                .class("_marketText_1lyag_1")
                .class("_semibold10_1lyag_264")
                .class("_text_0e64cb5")
        } else {
            label.class("_text_0e64cb5")
        };
        out.push(label.text(b.label.clone()).at(b.caption));
    }
}

/// A captioned button of an artist's header (TIDAL 2.47.0, captured):
/// `button._button_94c5125._clean_af1ce7e._medium_c24bed2._button_b988d60`
/// (Artist radio is `a._button_b988d60._link_6a45a19`) with `svg._icon_77f3f89`
/// and `span._text_0e64cb5` straight inside.
fn artist_action_nodes(out: &mut Vec<HostNode>, a: &HeaderAction, key: &str, parent: &str) {
    let link = a.test == "mix-button";
    let mut button = el(
        key.to_string(),
        Some(parent),
        if link { "a" } else { "button" },
    )
    .test(a.test.clone())
    .at(a.rect);
    button = if link {
        button.class("_button_b988d60").class("_link_6a45a19")
    } else {
        button
            .class("_button_94c5125")
            .class("_clean_af1ce7e")
            .class("_medium_c24bed2")
            .class("_button_b988d60")
            .attr("type", "button")
            .attr("data-type", "button")
    };
    out.push(button);
    out.push(
        el(format!("{key}:icon"), Some(key), "svg")
            .class("_icon_77f3f89")
            .class("_icon_29252d0")
            .at(a.icon),
    );
    let mut label = el(keys::page_action_label(&a.test), Some(key), "span");
    if link {
        label = label
            .class("_marketText_1lyag_1")
            .class("_semibold10_1lyag_264");
    }
    out.push(
        label
            .class("_text_0e64cb5")
            .text(a.label.clone())
            .at(a.caption),
    );
}

/// An artist's fan count and biography under the name (TIDAL 2.47.0,
/// captured): `div[data-test=artist-meta]._metaText_9f5231f >
/// button[data-test=follow-text-button] > span._underline_zmuq1_1`, then
/// `div > div[data-test=biography]._biography_3066ef2 > div > p` for each
/// paragraph and "Read more" beside it.
/// An artist's header as TIDAL 2.47.0 has it (captured):
/// `div._wrapper_88ee7cb._header_b1aed07.content-header._refreshed_1d72b1c
/// [data-test=artist-profile-header] > div._headerContainer_d8ee9b4 >
/// div._profileBackground_87495fe, div._dataContainer_108ce86 >
/// div._detailContainer_32ed9f5 > div._textGroup_3f26c24 >
/// div._titleContainer_9fba00e > h2[data-test=artist-name], then the
/// `[data-test=artist-meta]` line (the biography after it, which TIDAL
/// 2.47.0 shows elsewhere), and the controls last in the header container;
/// the pinned header after that container. The sections follow in
/// `div._moduleContainer_c7ad3d9`. The header keeps 2.46.0's
/// `_artistHeader_` class and the backdrop's box, the boxes in it are
/// wrappers that paint nothing of their own.
fn artist_header_nodes(out: &mut Vec<HostNode>, page: &Page, rect: Rect) {
    use keys::*;
    out.push(
        el(PAGE_ARTIST_HEADER, Some(PAGE), "div")
            .class("_wrapper_88ee7cb")
            .class("_header_b1aed07")
            .class("content-header")
            .class("_refreshed_1d72b1c")
            .modules(&["artistHeader"])
            .test("artist-profile-header")
            .at(Some(rect)),
    );
    let detail_rect = [
        page.artist_name,
        page.artist_meta
            .as_ref()
            .and_then(|m| m.fans.as_ref().and_then(|(_, r)| *r)),
        page.artist_meta
            .as_ref()
            .and_then(|m| m.biography.as_ref().and_then(|(r, _)| *r)),
        page.artist_meta
            .as_ref()
            .and_then(|m| m.read_more.as_ref().and_then(|(_, r)| *r)),
    ]
    .into_iter()
    .flatten()
    .reduce(union);
    let data_rect =
        detail_rect.map(|[dx, dy, dw, dh]| [rect[0], dy, rect[2].max(dx + dw - rect[0]), dh]);
    out.push(
        el(ARTIST_HEADER_BOX, Some(PAGE_ARTIST_HEADER), "div")
            .class("_headerContainer_d8ee9b4")
            .at(Some(rect)),
    );
    out.push(
        el(ARTIST_BACKGROUND, Some(ARTIST_HEADER_BOX), "div")
            .class("_profileBackground_87495fe")
            .at(Some(rect)),
    );
    out.push(
        el(ARTIST_BACKDROP, Some(ARTIST_BACKGROUND), "img")
            .test("profile-backdrop")
            .class("_artworkImage_5bde5a4 _artwork_1c05848 _profilePoster_95d5b58 _profileBackdrop_1f536e8")
            .at(Some(rect)),
    );
    if let Some(poster) = page.profile_poster {
        out.push(
            el(PROFILE_POSTER, Some(ARTIST_BACKGROUND), "img")
                .test("profile-poster")
                .class("_artworkImage_5bde5a4 _profilePoster_95d5b58")
                .at(Some(poster)),
        );
    }
    out.push(
        el(ARTIST_DATA, Some(ARTIST_HEADER_BOX), "div")
            .class("_dataContainer_108ce86")
            .at(data_rect),
    );
    out.push(
        el(ARTIST_DETAIL, Some(ARTIST_DATA), "div")
            .class("_detailContainer_32ed9f5")
            .at(detail_rect),
    );
    out.push(
        el(ARTIST_TEXT, Some(ARTIST_DETAIL), "div")
            .class("_textGroup_3f26c24")
            .at(detail_rect),
    );
    if let Some(name) = page.artist_name {
        out.push(
            el(ARTIST_TITLE_BOX, Some(ARTIST_TEXT), "div")
                .class("_titleContainer_9fba00e")
                .at(Some(name)),
        );
        out.push(
            el(ARTIST_NAME, Some(ARTIST_TITLE_BOX), "h2")
                .class("_marketText_1lyag_1")
                .class("_display10_1lyag_39")
                .class("_titleText_57f26b9")
                .class("_selectableText_e3d7134")
                .test("artist-name")
                .at(Some(name)),
        );
    }
}

/// Where the artist header's words go: TIDAL 2.47.0's text group in the
/// header, else the page.
fn artist_words_parent(page: &Page) -> &'static str {
    if page.artist_header.is_some() {
        keys::ARTIST_TEXT
    } else {
        keys::PAGE
    }
}

fn artist_meta_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::*;
    let Some(meta) = &page.artist_meta else {
        return;
    };
    let link = |node: HostNode| {
        node.class("_marketLink_zmuq1_1")
            .class("_medium_zmuq1_4")
            .class("_standalone_zmuq1_2")
    };
    if let Some((label, rect)) = &meta.fans {
        out.push(
            el(PAGE_ARTIST_META, Some(artist_words_parent(page)), "div")
                .test("artist-meta")
                .class("_metaText_9f5231f")
                .at(*rect),
        );
        out.push(
            link(el(PAGE_ARTIST_FANS, Some(PAGE_ARTIST_META), "button"))
                .test("follow-text-button")
                .at(*rect),
        );
        out.push(
            el(PAGE_ARTIST_FANS_TEXT, Some(PAGE_ARTIST_FANS), "span")
                .class("_underline_zmuq1_1")
                .text(label.clone())
                .at(*rect),
        );
    }
    if meta.biography.is_some() || meta.read_more.is_some() {
        let about = meta
            .biography
            .iter()
            .filter_map(|(rect, _)| *rect)
            .chain(meta.read_more.iter().filter_map(|(_, rect)| *rect))
            .reduce(union);
        out.push(el(PAGE_ARTIST_ABOUT, Some(artist_words_parent(page)), "div").at(about));
    }
    if let Some((rect, paragraphs)) = &meta.biography {
        out.push(
            el(PAGE_BIOGRAPHY, Some(PAGE_ARTIST_ABOUT), "div")
                .test("biography")
                .class("_biography_3066ef2")
                .at(*rect),
        );
        out.push(
            el(PAGE_BIOGRAPHY_TEXT, Some(PAGE_BIOGRAPHY), "div")
                .class("_marketText_1lyag_1")
                .class("_semibold20_1lyag_246")
                .at(*rect),
        );
        for (i, words) in paragraphs.iter().enumerate() {
            out.push(
                el(keys::page_biography_p(i), Some(PAGE_BIOGRAPHY_TEXT), "p")
                    .text(words.clone())
                    .at(if i == 0 { *rect } else { None }),
            );
        }
        // TIDAL 2.47.0's profile biography section under the artist's modules.
        let bio_parent = if out.iter().any(|n| n.key == ARTIST_MODULES) {
            ARTIST_MODULES
        } else {
            PAGE
        };
        out.push(
            el(PAGE_PROFILE_BIOGRAPHY, Some(bio_parent), "section")
                .test("profile-biography")
                .class("_container_800b403")
                .at(*rect),
        );
        out.push(
            el(
                PAGE_PROFILE_BIOGRAPHY_TEXT,
                Some(PAGE_PROFILE_BIOGRAPHY),
                "div",
            )
            .class("_text_bda4407 _clamped_c59e908")
            .at(*rect),
        );
    }
    if let Some((label, rect)) = &meta.read_more {
        out.push(link(el(PAGE_READ_MORE, Some(PAGE_ARTIST_ABOUT), "button")).at(*rect));
        out.push(
            el(PAGE_READ_MORE_TEXT, Some(PAGE_READ_MORE), "span")
                .class("_underline_zmuq1_1")
                .text(label.clone())
                .at(*rect),
        );
    }
}

/// A section's heading with View all (an artist's Top Tracks, TIDAL 2.47.0,
/// captured).
fn section_heading_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::*;
    let Some(head) = &page.section_heading else {
        return;
    };
    // An artist's top tracks: their heading and table in TIDAL 2.47.0's
    // `div._container_928ac6c`, the sections' first box.
    let parent = if out.iter().any(|n| n.key == ARTIST_MODULES) {
        out.push(el(ARTIST_TOP_TRACKS, Some(ARTIST_MODULES), "div").class("_container_928ac6c"));
        ARTIST_TOP_TRACKS
    } else {
        PAGE
    };
    out.push(
        el(PAGE_SECTION_HEAD, Some(parent), "div")
            .class("_headerContainer_ec27150")
            .at(head.rect),
    );
    out.push(
        el(PAGE_SECTION_TEXT, Some(PAGE_SECTION_HEAD), "div")
            .class("_textContainer_04b4e77")
            .at(head.title_rect),
    );
    out.push(
        el(PAGE_SECTION_TITLE_BOX, Some(PAGE_SECTION_TEXT), "div")
            .class("_headerTitleContainer_5be64f3")
            .at(head.title_rect),
    );
    out.push(
        el(PAGE_SECTION_TITLE, Some(PAGE_SECTION_TITLE_BOX), "h2")
            .class("_marketText_1lyag_1 _heading20_1lyag_75 _headerTitle_81ef015")
            .text(head.title.clone())
            .at(head.title_rect),
    );
    if let Some((label, rect)) = &head.view_all {
        out.push(
            el(PAGE_SECTION_ALL, Some(PAGE_SECTION_HEAD), "a")
                .class("_viewAllButton_4b4f90c")
                .test("view-all-link")
                .at(*rect),
        );
        out.push(
            el(PAGE_SECTION_ALL_TEXT, Some(PAGE_SECTION_ALL), "span")
                .class("_marketText_1lyag_1 _semibold20_1lyag_246 _text20_1lyag_291")
                .text(label.clone())
                .at(*rect),
        );
    }
}

/// The search page (TIDAL 2.47.0, captured): `div[data-test=search-results]
/// ._resultsPageWrapper_9e61f8e.search-results > div[data-test=search-results-top]`
/// holding the filters' row and the results.
fn search_nodes(out: &mut Vec<HostNode>, page: &Page) {
    use keys::*;
    if page.search_pills.is_empty() && page.search_hits.is_empty() {
        return;
    }
    let pills = page
        .search_pills
        .iter()
        .filter_map(|p| p.rect)
        .reduce(union);
    let hits = page.search_hits.iter().filter_map(|h| h.rect).reduce(union);
    let all = pills.into_iter().chain(hits).reduce(union);
    out.push(
        el(SEARCH_RESULTS, Some(PAGE), "div")
            .test("search-results")
            .class("_resultsPageWrapper_9e61f8e")
            .class("search-results")
            .at(all),
    );
    out.push(
        el(SEARCH_TOP, Some(SEARCH_RESULTS), "div")
            .test("search-results-top")
            .at(all),
    );
    out.push(
        el(SEARCH_HEAD, Some(SEARCH_TOP), "div")
            .class("_container_711d272")
            .at(pills),
    );
    out.push(
        el(SEARCH_PILLS_AREA, Some(SEARCH_HEAD), "div")
            .class("_pillsScrollArea_beede44")
            .at(pills),
    );
    out.push(el(SEARCH_PILLS_BOX, Some(SEARCH_PILLS_AREA), "div"));
    search_pill_nodes(out, page, pills);
    if page.search_hits.is_empty() {
        return;
    }
    out.push(
        el(SEARCH_RESULTS_BOX, Some(SEARCH_TOP), "div")
            .class("_resultsContainer_029905a")
            .at(hits),
    );
    out.push(
        el(SEARCH_HITS, Some(SEARCH_RESULTS_BOX), "div")
            .test("search-results-top-hits")
            .class("_container_ca7c764")
            .at(hits),
    );
    for hit in &page.search_hits {
        search_hit_nodes(out, hit);
    }
}

/// A row of the top results (TIDAL 2.47.0, captured):
/// `div[data-test=search-results-top-hit-<id>]._topHit_0cb5475 >
/// div._fullWidth_4ed2f04 > span[data-test=search-results-top-hit-<id>-cell] >
/// article[data-test=list-item-<kind>]._cell_00209c9._cellContainer_af71977`
/// with the cover's box and `div._cellTextContainer_16f1dce`; after the
/// `div._fullWidth_`, a hidden link that says the kind. An artist's picture
/// sits in `div.css-gbkia9`, any other in `div.css-1tk08rl`.
fn search_hit_nodes(out: &mut Vec<HostNode>, hit: &SearchHit) {
    use keys::*;
    let part = |name: &str| search_hit_part(hit.index, name);
    let root = search_hit(hit.index);
    let test = format!("search-results-top-hit-{}", hit.id);
    out.push(
        el(root.clone(), Some(SEARCH_HITS), "div")
            .test(test.clone())
            .class("_topHit_0cb5475")
            .at(hit.rect),
    );
    out.push(
        el(part("full"), Some(&root), "div")
            .class("_fullWidth_4ed2f04")
            .at(hit.rect),
    );
    out.push(
        el(part("cell"), Some(&part("full")), "span")
            .test(format!("{test}-cell"))
            .attr("data-type", "cell")
            .at(hit.rect),
    );
    out.push(
        el(part("article"), Some(&part("cell")), "article")
            .test(format!("list-item-{}", hit.kind))
            .class("_cell_00209c9")
            .class("_cellContainer_af71977")
            .at(hit.rect),
    );
    // The cover: boxes of TIDAL's design system down to the link.
    out.push(
        el(part("geometry"), Some(&part("article")), "div")
            .class("tidal-ui__geometry")
            .class("css-kb5cm1")
            .at(hit.image),
    );
    out.push(
        el(part("cover"), Some(&part("geometry")), "a")
            .class("_cellContainer_c39825b")
            .class("_link_6a45a19")
            .test("cell-cover")
            .attr("role", "group")
            .attr("aria-label", hit.title.clone())
            .attr("href", hit.href.clone())
            .at(hit.image),
    );
    out.push(
        el(part("image-box"), Some(&part("cover")), "div")
            .class("tidal-ui__geometry")
            .class("css-4d6l5a")
            .at(hit.image),
    );
    out.push(
        el(part("image-inner"), Some(&part("image-box")), "div")
            .class("css-16luxag")
            .at(hit.image),
    );
    out.push(
        el(part("image-cell"), Some(&part("image-inner")), "div")
            .class(if hit.kind == "artist" {
                "css-gbkia9"
            } else {
                "css-1tk08rl"
            })
            .at(hit.image),
    );
    out.push(
        el(part("img"), Some(&part("image-cell")), "img")
            .class("_cellImage_0ef8dd3")
            .class("_image_145331a")
            .at(hit.image),
    );
    out.push(
        el(part("hover"), Some(&part("cover")), "div")
            .class("fx-hover-controls")
            .class("_fxHoverControls_cb86dc6")
            .at(hit.image),
    );
    out.push(
        el(part("play"), Some(&part("hover")), "button")
            .class("_noPadding_9cb3eea")
            .class("_iconButton_4b3ed40")
            .class("_notCircleIcon_dad7d82")
            .attr("style", SMALL_ICON_BUTTON_SIZE)
            .test("play-button")
            .attr("aria-label", "Play")
            .attr("title", "Play")
            .attr("data-type", "button__play"),
    );
    out.push(
        el(part("text"), Some(&part("article")), "div")
            .class("_cellTextContainer_16f1dce")
            .at(hit.title_rect),
    );
    out.push(
        el(part("title-grid"), Some(&part("text")), "div")
            .class("_cellDefaultTextGrid_dc16263")
            .at(hit.title_rect),
    );
    out.push(
        el(part("title-link"), Some(&part("title-grid")), "a")
            .class("_link_6a45a19")
            .test("grid-item-detail-text-title-link")
            .attr("aria-label", hit.title.clone())
            .attr("title", hit.title.clone())
            .attr("href", hit.href.clone())
            .at(hit.title_box.or(hit.title_rect)),
    );
    out.push(
        el(part("title-box"), Some(&part("title-link")), "div")
            .class("_titleContainer_7908df3")
            .at(hit.title_box.or(hit.title_rect)),
    );
    let quality = format!(
        "audio-quality--{}",
        hit.quality.as_deref().unwrap_or("undefined")
    );
    out.push(
        el(part("title"), Some(&part("title-box")), "span")
            .class("wave-text-description-demi")
            .class(quality)
            .class("_title_e58df15")
            .text(hit.title.clone())
            .at(hit.title_words.or(hit.title_rect)),
    );
    if hit.explicit {
        out.push(
            el(part("explicit"), Some(&part("title-box")), "i")
                .class("_badge_57d1ccb _badge_4b2a5b6 _explicitBadge_b93510b")
                .test("explicit-badge")
                .attr("title", "Explicit"),
        );
        out.push(el(part("explicit-icon"), Some(&part("explicit")), "svg"));
    }
    search_hit_detail(out, hit);
    out.push(
        el(part("spacer"), Some(&part("text")), "div")
            .class("tidal-ui__spacer")
            .class("css-1jh7os")
            .at(hit.meta_rect),
    );
    out.push(
        el(part("meta-box"), Some(&part("spacer")), "div")
            .class("_metaContainer_3980a6e")
            .at(hit.meta_words.or(hit.meta_rect)),
    );
    if let Some(meta) = &hit.meta {
        let mut line = el(part("meta"), Some(&part("meta-box")), "span")
            .class("wave-text-capital-demi")
            .class("meta-title");
        match hit.kind {
            "album" => line = line.test("meta-release-date"),
            "playlist" => line = line.test("grid-item-meta-item-count"),
            _ => {}
        }
        out.push(line.text(meta.clone()).at(hit.meta_words.or(hit.meta_rect)));
    }
    out.push(el(part("buttons"), Some(&part("article")), "div").class("_buttonContainer_18edbb9"));
    out.push(
        el(part("link"), Some(&root), "a")
            .class("_link_222030a")
            .class("_link_6a45a19")
            .class("_disableUnderline_8e517ad")
            .test(format!("{test}-link"))
            .attr("href", hit.href.clone()),
    );
    out.push(
        el(part("link-words"), Some(&part("link")), "span")
            .class("_visuallyHidden_af361da")
            .text(hit.kind),
    );
}

/// The line under a row's title. A song's or album's: `div._detailContainer_`
/// in `span._cellDefaultTextGrid_ > span._descriptionText_`, with the kind, a
/// dot and the artists; a playlist's holds the kind itself, then the dot and
/// `span[data-test=playlist-creator-text]`; a video's only the artists; an
/// artist's is empty.
fn search_hit_detail(out: &mut Vec<HostNode>, hit: &SearchHit) {
    use keys::*;
    let part = |name: &str| search_hit_part(hit.index, name);
    let grid = el(part("kind"), Some(&part("text")), "span")
        .class("wave-text-description-medium")
        .class("_cellDefaultTextGrid_dc16263")
        .at(hit.detail_rect);
    let description = |parent: &str| {
        el(part("description"), Some(parent), "span")
            .class("wave-text-description-demi")
            .class("_descriptionText_f6de630")
            .at(hit.detail_words.or(hit.detail_rect))
    };
    let name_rect = |i: usize| hit.name_rects.get(i).copied().flatten();
    if hit.kind == "playlist" {
        out.push(grid.text(hit.kind_words.clone().unwrap_or_default()));
        out.push(
            el(part("dot"), Some(&part("kind")), "span")
                .text("·")
                .at(hit.dot_rect),
        );
        out.push(description(&part("kind")).at(hit.names_rect));
        out.push(el(part("names"), Some(&part("description")), "span").at(hit.names_rect));
        if let Some((name, _)) = hit.names.first() {
            out.push(
                el(part("name:0"), Some(&part("names")), "span")
                    .class("playlist-creator")
                    .class("_artistCreatorText_b699bdf")
                    .test("playlist-creator-text")
                    .text(name.clone())
                    .at(name_rect(0)),
            );
        }
        return;
    }
    out.push(grid);
    if hit.kind == "artist" {
        out.push(
            description(&part("kind")).class("_artistCellDetail_27a99eb _artistCellDetail_cc0ea7c"),
        );
        return;
    }
    out.push(description(&part("kind")));
    let mut parent = part("description");
    if hit.kind != "video" {
        out.push(
            el(part("detail"), Some(&parent), "div")
                .class("detailHighlightCell")
                .class("_detailContainer_bdc1262")
                .at(hit.detail_words.or(hit.detail_rect)),
        );
        parent = part("detail");
        out.push(
            el(part("kind-words"), Some(&parent), "span")
                .text(hit.kind_words.clone().unwrap_or_default())
                .at(hit.kind_rect),
        );
        out.push(
            el(part("dot"), Some(&parent), "span")
                .text("·")
                .at(hit.dot_rect),
        );
    }
    out.push(el(part("names"), Some(&parent), "span").at(hit.names_rect));
    out.push(
        el(part("names-link"), Some(&part("names")), "span")
            .class("artist-link")
            .at(hit.names_rect),
    );
    for (i, (name, href)) in hit.names.iter().enumerate() {
        let mut link = el(part(&format!("name:{i}")), Some(&part("names-link")), "a")
            .class("_item_39605ae")
            .class("_link_6a45a19")
            .test("grid-item-detail-text-title-artist")
            .attr("aria-label", name.clone())
            .attr("title", name.clone())
            .text(name.clone())
            .at(name_rect(i));
        if let Some(href) = href {
            link = link.attr("href", href.clone());
        }
        out.push(link);
    }
}

/// The search filters (TIDAL 2.47.0, captured): `div[data-test=search-pills]
/// ._searchPills_039e9e7 > a[data-test=search-pill-<name>]._marketButton_
/// ._small_ > span._label_`.
fn search_pill_nodes(out: &mut Vec<HostNode>, page: &Page, row: Option<Rect>) {
    out.push(
        el(keys::SEARCH_PILLS, Some(keys::SEARCH_PILLS_BOX), "div")
            .test("search-pills")
            .class("_searchPills_039e9e7")
            .at(row),
    );
    for pill in &page.search_pills {
        let key = keys::search_pill(pill.test);
        out.push(
            el(key.clone(), Some(keys::SEARCH_PILLS), "a")
                .class("_marketButton_1d16h_1")
                .class(if pill.lit {
                    "_primary_1d16h_6"
                } else {
                    "_secondary_1d16h_7"
                })
                .class("_small_1d16h_3")
                .test(pill.test)
                .at(pill.rect),
        );
        out.push(
            el(keys::search_pill_label(pill.test), Some(&key), "span")
                .class("_label_1d16h_1")
                .text(pill.label.clone())
                .at(pill.rect),
        );
    }
}

/// `div[data-type=media-table]` with its header row and visible rows.
/// `container`: `parent` is TIDAL's media table (an album's or playlist's
/// list panel), and the list is the labelled box in it.
pub fn track_list(out: &mut Vec<HostNode>, parent: &str, list: &TrackList, container: bool) {
    track_list_with_quality(out, parent, list, container, QualityTier::High);
}

fn track_list_with_quality(
    out: &mut Vec<HostNode>,
    parent: &str,
    list: &TrackList,
    container: bool,
    tier: QualityTier,
) {
    // TIDAL 2.46.0 (captured): the table is `div[aria-label=Tracklist]
    // [role=table]`, its header row `div._tableHeader_._smallText_a636ed6
    // [role=row]` (its 12-point small text: Tidal Tags' own headings there
    // read 12 px).
    let table = keys::list(&list.id);
    let native = list.id.starts_with("album:");
    // TIDAL 2.47.0 (captured) labels the box inside an album's and a
    // playlist's media table `div[aria-label=Tracklist][role=table]`, round
    // the row wrappers, and holds the heading in the first row's box.
    // The Tracks page's (`collection`) the same, its rows' boxes TIDAL's
    // `div[data-type=mediaItem]`.
    // The app names a list of songs given one by one `tracks`: on the
    // Tracks page that is its media table.
    let liked = list.id == "collection" || (container && list.id == "tracks");
    let joined = native || liked || list.id.starts_with("playlist:");
    let container = container && joined;
    if container {
        // The page's panel is TIDAL's media table: the list is the box
        // inside it, `div[role=table][aria-label=Tracklist]` (TIDAL 2.47.0,
        // captured), not a second media table.
        let whole = match (list.header_rect, list.rect) {
            (Some(h), Some(r)) => Some(union(h, r)),
            (h, r) => h.or(r),
        };
        out.push(
            el(table.clone(), Some(parent), "div")
                .attr("role", "table")
                .attr("aria-label", "Tracklist")
                .at(whole),
        );
    } else {
        let media = el(table.clone(), Some(parent), "div")
            .attr("data-type", "media-table")
            .test("media-table");
        out.push(media.modules(&["table"]).at(list.rect));
    }
    // An album's heading row shares the first row's box (TIDAL 2.47.0,
    // captured: `div._tableContainer_ > div > div._nativeRowWrapper_20e35be
    // > div._tableHeader_ + div[data-type=mediaItem]`, the other rows each
    // in a wrapper of their own after it): Abyss Neptune macOS's
    // `[data-test=media-table] > div > div { border: 1px solid }` draws one
    // box round the heading and the first row, and its plain variant's
    // `> div > div > div` lines both.
    // A playlist's virtual list sits in a box of its own inside that one
    // (`div[role=table] > div[style] > div[style]`, each row's box placed
    // in it, the first holding the heading and the first row).
    let header = format!("{table}:header");
    let body = if container {
        table.clone()
    } else {
        format!("{table}:rows")
    };
    let rows_parent = if joined && !native {
        format!("{table}:sizer")
    } else {
        body.clone()
    };
    let header_parent = if joined {
        // Both boxes hold the heading too.
        let whole = match (list.header_rect, list.rect) {
            (Some(h), Some(r)) => Some(union(h, r)),
            (h, r) => h.or(r),
        };
        if !container {
            out.push(
                el(body.clone(), Some(&table), "div")
                    .attr("role", "table")
                    .attr("aria-label", "Tracklist")
                    .at(whole),
            );
        }
        if rows_parent != body {
            out.push(el(rows_parent.clone(), Some(&body), "div").at(whole));
        }
        let first = keys::row_cell(&list.id, 0, "slot");
        let row0 = list
            .rows
            .iter()
            .find(|r| r.index == 0)
            .and_then(|r| r.wrapper_rects.map(|[slot, _]| slot).or(r.rect));
        let rect = match (list.header_rect, row0) {
            (Some(h), Some(r)) => Some(union(h, r)),
            (h, r) => h.or(r),
        };
        let mut slot = el(first.clone(), Some(&rows_parent), "div");
        if native {
            slot = slot.class("_nativeRowWrapper_20e35be");
        }
        out.push(slot.at(rect));
        first
    } else {
        let whole = match (list.header_rect, list.rect) {
            (Some(h), Some(r)) => Some(union(h, r)),
            (h, r) => h.or(r),
        };
        out.push(
            el(body.clone(), Some(&table), "div")
                .attr("role", "table")
                .attr("aria-label", "Tracklist")
                .at(whole),
        );
        body.clone()
    };
    out.push(
        el(header.clone(), Some(&header_parent), "div")
            .attr("role", "row")
            .modules(&["tableHeader"])
            .class("_smallText_a636ed6")
            .at(list.header_rect),
    );
    // TIDAL 2.46.0's headings (captured, a playlist's and an album's):
    // `span._<name>Column_[role=columnheader] > span._headerColumn_fed0322
    // ._trackcells-sort_ecf19dd._overline_70ce5b5 > span` with the words;
    // where the list sorts by them (a playlist's) the heading takes
    // `tabindex=0` and the inner span `_headerColumnSortable_8d4c2d3`, and
    // the title heading `_titleAndCoverColumn_cc5a4dd`. TIDAL 2.46.0 gives
    // none of them an id; the title, artist and time headings keep the
    // `headerColumn-*` ids of an earlier TIDAL that themes colour
    // (Inrixia's example). The album and date-added headings, with no id as
    // in TIDAL, are there only where the list shows those columns.
    let sortable = list.id.starts_with("playlist:");
    let title_classes: &[&str] = if sortable {
        &["_titleAndCoverColumn_cc5a4dd"]
    } else {
        &[]
    };
    let columns = [
        Some((
            "title-col",
            "titleColumn",
            title_classes,
            Some("header-title"),
            "Title",
            None,
        )),
        Some((
            "artist-col",
            "artistColumn",
            &[][..],
            Some("header-artist"),
            "Artist",
            None,
        )),
        list.album_header_rect
            .map(|r| ("album-col", "albumColumn", &[][..], None, "Album", Some(r))),
        list.added_header_rect.map(|r| {
            (
                "added-col",
                "dateAddedColumn",
                &["_ellipsisText_9e99400"][..],
                None,
                "Date added",
                Some(r),
            )
        }),
        Some((
            "time-col",
            "timeColumn",
            &[][..],
            Some("header-duration"),
            "Time",
            list.time_header_rect,
        )),
        list.bpm_header_rect
            .map(|r| ("bpm-col", "bpmColumn", &[][..], None, "BPM", Some(r))),
        list.key_header_rect
            .map(|r| ("key-col", "keyColumn", &[][..], None, "KEY", Some(r))),
    ];
    // TIDAL 2.47.0's heading row starts with the number's heading, `span.
    // _indexColumn_3ac64ab[role=columnheader]` with its `#`, and ends with
    // the buttons' empty `div._contextColumn_e03c0a9` (captured).
    // A heading the table drew: its box and its words' (the sort span and
    // the label are the words', TIDAL 2.47.0, measured).
    let drawn = |cell: &str| {
        list.header_cells
            .iter()
            .find(|(c, ..)| *c == cell)
            .map(|(_, head, words)| (*head, *words))
    };
    let index = format!("{table}:index-col");
    let index_box = drawn("index-col");
    out.push(
        el(index.clone(), Some(&header), "span")
            .class("_indexColumn_3ac64ab")
            .attr("role", "columnheader")
            .at(index_box.map(|b| b.0)),
    );
    let mut index_sort = el(format!("{index}:sort"), Some(&index), "span");
    if sortable {
        index_sort = index_sort.class("_headerColumnSortable_8d4c2d3");
    }
    out.push(
        index_sort
            .class("_headerColumn_fed0322 _trackcells-sort_ecf19dd _overline_70ce5b5")
            .at(index_box.map(|b| b.1)),
    );
    out.push(
        el(
            format!("{index}:label"),
            Some(&format!("{index}:sort")),
            "span",
        )
        .text("#")
        .at(index_box.map(|b| b.1)),
    );
    for (cell, module, classes, test, label, rect) in columns.into_iter().flatten() {
        let key = format!("{table}:{cell}");
        let boxes = drawn(cell);
        let rect = rect.or(boxes.map(|b| b.0));
        let words = boxes.map(|b| b.1).or(rect);
        let mut node = el(key.clone(), Some(&header), "span")
            .modules(&[module])
            .attr("role", "columnheader")
            .at(rect);
        for class in classes {
            node = node.class(*class);
        }
        // 2.47.0's time class beside 2.46.0's, which themes name.
        if module == "timeColumn" {
            node = node.class("_timeColumn_f70e963");
        }
        if let Some(test) = test {
            node = node.attr("id", format!("headerColumn-{test}")).test(test);
        }
        if sortable {
            node = node.attr("tabindex", "0");
        }
        out.push(node);
        // The label two levels down: Tidal Tags clones the time heading and
        // writes its own title into `firstChild.firstChild`.
        let sort = format!("{key}:sort");
        let mut inner = el(sort.clone(), Some(&key), "span");
        if sortable {
            inner = inner.class("_headerColumnSortable_8d4c2d3");
        }
        out.push(
            inner
                .class("_headerColumn_fed0322 _trackcells-sort_ecf19dd _overline_70ce5b5")
                .at(words),
        );
        out.push(
            el(format!("{key}:label"), Some(&sort), "span")
                .text(label)
                .at(words),
        );
    }
    let context_col_rect = drawn("context-col").map(|b| b.0).or_else(|| {
        let [_, hy, _, hh] = list.header_rect?;
        let [ax, _, aw, _] = list.rows.first().and_then(|r| r.actions_rect)?;
        Some([ax, hy, aw, hh])
    });
    out.push(
        el(format!("{table}:context-col"), Some(&header), "div")
            .modules(&["contextColumn"])
            .at(context_col_rect),
    );
    // TIDAL's list holds each row two boxes down, in a box of its own
    // after the header. An album's rows are all there (TIDAL 2.47.0,
    // captured): `div._nativeRowWrapper_20e35be > div[data-type=mediaItem]
    // > div._tableRow_` (Cotton Candy Nights' play button rules are nested
    // in `[class="_nativeRowWrapper_20e35be"]`, Synthwave '77 outlines
    // `[data-type="mediaItem"]`); a playlist's virtual list places them,
    // `div[style] > div[draggable] > div._tableRow_`. The cotton candy
    // family's `div:nth-child(1) > div > div { border-style: none }` takes
    // the line off the first rendered row only, as in TIDAL.
    for row in &list.rows {
        let key = keys::row(&list.id, row.index);
        let slot = format!("{key}:slot");
        let inner = format!("{key}:inner");
        let mut wrapper = el(slot.clone(), Some(&rows_parent), "div");
        let mut item = el(inner.clone(), Some(&slot), "div");
        if native {
            wrapper = wrapper.class("_nativeRowWrapper_20e35be");
        }
        if native || liked {
            item = item.attr("data-type", "mediaItem");
        }
        // The first row's wrapper holds the heading too (above).
        if !(joined && row.index == 0) {
            out.push(wrapper.at(row.wrapper_rects.map(|[slot, _]| slot).or(row.rect)));
        }
        out.push(
            item.attr("draggable", "true")
                .at(row.wrapper_rects.map(|[_, inner]| inner).or(row.rect)),
        );
        track_row_with_quality(out, &inner, &list.id, row, tier);
    }
}

/// An artist's Top Tracks (TIDAL 2.47.0, captured), not TIDAL's media table
/// but a plain `table._trackList_a129abb > thead > tr > th > span.wave-text-
/// caption-demi` and `tbody > tr[data-test=tracklist-row--selected-false]
/// ._rowContainer_ebb4cfc`, so `div[data-test=tracklist-row]` finds nothing
/// on this page. The keys are the media table's: what the rows draw from
/// them does not depend on the markup. Where the songs have been analysed
/// `th._bpmColumn_3455955` and `th._keyColumn_5b80b57` follow the time
/// heading; what TIDAL's rows hold under them was not captured.
fn artist_track_table(out: &mut Vec<HostNode>, parent: &str, list: &TrackList) {
    let table = keys::list(&list.id);
    out.push(
        el(table.clone(), Some(parent), "table")
            .class("_trackList_a129abb")
            .at(list.rect),
    );
    let head = format!("{table}:header");
    let head_row = format!("{table}:header-row");
    out.push(el(head.clone(), Some(&table), "thead").at(list.header_rect));
    out.push(el(head_row.clone(), Some(&head), "tr").at(list.header_rect));
    let headings = [
        ("image-col", None, None, None),
        ("title-col", None, Some("TITLE"), None),
        ("artist-col", None, Some("ARTIST"), None),
        (
            "album-col",
            Some("_albumColumn_c27d9b5"),
            list.album_header_rect.map(|_| "ALBUM"),
            list.album_header_rect,
        ),
        (
            "time-col",
            Some("_timeColumn_8597490"),
            Some("TIME"),
            list.time_header_rect,
        ),
        (
            "bpm-col",
            Some("_bpmColumn_3455955"),
            list.bpm_header_rect.map(|_| "BPM"),
            list.bpm_header_rect,
        ),
        (
            "key-col",
            Some("_keyColumn_5b80b57"),
            list.key_header_rect.map(|_| "KEY"),
            list.key_header_rect,
        ),
        ("buttons-col", None, None, None),
    ];
    for (cell, class, words, rect) in headings {
        // BPM and KEY are headings only where the table shows them.
        if matches!(cell, "bpm-col" | "key-col") && rect.is_none() {
            continue;
        }
        let key = format!("{table}:{cell}");
        // The heading as drawn: its box and its words' (TIDAL's `th` round
        // the label's `span`).
        let drawn = list
            .header_cells
            .iter()
            .find(|(c, ..)| c == cell)
            .map(|(_, head, words)| (*head, *words));
        let mut heading = el(key.clone(), Some(&head_row), "th").at(rect.or(drawn.map(|d| d.0)));
        if let Some(class) = class {
            heading = heading.class(class);
        }
        out.push(heading);
        if let Some(words) = words {
            out.push(
                el(format!("{key}:label"), Some(&key), "span")
                    .class("wave-text-caption-demi")
                    .text(words)
                    .at(drawn.map(|d| d.1).or(rect)),
            );
        }
    }
    let body = format!("{table}:rows");
    out.push(el(body.clone(), Some(&table), "tbody").at(list.rect));
    for row in &list.rows {
        artist_track_row(out, &body, &list.id, row);
    }
}

/// A row of [`artist_track_table`] (TIDAL 2.47.0, captured): the cover is
/// the row's play button, the artists are there twice (in the title's
/// cell for a narrow window) and the buttons have tests of their own.
fn artist_track_row(out: &mut Vec<HostNode>, parent: &str, list: &str, row: &TrackRow) {
    let key = keys::row(list, row.index);
    let cell = |name: &str| keys::row_cell(list, row.index, name);
    let mut node = el(key.clone(), Some(parent), "tr")
        .class("_rowContainer_ebb4cfc")
        .test(if row.selected {
            "tracklist-row--selected-true"
        } else {
            "tracklist-row--selected-false"
        })
        .attr("data-track-id", row.track_id.clone())
        .attr("data-index", row.index.to_string())
        .attr(
            "data-test-is-playing",
            if row.playing { "true" } else { "false" },
        )
        .at(row.rect);
    if row.selected {
        node = node.attr("aria-selected", "true");
    }
    if row.playing {
        node = node
            .class("_tableRowIsPlaying_a59b9fa")
            .attr("data-playing", "true");
    }
    out.push(node);
    if row.image_rect.is_some() {
        out.push(
            el(cell("image-col"), Some(&key), "td")
                .class("_imageColumn_b092fce")
                .at(row.image_rect),
        );
        out.push(
            el(cell("image"), Some(&cell("image-col")), "button")
                .class("_imageContainer_c364a1f")
                .test(format!("image-container-track-{}", row.track_id))
                .attr("aria-label", "Play")
                .at(row.image_rect),
        );
        out.push(
            el(cell("image-img"), Some(&cell("image")), "img")
                .class("_image_145331a")
                .at(row.image_rect),
        );
        out.push(
            el(cell("image-icon"), Some(&cell("image")), "div")
                .class("_iconWrapper_90b1b8c")
                .at(row.image_rect),
        );
    }
    let link = |key: String, parent: &str, a: &Link| {
        el(key, Some(parent), "a")
            .class("_item_39605ae")
            .class("_link_6a45a19")
            .test("grid-item-detail-text-title-artist")
            .attr("aria-label", a.name.clone())
            .attr("title", a.name.clone())
            .attr("href", format!("/artist/{}", a.id))
            .text(a.name.clone())
    };
    let title = cell("title");
    out.push(
        el(title.clone(), Some(&key), "td")
            .class("_titleColumn_6ea01af")
            .at(row.title_rect),
    );
    let title_wrap = cell("title-wrap");
    out.push(
        el(title_wrap.clone(), Some(&title), "div")
            .class("_textAndBadges_571ba9c")
            .at(row.title_rect),
    );
    out.push(
        el(cell("title-text"), Some(&title_wrap), "span")
            .class("wave-text-description-medium")
            .class("_title_29c2df5")
            .text(row.title.clone())
            .at(row.title_rect),
    );
    if row.explicit {
        out.push(
            el(cell("explicit"), Some(&title_wrap), "i")
                .class("_badge_57d1ccb _explicitBadge_b93510b")
                .test("explicit-badge")
                .attr("title", "Explicit"),
        );
        out.push(el(cell("explicit-icon"), Some(&cell("explicit")), "svg"));
    }
    // The title cell's own copy of the artists, which TIDAL shows only in a
    // narrow window.
    out.push(el(cell("title-artists"), Some(&title), "div").class("_artistInTitleColumn_70efb8b"));
    out.push(
        el(
            cell("title-artists-text"),
            Some(&cell("title-artists")),
            "span",
        )
        .class("_artists_7ff7103"),
    );
    for (i, a) in row.artists.iter().enumerate() {
        out.push(link(
            cell(&format!("title-artist:{i}")),
            &cell("title-artists-text"),
            a,
        ));
    }
    let artist = cell("artist");
    out.push(
        el(artist.clone(), Some(&key), "td")
            .class("_artistColumn_bdedbdc")
            .at(row.artist_rect),
    );
    let artist_text = cell("artist-text");
    out.push(
        el(artist_text.clone(), Some(&artist), "span")
            .class("wave-text-description-medium")
            .class("_artistColumnText_94b4400")
            .at(row.artist_rect),
    );
    for (i, a) in row.artists.iter().enumerate() {
        out.push(
            link(format!("{artist}:{i}"), &artist_text, a).at(row
                .artist_links
                .get(i)
                .copied()
                .flatten()),
        );
    }
    if let Some(album) = &row.album {
        out.push(
            el(cell("album"), Some(&key), "td")
                .class("_albumColumn_06244a0")
                .at(row.album_rect),
        );
        out.push(
            el(cell("album-text"), Some(&cell("album")), "span")
                .class("wave-text-description-medium")
                .at(row.album_words),
        );
        out.push(
            el(cell("album-link"), Some(&cell("album-text")), "a")
                .class("_link_6a45a19")
                .test("table-cell-album")
                .attr("aria-label", album.name.clone())
                .attr("title", album.name.clone())
                .attr("href", format!("/album/{}", album.id))
                .text(album.name.clone())
                .at(row.album_words),
        );
    }
    out.push(
        el(cell("duration"), Some(&key), "td")
            .class("_timeColumn_3cd7564")
            .text(row.duration.map(format_time).unwrap_or_default())
            .at(row.duration_rect),
    );
    push_dj_cells(out, &key, list, row, true);
    let context = cell("context");
    out.push(
        el(context.clone(), Some(&key), "td")
            .class("_buttonColumn_8079e7d")
            .at(row.actions_rect),
    );
    let [menu, add, heart] = row.buttons;
    out.push(
        el(cell("menu"), Some(&context), "button")
            .class("_button_a3412d0")
            .class("_contextButton_8b81bec")
            .test(format!("tracklist-id-{}-context-menu-button", row.track_id))
            .attr("aria-label", "Show options")
            .attr("title", "Show options")
            .attr("data-type", "contextmenu-open")
            .at(menu.or(row.actions_rect)),
    );
    out.push(
        el(cell("add"), Some(&context), "button")
            .class("_button_c25ce4d")
            .class("_addButton_4866183")
            .test("tracklist-add-to-playlist")
            .attr("aria-label", "Add to playlist")
            .attr("title", "Add to playlist")
            .attr("data-type", "media-table__row--add-to-playlist")
            .at(add),
    );
    let saved = row.saved == Some(true);
    out.push(
        el(cell("favorite"), Some(&context), "button")
            .class("_button_c372e89")
            .class(if saved {
                "_favorite_e54272d"
            } else {
                "_gray_c82f8e6"
            })
            .class("_favoriteButton_4a8bf40")
            .test(format!("tracklist-save-item-{}", row.track_id))
            .attr("role", "switch")
            .attr("aria-checked", if saved { "true" } else { "false" })
            .attr(
                "aria-label",
                if saved {
                    "Remove from My Collection"
                } else {
                    "Add to My Collection"
                },
            )
            .at(heart),
    );
    row_button_icons(out, &cell, [row.actions_rect, add, heart]);
}

/// Each row button's glyph, TIDAL 2.47.0's `button > svg._icon_77f3f89`
/// (`<cell>-icon`): TIDAL's class rules colour the button, and a theme's
/// lighter rule (Meteor Night's `* { color }`) reaches the glyph in it,
/// which has no colour of its own.
fn row_button_icons(
    out: &mut Vec<HostNode>,
    cell: &dyn Fn(&str) -> String,
    rects: [Option<Rect>; 3],
) {
    for (name, at) in ["menu", "add", "favorite"].into_iter().zip(rects) {
        out.push(
            el(cell(&format!("{name}-icon")), Some(&cell(name)), "svg")
                .class("_icon_77f3f89")
                .at(at),
        );
    }
}

/// TIDAL 2.49.0 `MarketPill` CSS module classes for a Camelot badge status
/// (`market-DUm4Q9eu.js`: `_marketPill_mgnrp_3 _small_mgnrp_44 _<status>_mgnrp_<n>`).
fn market_pill_classes(status: &str) -> &'static str {
    match status {
        "insight" => "_marketPill_mgnrp_3 _small_mgnrp_44 _insight_mgnrp_160",
        "emphasis" => "_marketPill_mgnrp_3 _small_mgnrp_44 _emphasis_mgnrp_84",
        "success" => "_marketPill_mgnrp_3 _small_mgnrp_44 _success_mgnrp_103",
        "warning" => "_marketPill_mgnrp_3 _small_mgnrp_44 _warning_mgnrp_122",
        "critical" => "_marketPill_mgnrp_3 _small_mgnrp_44 _critical_mgnrp_141",
        "alpha" => "_marketPill_mgnrp_3 _small_mgnrp_44 _alpha_mgnrp_179",
        _ => "_marketPill_mgnrp_3 _small_mgnrp_44 _normal_mgnrp_65",
    }
}

/// Emits TIDAL 2.49.0 BPM and KEY cells (`div[role=cell]` in virtualized track
/// lists, `td` in Artist Top Tracks tables), including the `MarketPill` badge
/// when alphanumeric Camelot keys are active and plain `<span>` text otherwise.
fn push_dj_cells(
    out: &mut Vec<HostNode>,
    parent: &str,
    list: &str,
    row: &TrackRow,
    table_cell: bool,
) {
    let cell = |name: &str| keys::row_cell(list, row.index, name);
    let tag = if table_cell { "td" } else { "div" };
    if row.bpm_rect.is_some() {
        let mut bpm = el(cell("bpm"), Some(parent), tag)
            .modules(&["bpmColumn"])
            .at(row.bpm_rect);
        if table_cell {
            bpm = bpm.class("_bpmColumn_3455955");
        } else {
            bpm = bpm.test("track-row-bpm").attr("role", "cell");
        }
        if let Some(text) = &row.bpm_text {
            bpm = bpm.text(text.clone());
        }
        out.push(bpm);
    }
    if row.key_rect.is_some() {
        let key_cell = cell("key");
        let mut key_el = el(key_cell.clone(), Some(parent), tag)
            .modules(&["keyColumn"])
            .at(row.key_rect);
        if table_cell {
            key_el = key_el.class("_keyColumn_5b80b57");
        } else {
            key_el = key_el.test("track-row-key").attr("role", "cell");
        }
        out.push(key_el);
        if let Some(status) = row.key_pill_status {
            let wrap = cell("key-wrap");
            let pill = cell("key-pill");
            let pill_rect = row.key_pill_rect.or(row.key_rect);
            out.push(el(wrap.clone(), Some(&key_cell), "span").at(pill_rect));
            out.push(
                el(pill.clone(), Some(&wrap), "div")
                    .class(market_pill_classes(status))
                    .at(pill_rect),
            );
            let mut label = el(cell("key-pill-label"), Some(&pill), "span")
                .class("_label_mgnrp_21")
                .at(pill_rect);
            if let Some(text) = &row.key_text {
                label = label.text(text.clone());
            }
            out.push(label);
        } else if let Some(text) = &row.key_text {
            out.push(
                el(cell("key-wrap"), Some(&key_cell), "span")
                    .text(text.clone())
                    .at(row.key_rect),
            );
        }
    }
}

/// `div[data-test=tracklist-row]` and its cells, in `parent`.
pub fn track_row(out: &mut Vec<HostNode>, parent: &str, list: &str, row: &TrackRow) {
    track_row_with_quality(out, parent, list, row, QualityTier::High);
}

fn track_row_with_quality(
    out: &mut Vec<HostNode>,
    parent: &str,
    list: &str,
    row: &TrackRow,
    tier: QualityTier,
) {
    let key = keys::row(list, row.index);
    let cell = |name: &str| keys::row_cell(list, row.index, name);
    let mut node = el(key.clone(), Some(parent), "div")
        .modules(&["tableRow"])
        .test("tracklist-row")
        .attr("role", "row")
        .attr("tabindex", "0")
        .attr("data-type", "media-table__row")
        .attr("data-track-id", row.track_id.clone())
        .attr("data-track--content-id", row.track_id.clone())
        .attr("data-item-id", row.track_id.clone())
        .attr("data-index", row.index.to_string())
        .attr("aria-rowindex", (row.index + 1).to_string())
        .attr("data-test-is-playing", row.playing.to_string())
        .at(row.rect);
    // An album's rows carry their track number (TIDAL 2.46.0, captured; a
    // playlist's do not).
    if let Some(number) = row.number.filter(|_| list.starts_with("album:")) {
        node = node.attr("data-test-track-number", number.to_string());
    }
    if row.selected {
        node = node
            .modules(&["tableRowSelected"])
            .attr("aria-selected", "true");
    }
    if row.playing {
        // TIDAL 2.46.0 marks the playing row `._tableRowIsPlaying_a59b9fa`
        // (captured; TidalCustomTheme's `[class*=_tableRowIsPlaying_]`).
        node = node
            .class("_tableRowIsPlaying_a59b9fa")
            .attr("data-playing", "true");
    }
    out.push(node);
    // The index column first: `div._indexColumn_3ac64ab[role=cell] >
    // span[data-test=mt-index-col] > span._indexNumber_de640b9` with the
    // number, then `div._overlayIconWrapper_6331eb1 > button._playButton_
    // [data-test=play-button]`, titled Play (TIDAL 2.46.0, captured).
    if let Some(number) = row.number {
        let column = cell("index-col");
        let index = cell("index");
        let overlay = cell("index-overlay");
        out.push(
            el(column.clone(), Some(&key), "div")
                .class("_indexColumn_3ac64ab")
                .attr("role", "cell")
                .attr("tabindex", "0")
                .at(row.number_rect),
        );
        // The span and the number are the number's words (TIDAL 2.47.0,
        // measured); the play button's box is the column's.
        let words = row.number_words.or(row.number_rect);
        out.push(
            el(index.clone(), Some(&column), "span")
                .test("mt-index-col")
                .at(words),
        );
        // The number itself 18 high in the span's 20 (measured).
        let number_box = match row.number_words {
            Some([x, y, w, _]) => Some([x, y + 1.0, w, 18.0]),
            None => row.number_rect,
        };
        out.push(
            el(cell("index-number"), Some(&index), "span")
                .class("_indexNumber_de640b9")
                .attr("data-test-is-playing", row.playing.to_string())
                .text(number.to_string())
                .at(number_box),
        );
        out.push(
            el(overlay.clone(), Some(&index), "div")
                .class("_overlayIconWrapper_6331eb1")
                .at(row.number_rect),
        );
        out.push(
            el(cell("play"), Some(&overlay), "button")
                .class("_playButton_4942431 _noPadding_9cb3eea _iconButton_4b3ed40 _notCircleIcon_dad7d82")
                .attr("style", ICON_BUTTON_SIZE)
                .test("play-button")
                .attr("data-type", "button__play")
                .attr("aria-label", "Play")
                .attr("title", "Play")
                .attr("type", "button")
                .at(row.number_rect),
        );
        out.push(el(cell("play-icon"), Some(&cell("play")), "svg").class("_icon_77f3f89"));
        if row.playing {
            let mut indicator = el(cell("playing-indicator"), Some(&overlay), "svg")
                .test("current-playing-indicator")
                .class("_icon_77f3f89 _soundbarIcon_a5393b4");
            if let Some(cls) = tier.sidebar_class() {
                indicator = indicator.class(cls);
            }
            out.push(indicator.at(row.number_rect));
        }
    }
    // The thumbnail, TIDAL 2.47.0's (captured on a playlist and the
    // songs): `div._coverColumn_0ef67fe[role=cell] > figure[data-test=
    // mt-cover-col] > img._coverImage_1b29507._image_145331a` and the
    // cover's own play button, `div._overlayIconWrapperAlbum_1b1a609 >
    // button._invisiblePlayButton_53eb685`. The column and the figure keep
    // 2.46.0's `_imageColumn_b092fce` and `_imageContainer_c364a1f`, which
    // themes name (Cotton Candy Nights' 8px corners).
    if let Some(image) = row.image_rect {
        let column = cell("image-col");
        let figure = cell("image");
        let overlay = cell("image-overlay");
        // The column as high as the row, the figure the picture.
        let column_rect = row
            .rect
            .map(|r| [image[0], r[1], image[2], r[3]])
            .or(Some(image));
        out.push(
            el(column.clone(), Some(&key), "div")
                .class("_coverColumn_0ef67fe")
                .class("_imageColumn_b092fce")
                .attr("role", "cell")
                .at(column_rect),
        );
        out.push(
            el(figure.clone(), Some(&column), "figure")
                .test("mt-cover-col")
                .class("_imageContainer_c364a1f")
                .at(Some(image)),
        );
        out.push(
            el(cell("image-img"), Some(&figure), "img")
                .class("_coverImage_1b29507 _image_145331a")
                .at(Some(image)),
        );
        out.push(
            el(overlay.clone(), Some(&figure), "div").class("_overlayIconWrapperAlbum_1b1a609"),
        );
        out.push(
            el(cell("image-play"), Some(&overlay), "button")
                .class("_playButton_4942431 _invisiblePlayButton_53eb685 _noPadding_9cb3eea _iconButton_4b3ed40 _notCircleIcon_dad7d82")
                .attr("style", ICON_BUTTON_SIZE)
                .test("play-button")
                .attr("data-type", "button__play")
                .attr("aria-label", "Play")
                .attr("title", "Play")
                .attr("type", "button"),
        );
        out.push(
            el(cell("image-play-icon"), Some(&cell("image-play")), "svg").class("_icon_77f3f89"),
        );
        if row.playing && row.number.is_none() {
            let mut indicator = el(cell("playing-indicator"), Some(&overlay), "svg")
                .test("current-playing-indicator")
                .class("_icon_77f3f89 _soundbarIcon_a5393b4");
            if let Some(cls) = tier.sidebar_class() {
                indicator = indicator.class(cls);
            }
            out.push(indicator.at(Some(image)));
        }
    }
    let title = cell("title");
    out.push(
        el(title.clone(), Some(&key), "div")
            .modules(&["titleColumn"])
            // TIDAL's cells carry ids (`titleCell...`, `albumText...`,
            // `timeColumn...`, `contributionText...`) that themes name with
            // `[id^=...]` (Inrixia's example theme); the number keeps them
            // apart.
            .attr("id", format!("titleCell-{}", row.index))
            .test("table-row-title")
            .attr("role", "cell")
            .at(row.title_rect),
    );
    // TIDAL 2.46.0 holds the title one box further down, in
    // `div._flexWrapper_9d7a784._titleCell_e18305f` (captured), which rules
    // name (`._titleCell_._flexWrapper_ > ._titleText_`, `[class*=
    // _tableRowIsPlaying_]>div>div>span`).
    let title_wrap = cell("title-wrap");
    out.push(
        el(title_wrap.clone(), Some(&title), "div")
            .modules(&["flexWrapper", "titleCell"])
            .at(row.title_wrap.or(row.title_rect)),
    );
    // The title's words sit in the span itself, not in a link (TIDAL
    // 2.48.0: `span._titleText_51cccae.table--inactive-title[data-id]
    // [title]`), so a theme's `a { color }` does not reach them and its
    // `[class*="active"]` does (Catppuccin Mocha Blue's blue titles). The
    // playing row's title keeps that class and adds the playing song's
    // quality (`_textMax_002bfe5` for Max, `_textHigh_bbc1075` for lossless,
    // plain for lossy).
    let mut title_text = el(cell("title-text"), Some(&title_wrap), "span").modules(&["titleText"]);
    if row.playing
        && let Some(cls) = tier.track_title_class()
    {
        title_text = title_text.class(cls);
    }
    out.push(
        title_text
            .class("table--inactive-title")
            .test("table-cell-title")
            .attr("data-id", row.track_id.clone())
            .attr("title", row.title.clone())
            .text(row.title.clone())
            .at(row.title_words.or(row.title_rect)),
    );
    // An explicit song's badge follows the title in its wrapper (TIDAL
    // 2.46.0: `i._badge_57d1ccb._explicitBadge_b93510b[data-test=
    // explicit-badge][title=Explicit]`, captured).
    if row.explicit {
        let badges = cell("badges");
        out.push(
            el(badges.clone(), Some(&title_wrap), "span")
                .class("_badges_109b255")
                .at(row.explicit_rect),
        );
        out.push(
            el(cell("explicit"), Some(&badges), "i")
                .class("_badge_57d1ccb _explicitBadge_b93510b")
                .test("explicit-badge")
                .attr("title", "Explicit")
                .at(row.explicit_rect),
        );
        out.push(el(cell("explicit-icon"), Some(&cell("explicit")), "svg").at(row.explicit_rect));
    }
    let artist = cell("artist");
    out.push(
        el(artist.clone(), Some(&key), "div")
            .modules(&["artistColumn"])
            .attr("id", format!("contributionText-{}", row.index))
            .test("track-row-artist")
            .attr("role", "cell")
            .at(row.artist_rect),
    );
    // TIDAL 2.47.0 (captured on an album, a playlist and the songs): the
    // artists' links in `span._artistText_a1c7611`, each
    // `a._item_39605ae._link_6a45a19[data-test=grid-item-detail-text-title-artist]`.
    let artist_text = cell("artist-text");
    out.push(
        el(artist_text.clone(), Some(&artist), "span")
            .class("_artistText_a1c7611")
            .at(row.artist_words.or(row.artist_rect)),
    );
    // A lone artist's link is the words' box.
    let lone = (row.artists.len() == 1)
        .then_some(row.artist_words)
        .flatten();
    for (i, a) in row.artists.iter().enumerate() {
        out.push(
            el(format!("{artist}:{i}"), Some(&artist_text), "a")
                .class("_item_39605ae _link_6a45a19")
                .test("grid-item-detail-text-title-artist")
                .attr("href", format!("/artist/{}", a.id))
                .text(a.name.clone())
                .at(row.artist_links.get(i).copied().flatten().or(lone)),
        );
    }
    if let Some(album) = &row.album {
        out.push(
            el(cell("album"), Some(&key), "div")
                .modules(&["albumColumn"])
                .attr("id", format!("albumText-{}", row.index))
                .test("track-row-album")
                .attr("role", "cell")
                .at(row.album_rect),
        );
        out.push(
            el(cell("album-link"), Some(&cell("album")), "a")
                .test("table-cell-album")
                .class("_albumText_ddf6a0e _link_6a45a19")
                .attr("href", format!("/album/{}", album.id))
                .text(album.name.clone())
                .at(row.album_words),
        );
    }
    // A playlist's Added by and Date added cells, between the album and the
    // time: text in the row's gridcells, which a rule on the row's `div`s
    // colours as TIDAL's (scroll-to-playing's playing row).
    if let Some(by) = &row.added_by {
        out.push(
            el(cell("added-by"), Some(&key), "div")
                .modules(&["addedByColumn"])
                .attr("role", "cell")
                .text(by.clone()),
        );
    }
    if let Some(added) = &row.added {
        out.push(
            el(cell("date-added"), Some(&key), "div")
                .modules(&["dateAddedColumn"])
                .class("_ellipsisText_9e99400")
                .test("track-row-date-added")
                .attr("role", "cell")
                .at(row.added_rect),
        );
        // The words in a `time` (TIDAL 2.47.0, captured).
        out.push(
            el(cell("added-time"), Some(&cell("date-added")), "time")
                .text(added.clone())
                .at(row.added_words),
        );
    }
    out.push(
        el(cell("duration"), Some(&key), "div")
            .modules(&["timeColumn"])
            .class("_timeColumn_f70e963")
            .attr("id", format!("timeColumn-{}", row.index))
            .test("duration")
            .attr("role", "cell")
            .at(row.duration_rect),
    );
    out.push(
        el(cell("duration-time"), Some(&cell("duration")), "time")
            .text(row.duration.map(format_time).unwrap_or_default())
            .at(row.duration_words),
    );
    push_dj_cells(out, &key, list, row, false);
    let context = cell("context");
    out.push(
        el(context.clone(), Some(&key), "div")
            .modules(&["contextColumn"])
            .attr("role", "cell")
            .at(row.actions_rect),
    );
    out.push(
        el(cell("actions"), Some(&context), "div")
            .modules(&["flexWrapper"])
            .at(row.actions_rect),
    );
    // TIDAL 2.46.0's row buttons (captured), in its order: "…" (`.click()`
    // on it opens the row's menu), add to playlist and the heart.
    let [menu, add, heart] = row.buttons;
    out.push(
        el(cell("menu"), Some(&cell("actions")), "button")
            .class("_contextMenuButton_4c9ff38")
            .test("context-menu-button")
            .attr("data-id", row.track_id.clone())
            .attr("aria-label", "Show options")
            .attr("title", "Show options")
            .attr("type", "button")
            .attr("data-type", "contextmenu-open")
            .at(menu.or(row.actions_rect)),
    );
    out.push(
        el(cell("add"), Some(&cell("actions")), "button")
            .class("_button_c25ce4d _addToPlaylistButton_066d0f8")
            .test("add-to-playlist-button")
            .attr("aria-label", "Add to playlist")
            .attr("title", "Add to playlist")
            .attr("type", "button")
            .attr("data-type", "media-table__row--add-to-playlist")
            .at(add),
    );
    // The heart says whether the song is in the collection: TIDAL 2.47.0's
    // is `._gray_c82f8e6` until liked and has no liked class after (not the
    // player bar's `_favorite_e54272d`, which TIDAL's sheet colours in the
    // accent).
    let saved = row.saved == Some(true);
    let mut heart_button =
        el(cell("favorite"), Some(&cell("actions")), "button").class("_button_c372e89");
    if !saved {
        heart_button = heart_button.class("_gray_c82f8e6");
    }
    out.push(
        heart_button
            .class("_favoriteButton_499c518")
            .test("add-to-favorites-button")
            .attr("role", "switch")
            .attr("aria-checked", saved.to_string())
            .attr(
                "aria-label",
                if saved {
                    "Remove from My Collection"
                } else {
                    "Add to My Collection"
                },
            )
            .attr("type", "button")
            .attr("data-status", "closed")
            .at(heart),
    );
    row_button_icons(out, &cell, [menu.or(row.actions_rect), add, heart]);
    if row.block_rect.is_some() {
        let block = cell("block");
        out.push(
            el(block.clone(), Some(&cell("actions")), "button")
                .class("_blockButton_2e4f184")
                .test("block")
                .attr("aria-label", "Block")
                .attr("title", "Block")
                .attr("type", "button")
                .at(row.block_rect),
        );
        out.push(
            el(cell("block-icon"), Some(&block), "svg")
                .modules(&["icon"])
                .at(centered_icon_rect(row.block_rect, 16.0)),
        );
    }
}

/// The modules on the player's quality badge for a TIDAL quality. As
/// TIDAL 2.46.0's (its bundle, `m1e`): `_max_` for HI_RES and
/// HI_RES_LOSSLESS, `_high_` for LOSSLESS alone, and `_badge_` alone for
/// the lossy HIGH and LOW.
fn badge(quality: &str) -> &'static [&'static str] {
    match quality.to_ascii_uppercase().as_str() {
        "HI_RES_LOSSLESS" | "HI_RES" | "MAX" => &["badge", "max"],
        "LOSSLESS" => &["badge", "high"],
        _ => &["badge"],
    }
}

/// The words of TIDAL 2.46.0's badge for a quality without figures (its
/// bundle, `m1e`): a lossy quality's bit rate, else its `quality_low`
/// string in capitals.
fn badge_words(quality: &str) -> &'static str {
    match quality {
        "HIGH" => "320 kbps",
        "LOW" => "96 kbps",
        _ => "LOW",
    }
}

/// The badge's gradient layer TIDAL 2.46.0's index sheet shows for
/// `quality` (its key): the low one, `._high_ ._gradientHigh_` for LOSSLESS
/// and `._max_ ._gradientMax_` for HI_RES and HI_RES_LOSSLESS; the other
/// two are there at `opacity: 0`.
pub fn shown_quality_gradient(quality: &str) -> &'static str {
    match badge(quality) {
        [_, "max"] => keys::QUALITY_GRADIENT_MAX,
        [_, "high"] => keys::QUALITY_GRADIENT_HIGH,
        _ => keys::QUALITY_GRADIENT_LOW,
    }
}

/// TIDAL 2.46.0's Collection submenu after its button (captured):
/// `div._submenu_1951fe4[role=menu][tabindex=-1]` (`opacity: 0` until
/// `_visible_c258a15`), each page
/// `a[data-test=sidebar-collection-<page>][role=menuitem]._submenuItem_3d0e609`
/// (`_active_c099c70` for the page shown) holding its icon and
/// `span._label_cd5bc9e` with its name, there whether the submenu is open
/// or not (plugins rewrite the names as the page loads). With the
/// collection in the sidebar TIDAL renders no submenu
/// ([`collection_section`]).
fn collection_submenu(out: &mut Vec<HostNode>, side: &Sidebar) {
    use keys::*;
    let mut submenu = el(COLLECTION_SUBMENU, Some(COLLECTION_WRAPPER), "div")
        .class("_submenu_1951fe4")
        .attr("role", "menu")
        .attr("tabindex", "-1")
        .at(side.submenu_rect);
    if side.submenu_rect.is_some() {
        submenu = submenu.class("_visible_c258a15");
    }
    out.push(submenu);
    for item in &side.submenu {
        let key = sidebar_item(&item.test);
        let mut link = el(key.clone(), Some(COLLECTION_SUBMENU), "a")
            .class("_submenuItem_3d0e609")
            .test(item.test.clone())
            .attr("role", "menuitem")
            .attr("href", item.href.clone())
            .at(item.rect);
        if item.active {
            link = link.class("_active_c099c70");
        }
        out.push(link);
        let icon = sidebar_item_icon(&item.test);
        if item.test == "sidebar-collection-purchases" {
            // Purchases has TIDAL's badge round its icon.
            let badge = format!("{key}:badge");
            out.push(
                el(badge.clone(), Some(&key), "span")
                    .class("_root_da7d9a8 _blendPlate_ffaa09d _innerTagBoost_ef18089 _purchaseBadgeIcon_af129c9"),
            );
            out.push(el(icon, Some(&badge), "svg"));
        } else {
            out.push(el(icon, Some(&key), "svg").class("_icon_77f3f89 _icon_9b8e2a8"));
        }
        out.push(
            el(sidebar_item_label(&item.test), Some(&key), "span")
                .class("_marketText_1lyag_1 _semibold20_1lyag_246 _label_cd5bc9e")
                .text(item.label.clone())
                .at(item.rect),
        );
    }
}

/// TIDAL 2.46.0's Collection section, with the collection in the sidebar
/// (its bundle: `pinCollectionToSidebar` renders this first in the list's
/// scroll area and no Collection submenu): `div._collectionSection_d0e664b`
/// holding the heading (`div._sectionHeader_f4932eb` in medium-20 type,
/// `_collapsed_c94e713` on the rail) and each page as a navigation row like
/// Music's, `a._navigationItem_4e9deae[data-test=sidebar-collection-<page>]`
/// with its small icon (`_smallIcon_e87c031`) and `span._title_f46b277`
/// holding its name, which plugins rewrite.
fn collection_section(out: &mut Vec<HostNode>, section: &CollectionSection, collapsed: bool) {
    use keys::*;
    let span = section
        .heading
        .into_iter()
        .chain(section.rows.iter().filter_map(|r| r.rect))
        .reduce(|a, b| {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = (
                (a[0] + a[2]).max(b[0] + b[2]),
                (a[1] + a[3]).max(b[1] + b[3]),
            );
            [x0, y0, x1 - x0, y1 - y0]
        });
    out.push(
        el(COLLECTION_SECTION, Some(LIST_INNER), "div")
            .class("_collectionSection_d0e664b")
            .at(span),
    );
    let mut header = el(COLLECTION_SECTION_HEADER, Some(COLLECTION_SECTION), "div")
        .class("_marketText_1lyag_1 _medium20_1lyag_192 _sectionHeader_f4932eb");
    if collapsed {
        header = header.class("_collapsed_c94e713");
    }
    out.push(header.text(section.title.clone()).at(section.heading));
    for row in &section.rows {
        let key = sidebar_item(&row.test);
        // TIDAL's class list exactly, which themes name whole.
        let mut node = el(key.clone(), Some(COLLECTION_SECTION), "a")
            .class("_navigationItem_4e9deae")
            .test(row.test.clone())
            .at(row.rect);
        if row.selected {
            node = node.class("_selected_29027d1").attr("aria-current", "page");
        }
        if let Some(href) = &row.href {
            node = node.attr("href", href.clone());
        }
        out.push(node);
        out.push(
            el(sidebar_item_icon(&row.test), Some(&key), "svg")
                .class("_icon_77f3f89 _icon_b8b52c1 _smallIcon_e87c031"),
        );
        out.push(
            el(sidebar_item_label(&row.test), Some(&key), "span")
                .class("_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277")
                .text(row.label.clone())
                .at(row
                    .rect
                    .map(|[x, y, w, h]| [x + 40.0, y, (w - 40.0).max(0.0), h])),
        );
    }
}

/// `#footerPlayer[data-test=footer-player]` (census d, "Player bar").
pub fn player_bar(out: &mut Vec<HostNode>, p: &PlayerBar, fullscreen: bool) {
    use PlayerPart as P;
    use keys::*;
    let mut footer = el(FOOTER, Some(SHELL), "div")
        .modules(&["player"])
        .id("footerPlayer")
        .test("footer-player")
        .attr(
            "data-test-playback-state",
            if p.playing { "PLAYING" } else { "NOT_PLAYING" },
        )
        .at(p.rect);
    // TIDAL 2.46.0's own class names its state: `nowPlayingVisible`,
    // plain, over the view (the themes' `[class="_player_8c80ae6
    // nowPlayingVisible _notFullscreen_60c5a14"]`), and the playback state.
    if p.now_playing_visible {
        footer = footer.class("nowPlayingVisible");
    }
    // `[class="_player_8c80ae6 _notFullscreen_60c5a14"]`: the cotton candy
    // themes style the bar's insides under it.
    if !fullscreen {
        footer = footer.modules(&["notFullscreen"]);
    }
    out.push(footer);
    out.push(
        el(PLAYER_CONTENT, Some(FOOTER), "div")
            .modules(&["playerContent"])
            .at(p.rect),
    );

    // Left: cover, title, artist, quality, favourite.
    out.push(
        el(TRACK_INFO, Some(PLAYER_CONTENT), "div")
            .class("_trackInfo_739e710")
            .test("track-info")
            .attr("data-type", "mediaItem")
            .at(p.rect(P::TrackInfo)),
    );
    // TIDAL 2.47.0 (captured): the toggle is `button._artworkContainer_
    // 3cdbf46` round `figure._artwork_633cf14` (themes dim the cover under
    // the pointer with `._artworkContainer_3cdbf46:hover ._artwork_633cf14`);
    // the figure keeps 2.46.0's `_artwork_941d1cf` too. TIDAL's script
    // animates it with framer-motion (`animate: {filter, opacity, scale,
    // y}`), which writes those inline: a theme's rule needs `!important`.
    out.push(
        el(NOW_PLAYING_TOGGLE, Some(TRACK_INFO), "button")
            .modules(&["artworkContainer"])
            .test("player-details-toggle-now-playing")
            .attr("aria-label", "Now Playing")
            .attr("style", "filter: blur(0px); opacity: 1; transform: none;")
            .at(p.rect(P::Cover)),
    );
    out.push(
        el(COVER, Some(NOW_PLAYING_TOGGLE), "figure")
            .modules(&["artwork"])
            .class("_artwork_633cf14")
            .test("current-media-imagery")
            .at(p.rect(P::Cover)),
    );
    // The picture sits in TIDAL's image cell, in an absolutely placed box
    // in a relative one (a plugin's layer over the picture goes in the
    // picture's parent: radiant-lyrics' animated cover).
    out.push(
        el(COVER_CELL, Some(COVER), "div")
            .class("tidal-ui__geometry")
            .class("css-4d6l5a")
            .class("_cellImageShowVideoCover_d698c20")
            .at(p.rect(P::Cover)),
    );
    out.push(
        el(COVER_FRAME, Some(COVER_CELL), "div")
            .class("css-16luxag")
            .at(p.rect(P::Cover)),
    );
    out.push(
        el(COVER_FILL, Some(COVER_FRAME), "div")
            .class("css-1tk08rl")
            .at(p.rect(P::Cover)),
    );
    let mut img = el(COVER_IMG, Some(COVER_FILL), "img")
        .modules(&["cellImage", "image"])
        .attr("alt", p.title.clone())
        .at(p.rect(P::Cover));
    if let Some(url) = &p.cover_url {
        img = img.attr("src", url.clone());
    }
    out.push(img);
    let title_stack_rect = [
        p.rect(P::Title),
        p.rect(P::Artist),
        p.rect(P::PlayingFrom),
        p.rect(P::SourceText),
    ]
    .into_iter()
    .flatten()
    .reduce(union);
    let actions_rect = [p.rect(P::Favorite), p.rect(P::TrackMore)]
        .into_iter()
        .flatten()
        .reduce(union);
    let track_content_rect = [title_stack_rect, actions_rect]
        .into_iter()
        .flatten()
        .reduce(union);
    out.push(
        el(TRACK_CONTENT, Some(TRACK_INFO), "div")
            .modules(&["trackContent"])
            .at(track_content_rect),
    );
    out.push(
        el(TITLE_STACK, Some(TRACK_CONTENT), "div")
            .modules(&["titleArtistStack"])
            .at(title_stack_rect),
    );
    out.push(
        el(TITLE, Some(TITLE_STACK), "div")
            .modules(&["titleContainer"])
            .test("footer-track-title")
            .at(p.rect(P::Title)),
    );
    let mut link = el(TITLE_LINK, Some(TITLE), "a")
        .modules(&["link"])
        .at(p.rect(P::Title));
    if let Some(id) = &p.track_id {
        link = link.attr("href", format!("/track/{id}"));
    }
    out.push(link);
    out.push(
        el(TITLE_SPAN, Some(TITLE_LINK), "span")
            .class("_marketText_1lyag_1")
            .class("_semibold20_1lyag_246")
            .text(p.title.clone())
            .at(p.rect(P::Title)),
    );
    out.push(
        el(ARTIST_ROW, Some(TITLE_STACK), "div")
            .class("_artistRow_bd51a79")
            .at(p.rect(P::Artist)),
    );
    out.push(
        el(ARTIST, Some(ARTIST_ROW), "span")
            .test("footer-artist-name")
            .class("_marketText_1lyag_1")
            .class("_paragraph10_1lyag_156")
            .class("_text20_1lyag_291")
            .class("_artist_20c7124")
            .modules(&["artistName"])
            .class("_artistName_9eba5aa")
            .at(p.rect(P::Artist)),
    );
    // Each artist's link as TIDAL 2.47.0's (captured).
    for (i, a) in p.artists.iter().enumerate() {
        out.push(
            el(format!("{ARTIST}:{i}"), Some(ARTIST), "a")
                .class("_item_39605ae _link_6a45a19")
                .test("grid-item-detail-text-title-artist")
                .attr("href", format!("/artist/{}", a.id))
                .text(a.name.clone())
                .at(p.artist_links.get(i).copied().flatten()),
        );
    }
    // TIDAL 2.47.0 (captured): `span._playingFrom_27443b0 >
    // svg[data-test=source-type-icon]._sourceTypeIcon_16ea49f,
    // span._playingFromText_ba18302 > a` under the artist row.
    if let Some((name, href)) = &p.playing_from {
        out.push(
            el(PLAYING_FROM, Some(TITLE_STACK), "span")
                .class("_playingFrom_27443b0")
                .at(p.rect(P::PlayingFrom)),
        );
        out.push(
            el(SOURCE_ICON, Some(PLAYING_FROM), "svg")
                .test("source-type-icon")
                .class("_icon_77f3f89")
                .class("_sourceTypeIcon_16ea49f")
                .at(p.rect(P::SourceIcon)),
        );
        out.push(
            el(SOURCE_TEXT, Some(PLAYING_FROM), "span")
                .class("_marketText_1lyag_1")
                .class("_paragraph10_1lyag_156")
                .class("_text20_1lyag_291")
                .class("_playingFromText_ba18302")
                .at(p.rect(P::SourceText)),
        );
        let mut link = el(SOURCE_LINK, Some(SOURCE_TEXT), "a")
            .text(name.clone())
            .at(p.rect(P::SourceText));
        if let Some(href) = href {
            link = link.attr("href", href.clone());
        }
        out.push(link);
    }
    // The heart and the "..." sit inside `._trackContent_` in TIDAL 2.43.2:
    // Cotton Candy Twilight colours them by `[class="_trackContent_7b758a9"]
    // { ._contextMenuButton_9741d3a, ._button_c372e89 svg }`, which TIDAL
    // draws dark on its light bar.
    out.push(
        el(ACTIONS, Some(TRACK_CONTENT), "div")
            .class("_actions_9d49a0b")
            .at(actions_rect),
    );
    // TIDAL 2.46.0's heart (captured): `button._button_c372e89.
    // _favoriteButton_27f1fac[data-test=footer-favorite-button][role=switch]
    // [aria-checked]`, "Add to My Collection" or "Remove from My Collection".
    out.push(
        el(FAVORITE, Some(ACTIONS), "button")
            .test("footer-favorite-button")
            .attr("role", "switch")
            .attr("aria-checked", p.favorite.to_string())
            .attr(
                "aria-label",
                if p.favorite {
                    "Remove from My Collection"
                } else {
                    "Add to My Collection"
                },
            )
            .attr("aria-pressed", p.favorite.to_string())
            .attr("type", "button")
            .attr("data-status", "closed")
            .class("_favoriteButton_27f1fac")
            // TIDAL 2.47.0's footer heart uses `_favoriteButton_27f1fac`
            // (not track rows' `_favoriteButton_499c518`), `_favorite_e54272d`
            // once liked, else `_gray_c82f8e6`, with its sprite in
            // `svg._icon_77f3f89 > use`.
            .class(if p.favorite {
                "_favorite_e54272d"
            } else {
                "_gray_c82f8e6"
            })
            .class("_button_c372e89")
            .at(p.rect(P::Favorite)),
    );
    out.push(
        el(FAVORITE_ICON, Some(FAVORITE), "svg")
            .modules(&["icon"])
            .at(centered_icon_rect(p.rect(P::Favorite), 16.0)),
    );
    out.push(el(FAVORITE_ICON_USE, Some(FAVORITE_ICON), "use").at(None));
    // TIDAL 2.46.0: `button._button_a3412d0._contextMenuButton_9741d3a
    // [data-test=footer-context-menu]`, "Show options".
    out.push(
        el(TRACK_MORE, Some(ACTIONS), "button")
            .class("_button_a3412d0")
            .class("_contextMenuButton_9741d3a")
            .test("footer-context-menu")
            .attr("aria-label", "Show options")
            .attr("title", "Show options")
            .attr("type", "button")
            .attr("aria-haspopup", "true")
            .attr("data-type", "contextmenu-open")
            .at(p.rect(P::TrackMore)),
    );
    if p.block_rect.is_some() {
        out.push(
            el(BLOCK, Some(ACTIONS), "button")
                .class("_blockButton_2e4f184")
                .test("block")
                .attr("aria-label", "Block")
                .attr("title", "Block")
                .attr("type", "button")
                .at(p.block_rect),
        );
    }

    // Centre: transport and progress, in TIDAL 2.47.0's centre section
    // (captured: `div._centerSection_d198fed > div#playbackControlBar,
    // div._scrubberRow_ab735c5`).
    //
    // The boxes are TIDAL's: the transport's is its buttons' (224 by 40
    // in TIDAL's bar, where the native part's cell is the whole centre),
    // shuffle and repeat are 32-point squares in their 40-point cells, the
    // scrubber row runs from the clock to the length and the bar in it is
    // its 4-point rail, centred in the row the native bar takes clicks in.
    let any = |rects: &[Option<Rect>]| rects.iter().flatten().copied().reduce(union);
    let square =
        |r: Option<Rect>| r.map(|[x, y, w, h]| [x, y + (h - w).max(0.0) / 2.0, w, w.min(h)]);
    let transport = any(&[
        square(p.rect(P::Shuffle)),
        p.rect(P::Previous),
        p.rect(P::Play),
        p.rect(P::Next),
        square(p.rect(P::Repeat)),
    ])
    .or(p.rect(P::Controls));
    let rail = p
        .rect(P::Progress)
        .map(|[x, y, w, h]| [x, y + (h - 4.0).max(0.0) / 2.0, w, h.min(4.0)]);
    let scrubber_row = any(&[
        p.rect(P::CurrentTime),
        p.rect(P::Progress),
        p.rect(P::Duration),
    ]);
    let center_section = any(&[transport, scrubber_row]);
    out.push(
        el(CENTER_SECTION, Some(PLAYER_CONTENT), "div")
            .modules(&["centerSection"])
            .at(center_section),
    );
    out.push(
        el(CONTROLS, Some(CENTER_SECTION), "div")
            .modules(&["playbackControls"])
            // TIDAL's id for the transport (`#playbackControlBar button`,
            // Catppuccin) and its test id.
            .id("playbackControlBar")
            .test("play-controls")
            .at(transport),
    );
    let button = |key: &str, test: &'static str, label: &'static str, rect| {
        el(key, Some(CONTROLS), "button")
            .test(test)
            .attr("aria-label", label)
            .modules(&["button"])
            .at(rect)
    };
    // TIDAL 2.46.0's previous, play or pause and next carry their words as
    // a title too; shuffle and repeat are switches (`role=switch`,
    // `aria-checked`, captured).
    let titled = |node: HostNode, label: &'static str| node.attr("title", label);
    out.push(
        button(SHUFFLE, "shuffle", "Shuffle", square(p.rect(P::Shuffle)))
            .class("_shuffleButton_545c75a")
            .attr("role", "switch")
            .attr("aria-checked", p.shuffle.to_string())
            .attr("aria-pressed", p.shuffle.to_string()),
    );
    // TIDAL 2.47.0 (captured): previous, play and next stand in a box of
    // their own, each in its wrapper (the Cotton Candy Nights family's
    // `[class="_skipButtonWrapper_dc2a3e5"] ._icon_77f3f89 { fill }`).
    let center = [P::Previous, P::Play, P::Next]
        .into_iter()
        .filter_map(|part| p.rect(part))
        .reduce(|a, b| {
            let right = (a[0] + a[2]).max(b[0] + b[2]);
            let bottom = (a[1] + a[3]).max(b[1] + b[3]);
            let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
            [x, y, right - x, bottom - y]
        });
    out.push(
        el(CENTER_CONTROLS, Some(CONTROLS), "div")
            .class("_centerControls_527ef93")
            .at(center),
    );
    out.push(
        el(PREVIOUS_WRAP, Some(CENTER_CONTROLS), "div")
            .class("_skipButtonWrapper_dc2a3e5")
            .class("_previousWrapper_17b7a1c")
            .at(p.rect(P::Previous)),
    );
    out.push(HostNode {
        parent: Some(PREVIOUS_WRAP.to_string()),
        ..titled(
            button(PREVIOUS, "previous", "Previous", p.rect(P::Previous))
                .class("_skipButton_abe89ff"),
            "Previous",
        )
    });
    out.push(
        el(PLAY_WRAP, Some(CENTER_CONTROLS), "div")
            .class("_playButton_3afff86")
            .modules(&["playButtonWrapper"])
            .at(p.rect(P::Play)),
    );
    out.push(
        el(PLAY_INNER, Some(PLAY_WRAP), "div")
            .class("_playbackButton_c00b950")
            .class("_playButtonInner_03d539f")
            .at(p.rect(P::Play)),
    );
    let play = if p.playing {
        titled(button(PLAY, "pause", "Pause", p.rect(P::Play)), "Pause")
    } else {
        titled(button(PLAY, "play", "Play", p.rect(P::Play)), "Play")
    };
    out.push(HostNode {
        parent: Some(PLAY_INNER.to_string()),
        ..play
    });
    out.push(
        el(NEXT_WRAP, Some(CENTER_CONTROLS), "div")
            .class("_skipButtonWrapper_dc2a3e5")
            .at(p.rect(P::Next)),
    );
    out.push(HostNode {
        parent: Some(NEXT_WRAP.to_string()),
        ..titled(
            button(NEXT, "next", "Next", p.rect(P::Next)).class("_skipButton_abe89ff"),
            "Next",
        )
    });
    let repeat_label = if p.repeat == "one" {
        "Repeat one"
    } else {
        "Repeat"
    };
    out.push(
        button(REPEAT, "repeat", repeat_label, square(p.rect(P::Repeat)))
            .class("_repeatButton_729613e")
            .attr(
                "data-type",
                format!(
                    "repeat-{}",
                    if p.repeat.is_empty() {
                        "off"
                    } else {
                        &p.repeat
                    }
                ),
            )
            .attr("role", "switch")
            .attr(
                "aria-checked",
                (!p.repeat.is_empty() && p.repeat != "off").to_string(),
            )
            .attr(
                "aria-pressed",
                (!p.repeat.is_empty() && p.repeat != "off").to_string(),
            ),
    );
    // TIDAL 2.47.0's scrubber row after the transport (captured): `div.
    // _scrubberRow_ > p._scrubberTime_ > time, div._scrubberBar_ >
    // div#progressBar, p._scrubberTime_ > time`.
    out.push(
        el(PROGRESS, Some(CENTER_SECTION), "div")
            .modules(&["scrubberRow"])
            .at(scrubber_row),
    );
    // The clock: `p._marketText_._paragraph10_._scrubberTime_` round
    // `time._text_518b2d4._scrubberTimeText_` (Cotton Candy Twilight
    // colours them).
    let clock = |key: &'static str, rect: Option<Rect>| {
        el(key, Some(PROGRESS), "p")
            .class("_marketText_1lyag_1")
            .class("_paragraph10_1lyag_156")
            .modules(&["scrubberTime"])
            .at(rect)
    };
    out.push(clock(CURRENT_TIME_WRAP, p.rect(P::CurrentTime)));
    out.push(
        el(CURRENT_TIME, Some(CURRENT_TIME_WRAP), "time")
            .class("_text_518b2d4")
            .modules(&["scrubberTimeText"])
            .test("current-time")
            .text(format_time(p.position))
            .at(p.rect(P::CurrentTime)),
    );
    // Whole seconds, like the time shown: the tree then changes once a
    // second while playing instead of at every repaint (each change is a
    // reconcile and an overlay build on the Luna thread).
    let whole = p.position.max(0.0).floor();
    let fraction = if p.duration > 0.0 {
        (whole / p.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    out.push(
        el(SCRUBBER_BAR, Some(PROGRESS), "div")
            .modules(&["scrubberBar"])
            .at(rail),
    );
    out.push(
        el(PROGRESS_BAR, Some(SCRUBBER_BAR), "div")
            .modules(&["progressBarWrapper"])
            .id("progressBar")
            .test("progress-bar")
            .attr("aria-label", "Progress bar")
            .attr("role", "slider")
            .attr("aria-valuemin", "0")
            .attr("aria-valuemax", format!("{}", p.duration.round() as u64))
            .attr("aria-valuenow", format!("{}", whole as u64))
            .attr("style", format!("--progress: {:.4}", fraction))
            .at(rail),
    );
    // In the bar (TIDAL 2.47.0, captured): `div._fillingBlock_._wrapper_ >
    // div._knob_, div._fillingBlock_._range_ > div._indicator_, div.
    // _interactionLayer_[data-test=interaction-layer]`.
    out.push(
        el(PROGRESS_WRAPPER, Some(PROGRESS_BAR), "div")
            .class("_fillingBlock_4ec6ec0")
            .class("_wrapper_0453bd0")
            .at(rail),
    );
    out.push(el(PROGRESS_KNOB, Some(PROGRESS_WRAPPER), "div").modules(&["knob"]));
    out.push(
        el(PROGRESS_RANGE, Some(PROGRESS_WRAPPER), "div")
            .class("_fillingBlock_4ec6ec0")
            .modules(&["range"])
            .at(rail),
    );
    out.push(
        el(PROGRESS_INDICATOR, Some(PROGRESS_RANGE), "div")
            .class("_fillingBlock_4ec6ec0")
            .modules(&["indicator"])
            .test("progress-indicator")
            .at(rail),
    );
    // The layer that takes the pointer: the bar's own box, which the
    // native bar takes clicks and drags in too.
    out.push(
        el(PROGRESS_INTERACTION, Some(PROGRESS_WRAPPER), "div")
            .modules(&["interactionLayer"])
            .test("interaction-layer")
            .at(p.rect(P::Progress)),
    );
    out.push(
        el(PROGRESS_TOOLTIP, Some(PROGRESS_WRAPPER), "div")
            .class("_toolTip_01e988e _smallText_a636ed6"),
    );
    out.push(clock(DURATION_WRAP, p.rect(P::Duration)));
    out.push(
        el(DURATION, Some(DURATION_WRAP), "time")
            .class("_text_518b2d4")
            .modules(&["scrubberTimeText"])
            .test("duration")
            .text(format_time(p.duration))
            .at(p.rect(P::Duration)),
    );

    // Right: TIDAL 2.46.0's utility container (captured): `div.
    // _utilityButtons_ > button[play-queue-button], button[select-device],
    // div._sliderContainer_ > button[volume], button[enter-compact-mode]`,
    // then the quality badge's container. It has no lyrics, full screen or
    // "more" box there (the view's Lyrics tab and full screen button are
    // the ones in its header).
    out.push(
        el(UTILITY, Some(PLAYER_CONTENT), "div")
            .modules(&["utilityContainer"])
            .at(p.rect(P::Utility)),
    );
    out.push(
        el(UTILITY_BUTTONS, Some(UTILITY), "div")
            .modules(&["utilityButtons"])
            .at(p.rect(P::UtilityButtons)),
    );
    // The queue button is the utility buttons' first, as in TIDAL 2.46.0
    // (`button.withBackground[data-test=play-queue-button]`, with
    // `_activeButton_122ab25` while the queue is open, which the cotton
    // candy family fills with its gradient): the family's
    // `._utilityButtons_4d7aaf9 button { border-radius: .7em; color }`
    // rounds and colours it as the others.
    let mut queue = el(QUEUE, Some(UTILITY_BUTTONS), "button")
        .class("withBackground")
        .test("play-queue-button")
        .attr("aria-label", "Play queue")
        .attr("aria-pressed", p.queue_open.to_string())
        .attr("data-status", "closed")
        .at(p.rect(P::Queue));
    if p.queue_open {
        queue = queue.class("_activeButton_122ab25");
    }
    out.push(queue);
    let mut output = el(SOUND_OUTPUT, Some(UTILITY_BUTTONS), "button")
        .class("_soundOutputButton_a6d011c")
        .class("withBackground")
        .test("select-device")
        .attr("aria-label", "Sound output")
        .at(p.rect(P::SoundOutput));
    if p.sound_output_open {
        output = output.class("_activeButton_122ab25");
    }
    out.push(output);
    out.push(
        el(SLIDER, Some(UTILITY_BUTTONS), "div")
            .modules(&["sliderContainer"])
            .at(p.rect(P::Slider)),
    );
    // TIDAL 2.46.0: `input.native-range._nativeRange_` (shown under the
    // pointer) before `button[data-test=volume][role=switch]`, "Volume".
    let volume = (p.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    out.push(
        el(VOLUME_RANGE, Some(SLIDER), "input")
            .class("native-range")
            .modules(&["nativeRange"])
            .attr("type", "range")
            .attr("min", "0")
            .attr("max", "100")
            .attr("step", "1")
            .attr("aria-label", "Volume")
            .attr("style", format!("--volume-percentage: {volume}%"))
            .value(volume.to_string())
            .at(p.rect(P::VolumeRange)),
    );
    out.push(
        el(MUTE, Some(SLIDER), "button")
            .test("volume")
            .attr("role", "switch")
            .attr("aria-checked", (!p.muted && volume > 0).to_string())
            .attr("aria-label", "Volume")
            .attr("title", "Volume")
            .at(p.rect(P::Mute)),
    );
    // TIDAL's compact mode button follows the volume, so what a plugin
    // puts after the volume (HorizontalVolumeSlider's bar) sits before it.
    out.push(
        el(MINI_PLAYER, Some(UTILITY_BUTTONS), "button")
            .test("enter-compact-mode")
            .attr("aria-label", "Compact mode")
            .attr("title", "Compact mode")
            .at(p.rect(P::MiniPlayer)),
    );
    for (button, icon, icon_use) in BAR_ICONS {
        let btn_rect = match button {
            SHUFFLE => p.rect(P::Shuffle),
            PREVIOUS => p.rect(P::Previous),
            PLAY => p.rect(P::Play),
            NEXT => p.rect(P::Next),
            REPEAT => p.rect(P::Repeat),
            QUEUE => p.rect(P::Queue),
            SOUND_OUTPUT => p.rect(P::SoundOutput),
            MUTE => p.rect(P::Mute),
            MINI_PLAYER => p.rect(P::MiniPlayer),
            _ => None,
        };
        let glyph_size = match button {
            PREVIOUS | PLAY | NEXT => 20.0,
            _ => 16.0,
        };
        let icon_rect = centered_icon_rect(btn_rect, glyph_size);
        let mut svg = el(icon, Some(button), "svg")
            .modules(&["icon"])
            .at(icon_rect);
        if button == MUTE {
            let volume_test = if p.muted || volume == 0 {
                "icon--player__volume-mute"
            } else if volume <= 50 {
                "icon--player__volume-mid"
            } else {
                "icon--player__volume"
            };
            svg = svg.test(volume_test);
        }
        out.push(svg);
        out.push(el(icon_use, Some(icon), "use").at(None));
    }
    // TIDAL 2.46.0's quality badge, the utility container's second child
    // (`div._qualityBadgeContainer_b9ec6fa > a[data-test=quality-badge-*]`,
    // captured; Tidal Tags colours the container). A song whose stream has
    // not started yet still has TIDAL's badge (plugins look the indicator up
    // as the song changes, Tidal Tags, and give up after a second), with the
    // quality TIDAL 2.46.0's selector gives it then: the stream's, else the
    // user's streaming quality capped by the song's (radiant-lyrics colours
    // the progress bar by it at load). Its words are TIDAL's: the stream's
    // figures (`16-bit 44.1kHz`; Tidal Tags reads them), else, as for a
    // badge with no bit depth or sample rate yet, a lossy quality's bit
    // rate or "LOW".
    let pending = p.quality.is_none() && p.track_id.is_some();
    let expected = pending.then(|| p.expected_quality.as_deref().unwrap_or(""));
    if let Some(q) = p.quality.as_deref().or(expected) {
        let (classes, text) = if q.is_empty() {
            (&["badge"][..], "")
        } else {
            let words = p.quality_words.as_deref().filter(|_| !pending);
            (badge(q), words.unwrap_or_else(|| badge_words(q)))
        };
        // TIDAL's `data-test` names the quality itself
        // (`quality-badge-LOSSLESS`); a badge with no quality keeps the
        // lowest tier's name.
        let test = if q.is_empty() {
            "quality-badge-low".to_string()
        } else {
            format!("quality-badge-{q}")
        };
        out.push(
            el(QUALITY, Some(UTILITY), "div")
                .modules(&["qualityBadgeContainer"])
                .at(p.rect(P::Quality)),
        );
        // TIDAL's badge: exactly `_badge_ _max_` (themes match the class
        // list whole, `[class="_badge_7b2911e _max_894bc7c"] span`). In it,
        // as TIDAL 2.46.0's `m1e` renders it for every quality: the three
        // gradient layers, the words, then the glow.
        let pill_rect = p.rect(P::Quality).map(|[x, y, w, h]| {
            if h > 24.0 {
                [x, y + (h - 24.0) * 0.5, w, 24.0]
            } else {
                [x, y, w, h]
            }
        });
        let gradient_rect = pill_rect.map(|[x, y, w, h]| {
            if w > 2.0 && h > 2.0 {
                [x + 1.0, y + 1.0, w - 2.0, h - 2.0]
            } else {
                [x, y, w, h]
            }
        });
        out.push(
            el(QUALITY_BADGE, Some(QUALITY), "a")
                .modules(classes)
                .test(test)
                .attr(
                    "data-test-media-state-indicator-streaming-quality",
                    q.to_string(),
                )
                .attr("data-test-quality-badge-streaming-quality", q.to_string())
                .at(pill_rect),
        );
        for (key, module) in [
            (QUALITY_GRADIENT_LOW, "gradientLow"),
            (QUALITY_GRADIENT_HIGH, "gradientHigh"),
            (QUALITY_GRADIENT_MAX, "gradientMax"),
        ] {
            out.push(
                el(key, Some(QUALITY_BADGE), "div")
                    .modules(&[module])
                    .at(gradient_rect),
            );
        }
        out.push(
            el(QUALITY_TEXT, Some(QUALITY_BADGE), "span")
                .class("_marketText_1lyag_1")
                .class("_paragraph10_1lyag_156")
                .modules(&["badgeText"])
                .at(p.rect(P::QualityLabel)),
        );
        out.push(
            el(QUALITY_LABEL, Some(QUALITY_TEXT), "span")
                .text(text)
                .at(p.rect(P::QualityLabel)),
        );
        out.push(
            el(QUALITY_GLOW, Some(QUALITY_BADGE), "div")
                .modules(&["glowEffect"])
                .at(gradient_rect),
        );
    }
    out.push(
        el(TAB_BAR, Some(FOOTER), "nav")
            .class("_mobileTabBar_b6e8ee2")
            .test("tab-bar"),
    );
    // Its links, which TIDAL shows only in a narrow window (captured: Home,
    // Upload/Studio, Search, each `a._link_ce56174[aria-label]`).
    let middle = if p.studio_tab {
        (
            "Studio",
            "/studio",
            Some((TAB_BAR_STUDIO, "tab-bar-studio")),
        )
    } else {
        ("Upload", "/your-uploads", None)
    };
    for (i, (label, href, studio)) in [
        ("Home", "/", None),
        middle,
        ("Search", "/view/pages/explore", None),
    ]
    .into_iter()
    .enumerate()
    {
        let key = studio.map_or_else(|| format!("{TAB_BAR}:{i}"), |(k, _)| k.to_string());
        let mut link = el(key, Some(TAB_BAR), "a")
            .class("_link_ce56174")
            .attr("aria-label", label)
            .attr("href", href);
        if let Some((_, test)) = studio {
            link = link.test(test);
        }
        out.push(link);
    }
}

/// The section holding the now-playing view's parts: the docked
/// [`keys::NOW_PLAYING`], or [`keys::NP_FULLSCREEN_VIEW`] while the view is
/// fullscreen.
pub fn now_playing_host(fullscreen: bool) -> &'static str {
    if fullscreen {
        keys::NP_FULLSCREEN_VIEW
    } else {
        keys::NOW_PLAYING
    }
}

/// TIDAL 2.46.0's docked now-playing view, a child of the root:
/// `section#nowPlaying[data-test=new-now-playing]._container_ad3e54e.
/// _nowPlayingContainer_` (`._nowPlayingHidden_` while closed).
fn docked_now_playing(rect: Option<Rect>) -> HostNode {
    el(keys::NOW_PLAYING, Some(keys::SHELL), "section")
        .class("_container_ad3e54e")
        .modules(&["nowPlayingContainer"])
        .id("nowPlaying")
        .test("new-now-playing")
        .at(rect)
}

/// Where plugin elements sit directly in TIDAL's root (`#wimp > div >
/// div`, in the `display: contents` market theme box) or beside it:
/// `anchor` at `position` is the root or that box, or a sibling place next
/// to one of the root's own children (the title bar is in the main
/// container, as in TIDAL 2.46.0). Positioned elements there are placed
/// against the window (betterFullscreen's player, which takes the place of
/// `section._fullscreen_`).
pub fn in_root(anchor: &str, position: super::dom::Position) -> bool {
    use super::dom::Position::{After, Before};
    anchor == keys::SHELL
        || anchor == keys::MARKET
        || (matches!(position, Before | After)
            && [
                keys::MAIN_CONTAINER,
                keys::NP_FULLSCREEN,
                keys::NOW_PLAYING,
                keys::FOOTER,
            ]
            .contains(&anchor))
}

/// `[data-test=new-now-playing]` (also `#nowPlaying`) with artwork and
/// lyrics: the docked view's section, or while `fullscreen` the one in
/// `section._fullscreen_` ([`shell`] adds that one).
pub fn now_playing(out: &mut Vec<HostNode>, np: &NowPlaying, fullscreen: bool) {
    use keys::*;
    let host = now_playing_host(fullscreen);
    if !fullscreen {
        out.push(docked_now_playing(np.rect));
    }
    // TIDAL 2.47.0's backdrop, the view's first child (captured): the
    // blurred cover in its rotating, fading, overscanned boxes, then the
    // scrim over it. The native view paints both over its whole box; the
    // picture takes no box, as the native backdrop does not draw another
    // picture a plugin sets on it.
    out.push(
        el(NP_BACKGROUND, Some(host), "div")
            .test("player-blur-bg")
            .class("_background_42cea4e")
            .class("_blurRoot_01cdb8f")
            .at(np.rect),
    );
    out.push(el(NP_BLUR_ROTATOR, Some(NP_BACKGROUND), "div").class("_rotator_1569b11"));
    out.push(el(NP_BLUR_FADE, Some(NP_BLUR_ROTATOR), "div").class("_fadeLayer_16bf3a0"));
    out.push(el(NP_BLUR_OVERSCAN, Some(NP_BLUR_FADE), "div").class("_overscan_3897128"));
    let mut blur = el(NP_BLUR_IMG, Some(NP_BLUR_OVERSCAN), "img")
        .class("_artworkImage_5bde5a4")
        .class("_blurImage_8268cde");
    if let Some(url) = &np.cover_url {
        blur = blur.attr("src", url.clone());
    }
    out.push(blur);
    out.push(
        el(NP_SCRIM, Some(NP_BACKGROUND), "div")
            .class("_scrim_a7f4543")
            .at(np.rect),
    );
    // TIDAL 2.46.0's header is a plain `header._header_` (its bundle's
    // now-playing header component, and its page): no id or `data-test`
    // of its own. 2.43.2's `#nowPlayingHeader[data-test=header-container]`
    // is gone, so a rule naming them (the cotton candy family's
    // `#nowPlayingHeader { transform }`) matches nothing, as in TIDAL, and
    // what a plugin adds among the header's buttons is nearest to the
    // section's `[data-test=new-now-playing]` (TidalLyricsTranslate's
    // button).
    let tabs_rect = np.tabs.iter().filter_map(|t| t.rect).reduce(union);
    let action_buttons_rect = [np.expand_rect, np.close_rect]
        .into_iter()
        .flatten()
        .reduce(union);
    let buttons_rect = [tabs_rect, action_buttons_rect]
        .into_iter()
        .flatten()
        .reduce(union);
    let header_rect = np
        .header_rect
        .or_else(|| buttons_rect.or(tabs_rect).or(action_buttons_rect));
    out.push(
        el(NP_HEADER, Some(host), "header")
            .modules(&["header"])
            .at(header_rect),
    );
    // TIDAL 2.46.0's header (its bundle): `div._buttons_ > div.
    // _contentButtons_ > button[data-test=toggle-similar-tracks|toggle-
    // credits|toggle-lyrics] > span._label_`, then `div._actionButtons_ >
    // button[data-test=new-now-playing-expand], button[data-test=new-now-
    // playing-close]`, each one of its market buttons (tertiary, small).
    // LangRomanizer puts its Romanize Lyrics button after the first
    // `[data-test^=toggle-lyrics]` in the document, which is this one (the
    // bar has none), and copies its classes to look like it; radiant-lyrics
    // clones the close button into its box.
    const MARKET: [&str; 3] = [
        "_marketButton_1d16h_1",
        "_tertiary_1d16h_8",
        "_small_1d16h_3",
    ];
    let market = |node: HostNode, icon: bool| {
        let node = MARKET.iter().fold(node, |n, c| n.class(*c));
        if icon {
            node.class("_iconOnly_1d16h_1")
        } else {
            node
        }
    };
    out.push(
        el(NP_BUTTONS, Some(NP_HEADER), "div")
            .modules(&["buttons"])
            .at(buttons_rect),
    );
    out.push(
        el(NP_CONTENT_BUTTONS, Some(NP_BUTTONS), "div")
            .modules(&["contentButtons"])
            .at(tabs_rect),
    );
    for tab in &np.tabs {
        let key = keys::now_playing_tab(tab.name);
        let mut button = market(el(key.clone(), Some(NP_CONTENT_BUTTONS), "button"), false)
            .class("_toggleButton_934359e")
            .test(format!("toggle-{}", tab.name))
            .attr("aria-pressed", if tab.pressed { "true" } else { "false" })
            .at(tab.rect);
        if tab.pressed {
            button = button.class("_toggleButtonActive_b595428");
        }
        out.push(button);
        out.push(
            el(format!("{key}:span"), Some(&key), "span")
                .class("_label_1d16h_1")
                .text(tab.label.clone())
                .at(tab.rect),
        );
    }
    out.push(
        el(NP_ACTION_BUTTONS, Some(NP_BUTTONS), "div")
            .modules(&["actionButtons"])
            .at(action_buttons_rect),
    );
    // The full screen button, before the close chevron; radiant-lyrics
    // hides it by its `data-test`.
    if np.expand_rect.is_some() {
        out.push(
            market(el(NP_EXPAND, Some(NP_ACTION_BUTTONS), "button"), true)
                .class("_iconButton_fe68160")
                .class("_fullscreenButton_109e50d")
                .test("new-now-playing-expand")
                .attr("aria-label", "Full screen")
                .at(np.expand_rect),
        );
        out.push(
            el(format!("{NP_EXPAND}:icon"), Some(NP_EXPAND), "span")
                .class("_icon_1d16h_1")
                .at(centered_icon_rect(np.expand_rect, 16.0)),
        );
    }
    out.push(
        market(el(NP_CLOSE, Some(NP_ACTION_BUTTONS), "button"), true)
            .class("_iconButton_fe68160")
            .test("new-now-playing-close")
            .attr("aria-label", "Close")
            .at(np.close_rect),
    );
    out.push(
        el(format!("{NP_CLOSE}:icon"), Some(NP_CLOSE), "span")
            .class("_icon_1d16h_1")
            .at(centered_icon_rect(np.close_rect, 16.0)),
    );
    // TIDAL 2.47.0 (captured): `div._content_760a535 > div._contentInner_
    // 66693f5 > div._artworkWrapper_ > div._artworkContainer_ > div._tilt_
    // ._artworkTilt_ > (img|video)[data-test=now-playing-artwork], div.
    // _glare_`, then the tab panel `div._panelWrapper_ > div._panelContent_`,
    // there whether a tab is open or not.
    out.push(
        el(NP_CONTENT, Some(host), "div")
            .modules(&["content"])
            .at(np.rect),
    );
    out.push(el(NP_CONTENT_INNER, Some(NP_CONTENT), "div").class("_contentInner_66693f5"));
    // The tilting box leans in perspective under the pointer; the picture
    // is an `img`, or a `video` for an animated cover.
    out.push(
        el(NP_ARTWORK, Some(NP_CONTENT_INNER), "div")
            .modules(&["artworkWrapper"])
            .at(np.artwork_rect),
    );
    out.push(el(NP_ARTWORK_CONTAINER, Some(NP_ARTWORK), "div").class("_artworkContainer_a3f2f92"));
    let [rx, ry] = np.tilt.map(|d| (d * 100.0).round() / 100.0);
    out.push(
        el(NP_ARTWORK_TILT, Some(NP_ARTWORK_CONTAINER), "div")
            .modules(&["tilt", "artworkTilt"])
            .attr(
                "style",
                format!("transform: perspective(1000px) rotateX({rx}deg) rotateY({ry}deg);"),
            )
            .at(np.artwork_rect),
    );
    let mut img = el(
        NP_ARTWORK_IMG,
        Some(NP_ARTWORK_TILT),
        if np.video { "video" } else { "img" },
    )
    .class("_artworkImage_5bde5a4")
    .class("_artwork_b010eae")
    .test("now-playing-artwork")
    .at(np.artwork_rect);
    if let Some(url) = &np.cover_url {
        img = img.attr("src", url.clone());
    }
    out.push(img);
    out.push(
        el(NP_ARTWORK_GLARE, Some(NP_ARTWORK_TILT), "div")
            .modules(&["glare"])
            .at(np.artwork_rect),
    );
    let mut panel = el(NP_PANEL, Some(NP_CONTENT_INNER), "div").class("_panelWrapper_5734a06");
    if np.credits_rect.is_some() {
        panel = panel.class("_panelWrapperActive_404b577");
    }
    out.push(panel.at(np.credits_rect));
    out.push(
        el(NP_PANEL_CONTENT, Some(NP_PANEL), "div")
            .class("_panelContent_912639b")
            .at(np.credits_rect),
    );
    if np.credits_rect.is_some() {
        out.push(
            el(NP_CREDITS, Some(NP_PANEL_CONTENT), "div")
                .class("_container_217add2")
                .test("now-playing-credits")
                .at(np.credits_rect),
        );
        out.push(
            el(NP_CREDITS_SCROLL, Some(NP_CREDITS), "div")
                .class("_scrollArea_1b4c081")
                .at(np.credits_rect),
        );
        out.push(
            el(NP_CREDITS_LIST, Some(NP_CREDITS_SCROLL), "div")
                .class("_creditsList_7124af4")
                .at(np.credits_rect),
        );
    }
    // TIDAL 2.43.2's backdrop layers and footer, which TIDAL 2.47.0 no
    // longer has, after its own parts (so they keep TIDAL's child indexes).
    for (key, class) in [
        (NP_BG_BLACK, "now-playing-black-bg"),
        (NP_BG_IMAGE, "now-playing-background-image"),
        (NP_BG_GRADIENT, "now-playing-gradient-overlay"),
    ] {
        // In TIDAL 2.43.2 each layer carries more than its plain class: a
        // class rule reaches it (Tidal Light's `.now-playing-background-image
        // { filter }` washes the cover) while a rule for the exact attribute
        // does not (the cotton candy family's `[class="now-playing-background-image"]
        // { display: none }` leaves TIDAL's blurred cover as without a theme).
        // Its other classes are not captured, so the stand-in adds one of
        // its own whose words (`now-playing`, `layer`) no theme rule
        // reaches that the plain class does not already meet.
        out.push(
            el(key, Some(host), "div")
                .class(class)
                .class("now-playing-layer")
                .at(np.rect),
        );
    }
    out.push(
        el(NP_FOOTER, Some(host), "div")
            .modules(&["footer"])
            .at(np.footer_rect),
    );
    if np.lyrics_rect.is_none() && np.lines.is_empty() {
        return;
    }
    out.push(
        el(LYRICS_CONTAINER, Some(NP_CONTENT_INNER), "div")
            .modules(&["lyricsContainer"])
            .at(np.lyrics_rect),
    );
    let mut lyrics = el(LYRICS, Some(LYRICS_CONTAINER), "div")
        .modules(&["lyricsText"])
        .test("now-playing-lyrics")
        .at(np.lyrics_rect);
    lyrics.scroll = np.lyrics_scroll;
    out.push(lyrics);
    // TIDAL 2.46.0 (its bundle): the scroll area's viewport, in it the
    // content box `div._content_fef19e8`, and in that the lines' box
    // `div[data-test=lyrics-text]`. Lyrics plugins find the box from a line
    // (its parent's parent, then that box's first `div`) or from the
    // scroll area (its first `div`, then the child named `_content_`).
    out.push(el(LYRICS_VIEWPORT, Some(LYRICS), "div").at(np.lyrics_rect));
    out.push(
        el(LYRICS_CONTENT, Some(LYRICS_VIEWPORT), "div")
            .class("_content_fef19e8")
            .at(np.lyrics_rect),
    );
    // The lines' box is TIDAL's market text in the `display-20` type and
    // white (`_text_4a89397` sets that type's tokens for the lyrics), with
    // `_hasCues_15d8b83` while the lyrics are timed: what a plugin puts in
    // it inherits the lyrics' type (its bundle and market.css).
    let mut lines = el(LYRICS_LINES, Some(LYRICS_CONTENT), "div")
        .class("_marketText_1lyag_1 _display20_1lyag_21 _textWhite_1lyag_319 _text_4a89397");
    if np.synced {
        lines = lines.class("_hasCues_15d8b83");
    }
    out.push(lines.test("lyrics-text").at(np.lyrics_rect));
    // A line as TIDAL 2.46.0 renders it (its bundle): `data-current` on the
    // sung line only, the others `data-distance` from it (at most 3, and 3
    // with no line sung), `_endOfStanza_` on an empty line, and a button
    // when the lyrics are timed.
    let sung = np.lines.iter().position(|l| l.current);
    for (i, line) in np.lines.iter().enumerate() {
        let mut node = el(keys::lyric(i), Some(LYRICS_LINES), "span")
            .modules(&["lyricsLine"])
            .test("lyrics-line")
            .text(line.text.clone())
            .at(line.rect);
        if line.current {
            node = node
                .modules(&["current"])
                .attr("data-current", "true")
                .attr("aria-current", "true");
        } else {
            let distance = sung.map_or(3, |s| s.abs_diff(i).min(3));
            node = node.attr("data-distance", distance.to_string());
        }
        if line.text.is_empty() {
            node = node.class("_endOfStanza_c8fd4ed");
        }
        if np.synced {
            node = node.attr("role", "button").attr("tabindex", "0");
        }
        out.push(node);
    }
    out.push(
        el(LYRICS_SYNC_WRAP, Some(LYRICS_CONTAINER), "div")
            .modules(&["syncButtonContainer"])
            .at(np.sync_rect),
    );
    out.push(
        el(LYRICS_SYNC, Some(LYRICS_SYNC_WRAP), "button")
            .modules(&["syncButton"])
            .test("lyrics-sync-button")
            .attr("aria-label", "Sync lyrics")
            .at(np.sync_rect),
    );
}

/// The open queue's rows as TIDAL 2.46.0 has them (its bundle and a
/// capture): in the scroll box's table, each in its virtual list's slot
/// (`div[data-index]`) and effects box, `div[data-test=playqueue-item]
/// [role=row]` holding the cover (`div[data-test=cell-cover] > img.
/// _cellImage_`), the title (`a[data-test=playqueue-item-title] >
/// p._titleText_6563d98`), the artist links and the cross or "..." button,
/// in the order they are on screen.
pub fn queue_rows(out: &mut Vec<HostNode>, rows: &[QueueRow]) {
    queue_rows_with_quality(out, rows, QualityTier::High);
}

fn queue_rows_with_quality(out: &mut Vec<HostNode>, rows: &[QueueRow], tier: QualityTier) {
    use keys::*;
    let span = rows.iter().filter_map(|r| r.rect).reduce(|a, b| {
        let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
        let (x1, y1) = (
            (a[0] + a[2]).max(b[0] + b[2]),
            (a[1] + a[3]).max(b[1] + b[3]),
        );
        [x0, y0, x1 - x0, y1 - y0]
    });
    out.push(
        el(QUEUE_LIST, Some(QUEUE_ROLES), "div")
            .class("_playQueueItems_84488b2")
            .test("playqueue-scroll")
            .attr("aria-label", "Play queue")
            .at(span),
    );
    // The virtual list's box between the scroll box and the table (TIDAL
    // 2.47.0, captured).
    let viewport = format!("{QUEUE_LIST}:viewport");
    out.push(el(viewport.clone(), Some(QUEUE_LIST), "div").at(span));
    out.push(
        el(QUEUE_TABLE, Some(&viewport), "div")
            .attr("role", "table")
            .attr("aria-label", "Play queue")
            .at(span),
    );
    let mut order: Vec<&QueueRow> = rows.iter().collect();
    order.sort_by(|a, b| {
        let y = |r: &QueueRow| r.rect.map_or(f32::MAX, |r| r[1]);
        y(a).total_cmp(&y(b))
    });
    for (index, row) in order.into_iter().enumerate() {
        let key = queue_item(&row.id);
        let part = |name: &str| format!("{key}:{name}");
        let heading = row.heading.as_ref();
        let slot = match heading.filter(|h| !h.sticky).and_then(|h| h.rect) {
            Some(h) => row.rect.map(|r| union(h, r)),
            None => row.rect,
        };
        out.push(
            el(part("slot"), Some(QUEUE_TABLE), "div")
                .attr("data-index", index.to_string())
                .at(slot),
        );
        if let Some(h) = heading {
            queue_heading(out, h, &part("slot"));
        }
        // The row's two boxes in its slot (TIDAL 2.47.0, captured: as
        // large as the row they hold).
        out.push(el(part("box"), Some(&part("slot")), "div"));
        out.push(el(part("inner"), Some(&part("box")), "div"));
        out.push(
            el(part("fx"), Some(&part("inner")), "div")
                .class("_fxContainer_c9d502b")
                .at(row.rect),
        );
        let mut node = el(key.clone(), Some(&part("fx")), "div");
        if row.priority == "priority_history" {
            node = node.class("_containerPriorityHistory_1e38e0b");
        }
        out.push(
            node.class("_container_aab70e3")
                .test("playqueue-item")
                .attr("data-test-media-item-id", row.track_id.clone())
                .attr("data-test-priority", row.priority)
                .attr("role", "row")
                .at(row.rect),
        );
        out.push(
            el(part("cell"), Some(&key), "div")
                .class("_cellContainer_182d240")
                .attr("role", "cell")
                .at(row.cover_rect),
        );
        if row.now_playing {
            let icon_wrap = part("playing-icon");
            out.push(
                el(icon_wrap.clone(), Some(&part("cell")), "span")
                    .class("_nowPlayingIconContainer_615aacb")
                    .test("nowplaying-icon")
                    .at(row.cover_rect),
            );
            let mut icon =
                el(part("playing-icon-svg"), Some(&icon_wrap), "svg").class("_icon_77f3f89");
            if let Some(cls) = tier.queue_icon_class() {
                icon = icon.class(cls);
            }
            out.push(icon.at(row.cover_rect));
        }
        out.push(
            el(part("cover-box"), Some(&part("cell")), "div")
                .class("_cellCoverContainer_c92ee9d")
                .at(row.cover_rect),
        );
        out.push(
            el(part("cover"), Some(&part("cover-box")), "div")
                .class("_cellContainer_c39825b")
                .test("cell-cover")
                .attr("role", "group")
                .at(row.cover_rect),
        );
        // The picture in TIDAL 2.47.0's geometry box (captured): `div.
        // tidal-ui__geometry > div > div > img`, then the hover controls,
        // `div.fx-hover-controls._fxHoverControls_ > div.tidal-ui__h-stack.
        // _fullRadius_ > button[data-test=play-button] > svg`, which the
        // queue does not draw (no box).
        out.push(
            el(part("geometry"), Some(&part("cover")), "div")
                .class("tidal-ui__geometry")
                .at(row.cover_rect),
        );
        out.push(el(part("frame"), Some(&part("geometry")), "div").at(row.cover_rect));
        out.push(el(part("picture"), Some(&part("frame")), "div").at(row.cover_rect));
        let mut img = el(part("img"), Some(&part("picture")), "img")
            .class("_cellImage_0ef8dd3")
            .class("_image_145331a")
            .at(row.cover_rect);
        if let Some(url) = &row.cover_url {
            img = img.attr("src", url.clone());
        }
        out.push(img);
        out.push(
            el(part("hover"), Some(&part("cover")), "div")
                .class("fx-hover-controls _fxHoverControls_cb86dc6"),
        );
        out.push(
            el(part("hover-stack"), Some(&part("hover")), "div")
                .class("tidal-ui__h-stack _fullRadius_0e8cc9a"),
        );
        out.push(
            el(part("play"), Some(&part("hover-stack")), "button")
                .class("_noPadding_9cb3eea _iconButton_4b3ed40 _notCircleIcon_dad7d82")
                .attr("style", SMALL_ICON_BUTTON_SIZE)
                .test("play-button")
                .attr("aria-label", "Play")
                .attr("title", "Play")
                .attr("type", "button"),
        );
        out.push(el(part("play-icon"), Some(&part("play")), "svg").class("_icon_77f3f89"));
        if row.now_playing {
            out.push(
                el(part("playing-cell"), Some(&part("cell")), "div")
                    .class("_nowPlayingCell_883ec8f")
                    .at(row.cover_rect),
            );
        }
        out.push(
            el(part("group"), Some(&key), "div")
                .class("_titleArtistGroup_41b8765")
                .attr("role", "cell"),
        );
        out.push(
            el(part("title-box"), Some(&part("group")), "div")
                .class("_cellColumnDefaults_fb96706")
                .at(row.title_rect),
        );
        out.push(
            el(part("title-link"), Some(&part("title-box")), "a")
                .class("_titleLink_712223c")
                .test("playqueue-item-title")
                .attr("title", row.title.clone())
                .attr("href", format!("/track/{}", row.track_id))
                .at(row.title_words.or(row.title_rect)),
        );
        let mut title = el(part("title"), Some(&part("title-link")), "p")
            .class("_marketText_1lyag_1")
            .class("_medium20_1lyag_192")
            .class("_titleText_6563d98");
        if row.now_playing
            && let Some(cls) = tier.queue_title_class()
        {
            title = title.class(cls);
        }
        out.push(
            title
                .text(row.title.clone())
                .at(row.title_words.or(row.title_rect)),
        );
        out.push(
            el(part("artists"), Some(&part("group")), "span")
                .class("_marketText_1lyag_1")
                .class("_paragraph20_1lyag_138")
                .class("_text20_1lyag_291")
                .class("_artistText_73966a1")
                .at(row.artist_rect),
        );
        for (i, a) in row.artists.iter().enumerate() {
            out.push(
                el(part(&format!("artist:{i}")), Some(&part("artists")), "a")
                    .class("_item_39605ae")
                    .class("_link_6a45a19")
                    .test("grid-item-detail-text-title-artist")
                    .attr("aria-label", a.name.clone())
                    .attr("title", a.name.clone())
                    .attr("href", format!("/artist/{}", a.id))
                    .text(a.name.clone())
                    .at(row.artist_links.get(i).copied().flatten()),
            );
        }
        out.push(
            el(part("actions"), Some(&key), "div")
                .class("_actions_3b2b8f9")
                .attr("role", "cell")
                .at(row.action_rect),
        );
        let button = if row.removable {
            el(part("remove"), Some(&part("actions")), "button")
                .class("_removeButton_a439eeb")
                .test("remove-button")
                .attr("title", "Remove")
        } else {
            el(part("menu"), Some(&part("actions")), "button")
                .class("_button_a3412d0")
                .class("_contextMenuButton_5f2de86")
                .test("play-queue-item-context-menu")
                .attr("aria-label", "Show options")
                .attr("title", "Show options")
        };
        out.push(button.at(row.action_rect));
    }
}

/// A heading of the open queue's list as TIDAL 2.47.0 has it (captured):
/// History in `div._stickyHeader_0f9c6bc > p` before the scroll box; a
/// group title first in its row's slot, `div._container_60cded1.
/// _groupTitle_b03ad4c > div[data-test=playing-from-container] > p >
/// a[data-test=playing-from-links]`, then `button[data-test=
/// playqueue-clear-playing-from]._clearButton_d479282 > p`.
fn queue_heading(out: &mut Vec<HostNode>, h: &QueueHeading, slot: &str) {
    use keys::*;
    if h.sticky {
        out.push(
            el(QUEUE_STICKY, Some(QUEUE_ROLES), "div")
                .class("_stickyHeader_0f9c6bc")
                .at(h.rect),
        );
        out.push(
            el(format!("{QUEUE_STICKY}:text"), Some(QUEUE_STICKY), "p")
                .class("_marketText_1lyag_1 _medium20_1lyag_192")
                .text(h.label.clone())
                .at(h.words),
        );
        return;
    }
    let part = |name: &str| format!("{slot}:{name}");
    out.push(
        el(part("group"), Some(slot), "div")
            .class("_container_60cded1 _groupTitle_b03ad4c")
            .at(h.rect),
    );
    out.push(
        el(part("from"), Some(&part("group")), "div")
            .class("_container_14bcbd4")
            .test("playing-from-container")
            .at(h.words),
    );
    let mut words = el(part("from-text"), Some(&part("from")), "p")
        .class("_marketText_1lyag_1 _medium20_1lyag_192 _text_15008b2")
        .at(h.words);
    if h.link.is_none() {
        words = words.text(h.label.clone());
    }
    out.push(words);
    if let Some((name, rect)) = &h.link {
        if let Some(prefix) = h.prefix {
            out.push(
                el(part("from-prefix"), Some(&part("from-text")), "span")
                    .text(format!("{}: ", h.label))
                    .at(Some(prefix)),
            );
        }
        out.push(
            el(part("from-link"), Some(&part("from-text")), "a")
                .test("playing-from-links")
                .text(name.clone())
                .at(*rect),
        );
    }
    if let Some(clear) = h.clear {
        out.push(
            el(part("clear"), Some(&part("group")), "button")
                .class("_clearButton_d479282")
                .test("playqueue-clear-playing-from")
                .at(Some(clear)),
        );
        out.push(
            el(part("clear-text"), Some(&part("clear")), "p")
                .class("_marketText_1lyag_1 _medium20_1lyag_192 _text20_1lyag_291")
                .text("Clear")
                .at(Some(clear)),
        );
    }
}

/// An SVG or span glyph centered inside a button rect, strictly smaller than
/// the button so child styling never occludes 100% of the parent button.
fn centered_icon_rect(btn: Option<[f32; 4]>, size: f32) -> Option<[f32; 4]> {
    let [x, y, w, h] = btn?;
    let gw = if w > size { size } else { (w - 2.0).max(0.0) };
    let gh = if h > size { size } else { (h - 2.0).max(0.0) };
    Some([x + (w - gw) * 0.5, y + (h - gh) * 0.5, gw, gh])
}

/// `[data-test=confirm-modal]` (or general `ReactModal__Content` dialog)
/// with its button row (last = primary).
pub fn confirm_modal(out: &mut Vec<HostNode>, modal: &ConfirmModal) {
    use keys::*;
    let mut node = el(MODAL, None, "div")
        .class("ReactModal__Content")
        .modules(&["modal", "dialog"])
        .attr("role", "dialog")
        .at(modal.rect);
    if !modal.is_dialog {
        node = node.test("confirm-modal");
    }
    out.push(node);
    if !modal.is_dialog || !modal.title.is_empty() {
        out.push(
            el(MODAL_TITLE, Some(MODAL), "h2")
                .modules(&["modalTitle"])
                .text(modal.title.clone()),
        );
    }
    if !modal.body.is_empty() {
        out.push(
            el(MODAL_BODY, Some(MODAL), "div")
                .modules(&["modalBody"])
                .text(modal.body.clone()),
        );
    }
    if !modal.is_dialog || !modal.buttons.is_empty() {
        out.push(el(MODAL_BUTTONS, Some(MODAL), "div").modules(&["modalButtonWrapper"]));
        for (i, (label, rect)) in modal.buttons.iter().enumerate() {
            out.push(
                el(keys::modal_button(i), Some(MODAL_BUTTONS), "button")
                    .modules(&["button"])
                    .text(label.clone())
                    .at(*rect),
            );
        }
    }
}

/// A full, plausible frame: shell, sidebar, an album page with three rows,
/// the player bar, now playing with lyrics, a context menu. For tests.
pub fn sample_frame() -> Frame {
    let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
    let mut player = PlayerBar {
        rect: r(0.0, 700.0, 1280.0, 96.0),
        track_id: Some("1234".into()),
        title: "Song One".into(),
        artists: vec![Link {
            id: "77".into(),
            name: "Artist".into(),
        }],
        cover_url: Some("https://resources.tidal.com/images/a/b/c/80x80.jpg".into()),
        quality: Some("LOSSLESS".into()),
        quality_words: Some("16-bit 44.1kHz".into()),
        playing: true,
        repeat: "off".into(),
        position: 61.0,
        duration: 200.0,
        volume: 0.5,
        ..PlayerBar::default()
    };
    player.rects[PlayerPart::TrackInfo as usize] = r(16.0, 712.0, 380.0, 72.0);
    player.rects[PlayerPart::Cover as usize] = r(16.0, 712.0, 72.0, 72.0);
    player.rects[PlayerPart::Title as usize] = r(100.0, 724.0, 200.0, 20.0);
    player.rects[PlayerPart::Artist as usize] = r(100.0, 746.0, 200.0, 18.0);
    player.rects[PlayerPart::Utility as usize] = r(980.0, 720.0, 284.0, 56.0);
    player.rects[PlayerPart::UtilityButtons as usize] = r(980.0, 730.0, 200.0, 36.0);
    player.rects[PlayerPart::Slider as usize] = r(1060.0, 738.0, 110.0, 20.0);
    player.rects[PlayerPart::Queue as usize] = r(1190.0, 730.0, 36.0, 36.0);
    let row = |i: usize, id: &str, title: &str| TrackRow {
        index: i,
        track_id: id.into(),
        title: title.into(),
        artists: vec![Link {
            id: "77".into(),
            name: "Artist".into(),
        }],
        album: Some(Link {
            id: "55".into(),
            name: "Album".into(),
        }),
        duration: Some(200.0),
        playing: i == 0,
        rect: r(260.0, 300.0 + i as f32 * 48.0, 1000.0, 48.0),
        number: Some(i + 1),
        number_rect: r(260.0, 300.0 + i as f32 * 48.0, 40.0, 48.0),
        saved: Some(i == 1),
        explicit: i == 2,
        buttons: [1180.0, 1212.0, 1244.0].map(|x| r(x, 312.0 + i as f32 * 48.0, 24.0, 24.0)),
        ..TrackRow::default()
    };
    Frame {
        viewport: [1280.0, 800.0],
        path: "/album/55".into(),
        light: false,
        reduced_motion: false,
        shell: Shell {
            rect: r(0.0, 0.0, 1280.0, 800.0),
            bar: r(0.0, 0.0, 1280.0, 36.0),
            main: r(0.0, 36.0, 1280.0, 664.0),
            header: r(240.0, 36.0, 1040.0, 56.0),
            search: r(500.0, 44.0, 300.0, 36.0),
            ..Shell::default()
        },
        sidebar: Sidebar {
            rect: r(0.0, 36.0, 240.0, 664.0),
            width: 0.0,
            collapsed: false,
            items: vec![SidebarItem {
                test: "sidebar-music".into(),
                label: "Home".into(),
                href: Some("/".into()),
                selected: true,
                rect: r(8.0, 50.0, 224.0, 32.0),
            }],
            thumbs: Vec::new(),
            rows: Vec::new(),
            row_words: Vec::new(),
            row_text: Vec::new(),
            playing: None,
            heading: None,
            heading_buttons: [None; 2],
            heading_box: None,
            header: [
                Some([24.0, 48.0, 24.0, 24.0]),
                Some([212.0, 52.0, 16.0, 16.0]),
            ],
            feed_counter: None,
            submenu: Vec::new(),
            submenu_rect: None,
            collection: None,
        },
        page: Some(Page {
            rect: r(240.0, 92.0, 1040.0, 608.0),
            page_id: Some("album".into()),
            title: Some("Album".into()),
            play: Some(HeaderButton {
                rect: r(240.0, 220.0, 400.0, 268.0),
                label: "Play".into(),
            }),
            shuffle: Some(HeaderButton {
                rect: r(412.0, 220.0, 572.0, 268.0),
                label: "Shuffle".into(),
            }),
            ..Page::default()
        }),
        lists: vec![TrackList {
            id: "album:55".into(),
            rect: r(240.0, 280.0, 1040.0, 400.0),
            rows: vec![
                row(0, "1234", "Song One"),
                row(1, "1235", "Song Two"),
                row(2, "1236", "Song Three"),
            ],
            ..TrackList::default()
        }],
        player: Some(player),
        now_playing: Some(NowPlaying {
            rect: r(240.0, 36.0, 1040.0, 664.0),
            lines: vec![
                LyricLine {
                    text: "First line".into(),
                    current: true,
                    rect: r(700.0, 300.0, 400.0, 40.0),
                },
                LyricLine {
                    text: "Second line".into(),
                    ..LyricLine::default()
                },
            ],
            lyrics_rect: r(700.0, 100.0, 500.0, 580.0),
            synced: true,
            ..NowPlaying::default()
        }),
        queue_title: None,
        queue_header_buttons: [None; 2],
        queue_panel: None,
        queue_sidebar: None,
        queue_rows: Vec::new(),
        context_menu: Some(ContextMenu {
            rect: r(400.0, 300.0, 220.0, 120.0),
            items: vec![MenuItem {
                action: "track-radio".into(),
                label: "Go to track radio".into(),
                ..MenuItem::default()
            }],
            ..ContextMenu::default()
        }),
        modal: None,
        main_scroll: Some([0.0, 1600.0]),
        node_rects: Vec::new(),
        under_now_playing: false,
    }
}

/// [`build`] of [`sample_frame`].
pub fn sample_tree() -> HostTree {
    build(&sample_frame())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn find<'a>(tree: &'a HostTree, key: &str) -> &'a HostNode {
        tree.nodes
            .iter()
            .find(|n| n.key == key)
            .unwrap_or_else(|| panic!("no node {key}"))
    }

    /// A theme's rules name TIDAL 2.49's own classes, hash and all.
    #[test]
    fn the_header_and_the_player_bar_carry_tidals_own_classes() {
        let tree = build(&sample_frame());
        for (key, class) in [
            (keys::SEARCH, "_searchFieldWithPopover_267e090"),
            (keys::PLAYER_CONTENT, "_playerContent_8ec26af"),
            (keys::CENTER_SECTION, "_centerSection_d198fed"),
            (keys::TRACK_INFO, "_trackInfo_739e710"),
            (keys::SHUFFLE, "_shuffleButton_545c75a"),
            (keys::REPEAT, "_repeatButton_729613e"),
        ] {
            let node = find(&tree, key);
            let own = node.attrs.iter().find(|(name, _)| name == "class");
            let own = own.map_or("", |(_, value)| value);
            assert!(own.split(' ').any(|c| c == class), "{key}: {own}");
        }
    }

    /// Home's shortcut tiles as TIDAL 2.46.0 has them: an artist's name in
    /// `div._marketText_1lyag_1._medium10_1lyag_210` under the tile, another
    /// tile's name and second line in `div._textWrapper_da25926`, and each
    /// tile's `shortcut-play-button` titled Play.
    #[test]
    fn home_tiles_hold_their_words_and_play_button() {
        let mut frame = sample_frame();
        if let Some(page) = frame.page.as_mut() {
            page.feed = true;
            page.tiles = vec![
                Tile {
                    rect: Some([240.0, 100.0, 300.0, 60.0]),
                    kind: TileKind::Playlist,
                    title: "e2".into(),
                    subtitle: "Created by me".into(),
                    play: Some([500.0, 114.0, 32.0, 32.0]),
                    ..Tile::default()
                },
                Tile {
                    rect: Some([548.0, 100.0, 300.0, 60.0]),
                    kind: TileKind::Artist,
                    title: "Lana Del Rey".into(),
                    subtitle: "Artist".into(),
                    ..Tile::default()
                },
            ];
        }
        let tree = build(&frame);
        let wrapper = find(&tree, &keys::tile_text(0));
        assert_eq!(attr(wrapper, "class"), Some("_textWrapper_da25926"));
        assert_eq!(wrapper.parent.as_deref(), Some(keys::tile_item(0).as_str()));
        let title = find(&tree, &keys::tile_title(0));
        assert_eq!(title.text.as_deref(), Some("e2"));
        assert_eq!(
            attr(title, "class"),
            Some("_marketText_1lyag_1 _medium10_1lyag_210")
        );
        let second = find(&tree, &keys::tile_subtitle(0));
        assert_eq!(second.text.as_deref(), Some("Created by me"));
        assert_eq!(second.parent.as_deref(), Some(keys::tile_text(0).as_str()));
        let artist = find(&tree, &keys::tile_text(1));
        assert_eq!(artist.text.as_deref(), Some("Lana Del Rey"));
        assert_eq!(
            attr(artist, "class"),
            Some("_marketText_1lyag_1 _medium10_1lyag_210")
        );
        assert_eq!(artist.parent.as_deref(), Some(keys::tile_item(1).as_str()));
        assert!(tree.nodes.iter().all(|n| n.key != keys::tile_subtitle(1)));
        for i in 0..2 {
            let play = find(&tree, &keys::tile_play(i));
            assert_eq!(attr(play, "data-test"), Some("shortcut-play-button"));
            assert_eq!(attr(play, "title"), Some("Play"));
        }
        assert_eq!(
            find(&tree, &keys::tile_play(0)).rect,
            Some([500.0, 114.0, 32.0, 32.0])
        );
    }

    /// The bar's artist names and "playing from" line are TIDAL 2.47.0's
    /// leaves with their words' boxes: `span._playingFrom_27443b0 > svg
    /// [source-type-icon], span._playingFromText_ba18302 > a`.
    #[test]
    fn player_bar_artists_and_source_line_hold_their_words() {
        let mut frame = sample_frame();
        let player = frame.player.as_mut().unwrap();
        player.artist_links = vec![Some([100.0, 747.0, 40.0, 15.0])];
        player.playing_from = Some(("e2".into(), Some("/playlist/abc".into())));
        player.rects[PlayerPart::PlayingFrom as usize] = Some([100.0, 768.0, 30.0, 18.0]);
        player.rects[PlayerPart::SourceIcon as usize] = Some([100.0, 771.0, 12.0, 12.0]);
        player.rects[PlayerPart::SourceText as usize] = Some([116.0, 768.0, 14.0, 18.0]);
        let tree = build(&frame);
        let artist = find(&tree, &format!("{}:0", keys::ARTIST));
        assert_eq!(artist.rect, Some([100.0, 747.0, 40.0, 15.0]));
        let line = find(&tree, keys::PLAYING_FROM);
        assert_eq!(line.parent.as_deref(), Some(keys::TITLE_STACK));
        assert_eq!(attr(line, "class"), Some("_playingFrom_27443b0"));
        let icon = find(&tree, keys::SOURCE_ICON);
        assert_eq!(attr(icon, "data-test"), Some("source-type-icon"));
        assert_eq!(icon.rect, Some([100.0, 771.0, 12.0, 12.0]));
        let text = find(&tree, keys::SOURCE_TEXT);
        assert!(
            attr(text, "class")
                .unwrap()
                .contains("_playingFromText_ba18302")
        );
        let link = find(&tree, keys::SOURCE_LINK);
        assert_eq!(link.parent.as_deref(), Some(keys::SOURCE_TEXT));
        assert_eq!(link.text.as_deref(), Some("e2"));
        assert_eq!(attr(link, "href"), Some("/playlist/abc"));
        assert_eq!(link.rect, Some([116.0, 768.0, 14.0, 18.0]));
        // Nothing playing from anywhere: no line.
        let mut frame = sample_frame();
        frame.player.as_mut().unwrap().playing_from = None;
        let tree = build(&frame);
        assert!(tree.nodes.iter().all(|n| n.key != keys::PLAYING_FROM));
    }

    /// A row of Featured promotions is TIDAL 2.47.0's `section
    /// [occluded-hscroll]`, each promotion its `promo-cell` with each line of
    /// words in a leaf at the words' box.
    #[test]
    fn featured_promotions_hold_their_words() {
        let mut frame = sample_frame();
        let page = frame.page.as_mut().unwrap();
        page.shelves = vec![Some([288.0, 178.0, 1264.0, 254.0])];
        page.shelf_modules = vec![String::new()];
        page.shelf_headers = vec![None];
        let line = |words: &str, y: f32, h: f32, w: f32| {
            Some(PromoLine {
                words: words.into(),
                line: Some([288.0, y, 234.0, h]),
                rect: Some([288.0, y, w, h]),
            })
        };
        page.promos = vec![PromoCard {
            shelf: Some(0),
            rect: Some([288.0, 178.0, 234.0, 254.0]),
            image: Some([288.0, 178.0, 234.0, 170.0]),
            text: Some([288.0, 348.0, 234.0, 84.0]),
            lines: [
                line("LISTEN", 364.0, 12.0, 41.0),
                line("Uploads", 384.0, 24.0, 90.0),
                None,
            ],
        }];
        let tree = build(&frame);
        let row = find(&tree, &keys::shelf(0));
        assert_eq!(row.tag, "section");
        assert_eq!(attr(row, "data-test"), Some("occluded-hscroll"));
        let card = find(&tree, &keys::promo(0, "card"));
        assert_eq!(attr(card, "data-test"), Some("promo-cell"));
        assert_eq!(
            card.parent.as_deref(),
            Some(keys::promo(0, "link").as_str())
        );
        assert_eq!(
            find(&tree, &keys::promo(0, "cell")).parent.as_deref(),
            Some(keys::shelf(0).as_str())
        );
        let kicker = find(&tree, &keys::promo(0, "kicker"));
        assert_eq!(kicker.text.as_deref(), Some("LISTEN"));
        assert_eq!(kicker.rect, Some([288.0, 364.0, 41.0, 12.0]));
        assert_eq!(
            attr(kicker, "class"),
            Some("wave-text-capital-demi _header_1e461f6")
        );
        let title = find(&tree, &keys::promo(0, "title"));
        assert_eq!(
            title.parent.as_deref(),
            Some(keys::promo(0, "title-box").as_str())
        );
        assert!(tree.nodes.iter().all(|n| n.key != keys::promo(0, "words")));
        assert!(
            tree.nodes
                .iter()
                .all(|n| n.parent.as_deref() != Some(title.key.as_str()))
        );
    }

    /// A search hit's detail line holds each of its words in a leaf at
    /// the words' box: the kind, the dot and each artist's link
    /// (`div._detailContainer_ > span, span, span > span.artist-link > a`),
    /// the container as wide as the words.
    #[test]
    fn search_hit_detail_words_have_their_boxes() {
        let mut frame = sample_frame();
        let page = frame.page.as_mut().unwrap();
        page.search_hits = vec![SearchHit {
            index: 0,
            id: "9".into(),
            kind: "album",
            rect: Some([276.0, 200.0, 1288.0, 80.0]),
            title: "NF".into(),
            kind_words: Some("Album".into()),
            names: vec![("NF".into(), Some("/artist/1".into()))],
            detail_rect: Some([364.0, 228.0, 1140.0, 20.0]),
            detail_words: Some([364.0, 228.0, 77.0, 20.0]),
            kind_rect: Some([364.0, 228.0, 42.0, 20.0]),
            dot_rect: Some([406.0, 228.0, 17.0, 20.0]),
            names_rect: Some([423.0, 228.0, 18.0, 20.0]),
            name_rects: vec![Some([423.0, 228.0, 18.0, 20.0])],
            ..SearchHit::default()
        }];
        let tree = build(&frame);
        let part = |name: &str| find(&tree, &keys::search_hit_part(0, name));
        assert_eq!(part("detail").rect, Some([364.0, 228.0, 77.0, 20.0]));
        assert_eq!(part("description").rect, Some([364.0, 228.0, 77.0, 20.0]));
        assert_eq!(part("kind").rect, Some([364.0, 228.0, 1140.0, 20.0]));
        assert_eq!(part("kind-words").rect, Some([364.0, 228.0, 42.0, 20.0]));
        assert_eq!(part("dot").rect, Some([406.0, 228.0, 17.0, 20.0]));
        assert_eq!(part("names-link").rect, Some([423.0, 228.0, 18.0, 20.0]));
        let name = part("name:0");
        assert_eq!(name.rect, Some([423.0, 228.0, 18.0, 20.0]));
        assert_eq!(
            name.parent.as_deref(),
            Some(keys::search_hit_part(0, "names-link").as_str())
        );
    }

    /// A queue row's artists are links at their names' boxes, as TIDAL's
    /// `span._artistText_ > a[grid-item-detail-text-title-artist]`.
    #[test]
    fn queue_artist_links_have_their_boxes() {
        let mut frame = sample_frame();
        frame.queue_panel = Some((Some([1258.0, 60.0, 334.0, 732.0]), false));
        frame.queue_rows = vec![QueueRow {
            id: "next:0".into(),
            priority: "priority_none",
            artists: vec![
                Link {
                    id: "1".into(),
                    name: "Jeremih".into(),
                },
                Link {
                    id: "2".into(),
                    name: "50 Cent".into(),
                },
            ],
            rect: Some([1275.0, 151.0, 300.0, 60.0]),
            artist_rect: Some([1333.0, 173.0, 210.0, 20.0]),
            artist_links: vec![
                Some([1333.0, 175.0, 57.0, 18.0]),
                Some([1395.0, 175.0, 49.0, 18.0]),
            ],
            ..QueueRow::default()
        }];
        let tree = build(&frame);
        let first = find(&tree, "queue-item:next:0:artist:0");
        assert_eq!(first.rect, Some([1333.0, 175.0, 57.0, 18.0]));
        assert_eq!(first.parent.as_deref(), Some("queue-item:next:0:artists"));
        let second = find(&tree, "queue-item:next:0:artist:1");
        assert_eq!(second.rect, Some([1395.0, 175.0, 49.0, 18.0]));
    }

    /// The context menu's header is TIDAL 2.47.0's, its title and
    /// subtitle leaves at their lines' boxes; each row's label is a leaf at
    /// the row's box.
    #[test]
    fn context_menu_header_and_labels_hold_their_words() {
        let mut frame = sample_frame();
        let menu = frame.context_menu.as_mut().unwrap();
        menu.items[0].rect = Some([592.0, 168.0, 232.0, 42.0]);
        menu.header = Some(MenuHeader {
            rect: Some([588.0, 98.0, 240.0, 70.0]),
            image: Some([604.0, 114.0, 38.0, 38.0]),
            title: "Leave Me Alone".into(),
            title_rect: Some([654.0, 114.0, 158.0, 20.0]),
            subtitle: "NF".into(),
            subtitle_rect: Some([654.0, 134.0, 158.0, 18.0]),
        });
        let tree = build(&frame);
        let header = find(&tree, keys::CONTEXT_MENU_HEADER);
        assert_eq!(header.parent.as_deref(), Some(keys::CONTEXT_MENU));
        assert_eq!(
            attr(find(&tree, keys::CONTEXT_MENU_IMAGE), "data-test"),
            Some("context-menu-album-image")
        );
        assert_eq!(
            find(&tree, keys::CONTEXT_MENU_TITLES).rect,
            Some([654.0, 114.0, 158.0, 38.0])
        );
        let title = find(&tree, keys::CONTEXT_MENU_TITLE);
        assert_eq!(attr(title, "data-test"), Some("contextmenu-title"));
        assert_eq!(title.text.as_deref(), Some("Leave Me Alone"));
        let subtitle = find(&tree, keys::CONTEXT_MENU_SUBTITLE);
        assert_eq!(attr(subtitle, "class"), Some("_subTitle_193bdcb"));
        assert_eq!(subtitle.rect, Some([654.0, 134.0, 158.0, 18.0]));
        let row = &frame.context_menu.as_ref().unwrap().items[0];
        let label = find(&tree, &format!("{}:label", keys::menu_item(0)));
        assert_eq!(label.rect, row.rect);
        assert!(label.rect.is_some());
    }

    /// A song row's album cell has its box and its link the words' box:
    /// TIDAL 2.47.0's `div._albumColumn_907bff3[track-row-album] >
    /// a._albumText_ddf6a0e` (148 x 48 round a 99 x 20 link).
    #[test]
    fn song_rows_album_cell_and_link_have_their_boxes() {
        let mut frame = sample_frame();
        let row = &mut frame.lists[0].rows[0];
        row.album_rect = Some([786.0, 300.0, 115.0, 48.0]);
        row.album_words = Some([786.0, 314.0, 99.0, 20.0]);
        let list = frame.lists[0].id.clone();
        let tree = build(&frame);
        let cell = find(&tree, &keys::row_cell(&list, 0, "album"));
        assert_eq!(cell.rect, Some([786.0, 300.0, 115.0, 48.0]));
        let link = find(&tree, &keys::row_cell(&list, 0, "album-link"));
        assert_eq!(link.rect, Some([786.0, 314.0, 99.0, 20.0]));
        assert_eq!(link.text.as_deref(), Some("Album"));
    }

    /// An artist's Top Tracks: the headings as drawn (`th` round its
    /// label's words) and each artist link at its name's box.
    #[test]
    fn artist_top_tracks_headings_and_artists_have_their_boxes() {
        let mut frame = sample_frame();
        frame.page.as_mut().unwrap().page_id = Some("artist".into());
        let list = &mut frame.lists[0];
        list.id = "artist:art0".into();
        list.header_cells = vec![(
            "title-col".into(),
            [380.0, 700.0, 50.0, 30.0],
            [384.0, 708.0, 42.0, 14.0],
        )];
        list.rows[0].artist_links = vec![Some([720.0, 314.0, 50.0, 19.0])];
        let tree = build(&frame);
        let table = keys::list("artist:art0");
        let heading = find(&tree, &format!("{table}:title-col"));
        assert_eq!(heading.rect, Some([380.0, 700.0, 50.0, 30.0]));
        let label = find(&tree, &format!("{table}:title-col:label"));
        assert_eq!(label.text.as_deref(), Some("TITLE"));
        assert_eq!(label.rect, Some([384.0, 708.0, 42.0, 14.0]));
        let artist = find(&tree, &keys::row_cell("artist:art0", 0, "artist:0"));
        assert_eq!(artist.rect, Some([720.0, 314.0, 50.0, 19.0]));
    }

    #[test]
    fn module_classes_are_stable_and_literal_where_hard_coded() {
        assert_eq!(module_class("nativeRange"), "_nativeRange_7e12413");
        let bar = module_class("bar");
        assert!(bar.starts_with("_bar_"));
        assert_eq!(bar.len(), "_bar_".len() + 7);
        assert_eq!(bar, module_class("bar"));
        assert!(bar["_bar_".len()..].chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn row_keys_are_what_format_wrote() {
        for list in ["album:alb0", "playlist:pl1", "queue", ""] {
            for index in [0usize, 7, 10, 12345, usize::MAX] {
                assert_eq!(keys::row(list, index), format!("row:{list}:{index}"));
                for cell in ["title", "title-text", "index-overlay", ""] {
                    assert_eq!(
                        keys::row_cell(list, index, cell),
                        format!("row:{list}:{index}:{cell}")
                    );
                }
            }
        }
    }

    #[test]
    fn a_trees_tags_and_attribute_names_are_literals_not_copies() {
        let tree = sample_tree();
        assert!(tree.nodes.len() > 100);
        for node in &tree.nodes {
            assert!(
                matches!(node.tag, std::borrow::Cow::Borrowed(_)),
                "{} copies its tag",
                node.key
            );
            for (name, _) in &node.attrs {
                assert!(
                    matches!(name, std::borrow::Cow::Borrowed(_)),
                    "{} copies the attribute {name}",
                    node.key
                );
            }
        }
        // What plugins are sent is the same JSON as with owned strings.
        let row = find(&tree, &keys::row("album:55", 0));
        let json = serde_json::to_value(row).unwrap();
        assert_eq!(json["tag"], "div");
        assert_eq!(
            json["attrs"][0],
            serde_json::json!(["class", attr(row, "class").unwrap()])
        );
    }

    #[test]
    fn sample_tree_has_unique_keys_and_parents_first() {
        let tree = sample_tree();
        let mut seen = HashSet::new();
        for node in &tree.nodes {
            if let Some(parent) = &node.parent {
                assert!(
                    seen.contains(parent.as_str()),
                    "{} before parent {parent}",
                    node.key
                );
            }
            assert!(seen.insert(node.key.as_str()), "duplicate key {}", node.key);
        }
    }

    /// Lunallena matches `[style="width: 240px;"]` to slide TIDAL's sidebar
    /// out and reads `--sidebarWidth` to lay `#main` under it: the wrapper
    /// carries TIDAL's fixed 240 whatever width the user dragged Tidalfast's
    /// sidebar to, the rail its own width, and the container row the
    /// variables with the real width.
    /// TIDAL 2.47.0 keeps a play button in each library row's picture, shown
    /// under the pointer (in its records): a translator names it there.
    #[test]
    fn a_library_rows_picture_holds_tidals_play_button() {
        let mut frame = sample_frame();
        frame.sidebar.thumbs = vec![Some([10.0, 100.0, 40.0, 40.0])];
        let tree = build(&frame);
        let play = tree
            .nodes
            .iter()
            .find(|n| n.key == format!("{}:overlay:play", keys::thumb(0)))
            .expect("the play button");
        assert_eq!(attr(play, "class"), Some("_playButton_eb70a43"));
        assert_eq!(attr(play, "aria-label"), Some("Play"));
        assert_eq!(attr(play, "title"), Some("Play"));
        assert_eq!(play.rect, None);
    }

    #[test]
    fn the_sidebar_wrapper_carries_tidals_width_and_the_row_the_width_variables() {
        let style = |frame: &Frame, key: &str| {
            let tree = build(frame);
            attr(find(&tree, key), "style").map(str::to_string)
        };
        let mut frame = sample_frame();
        assert_eq!(style(&frame, keys::SIDEBAR), None, "width unknown");
        assert_eq!(style(&frame, keys::CONTAINER_ROW), None);
        frame.sidebar.width = 300.0;
        assert_eq!(
            style(&frame, keys::SIDEBAR).as_deref(),
            Some("width: 240px;")
        );
        assert_eq!(
            style(&frame, keys::CONTAINER_ROW).as_deref(),
            Some("--sidebarWidth: 300px; --collapsedSidebarWidth: 72px;")
        );
        frame.sidebar.width = 240.0;
        assert_eq!(
            style(&frame, keys::SIDEBAR).as_deref(),
            Some("width: 240px;")
        );
        frame.sidebar.width = 72.0;
        frame.sidebar.collapsed = true;
        assert_eq!(
            style(&frame, keys::SIDEBAR).as_deref(),
            Some("width: 72px;")
        );
        assert_eq!(
            style(&frame, keys::CONTAINER_ROW).as_deref(),
            Some("--sidebarWidth: 72px; --collapsedSidebarWidth: 72px;")
        );
    }

    #[test]
    fn the_player_wrapper_carries_the_open_queues_width() {
        let style = |frame: &Frame| {
            let tree = build(frame);
            attr(find(&tree, keys::SHELL), "style").map(str::to_string)
        };
        let mut frame = sample_frame();
        frame.queue_sidebar = Some(false);
        assert_eq!(style(&frame).as_deref(), Some("--playQueueWidth: 0px;"));
        frame.queue_sidebar = Some(true);
        frame.queue_panel = Some((Some([1787.0, 60.0, 334.0, 900.0]), false));
        assert_eq!(style(&frame).as_deref(), Some("--playQueueWidth: 350px;"));
    }

    #[test]
    fn anchors_carry_tidal_markup() {
        let tree = sample_tree();
        let footer = find(&tree, keys::FOOTER);
        assert_eq!(attr(footer, "id"), Some("footerPlayer"));
        assert_eq!(attr(footer, "data-test"), Some("footer-player"));
        let slider = find(&tree, keys::SLIDER);
        assert!(
            attr(slider, "class")
                .unwrap()
                .starts_with("_sliderContainer_")
        );
        assert_eq!(slider.parent.as_deref(), Some(keys::UTILITY_BUTTONS));
        let range = find(&tree, keys::VOLUME_RANGE);
        assert_eq!(
            attr(range, "class"),
            Some("native-range _nativeRange_7e12413")
        );
        assert_eq!(range.value.as_deref(), Some("50"));
        // TIDAL 2.46.0's utility container: the buttons, then the badge's
        // box; no `_moreContainer_`, full screen or lyrics button there.
        let children = |parent: &str| -> Vec<&str> {
            tree.nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some(parent))
                .map(|n| n.key.as_str())
                .collect()
        };
        assert_eq!(
            children(keys::UTILITY),
            [keys::UTILITY_BUTTONS, keys::QUALITY]
        );
        assert_eq!(
            children(keys::UTILITY_BUTTONS),
            [
                keys::QUEUE,
                keys::SOUND_OUTPUT,
                keys::SLIDER,
                keys::MINI_PLAYER
            ]
        );
        for n in &tree.nodes {
            let class = attr(n, "class").unwrap_or_default();
            let test = attr(n, "data-test").unwrap_or_default();
            assert!(!class.contains("_moreContainer_"), "{}", n.key);
            assert!(test != "request-fullscreen", "{}", n.key);
            assert!(
                test != "toggle-lyrics" || n.parent.as_deref() == Some(keys::NP_CONTENT_BUTTONS),
                "{}",
                n.key
            );
        }
        assert_eq!(
            attr(find(&tree, keys::MINI_PLAYER), "data-test"),
            Some("enter-compact-mode")
        );
        assert_eq!(
            attr(find(&tree, keys::SOUND_OUTPUT), "data-test"),
            Some("select-device")
        );
        let link = find(&tree, keys::TITLE_LINK);
        assert_eq!(attr(link, "href"), Some("/track/1234"));
        let row = find(&tree, &keys::row("album:55", 1));
        assert_eq!(attr(row, "data-test"), Some("tracklist-row"));
        assert_eq!(attr(row, "data-track-id"), Some("1235"));
        assert_eq!(attr(row, "data-index"), Some("1"));
        let line = find(&tree, &keys::lyric(0));
        assert_eq!(attr(line, "data-current"), Some("true"));
        assert!(attr(line, "class").unwrap().contains("_current_"));
        let item = find(&tree, "contextmenu:0:a");
        assert_eq!(attr(item, "data-test"), Some("track-radio"));
        let badge = find(&tree, keys::QUALITY_BADGE);
        assert_eq!(attr(badge, "data-test"), Some("quality-badge-LOSSLESS"));
        assert_eq!(attr(badge, "class"), Some("_badge_7b2911e _high_4b5525b"));
        let gradient = find(&tree, keys::QUALITY_GRADIENT_HIGH);
        assert_eq!(gradient.parent.as_deref(), Some(keys::QUALITY_BADGE));
        assert_eq!(attr(gradient, "class"), Some("_gradientHigh_87f2c3b"));
    }

    /// TIDAL's Collection entry is a button, selected by class alone
    /// (captured); the links carry `aria-current`.
    #[test]
    fn only_the_links_of_the_sidebar_are_the_current_page() {
        let mut frame = sample_frame();
        for (test, label) in [
            ("sidebar-collection-menu", "Collection"),
            ("sidebar-feed", "Feed"),
        ] {
            frame.sidebar.items.push(SidebarItem {
                test: test.into(),
                label: label.into(),
                href: None,
                selected: true,
                rect: None,
            });
        }
        let tree = build(&frame);
        let button = find(&tree, &keys::sidebar_item("sidebar-collection-menu"));
        assert!(attr(button, "class").unwrap().contains("_selected_29027d1"));
        assert_eq!(attr(button, "aria-current"), None);
        let link = find(&tree, &keys::sidebar_item("sidebar-feed"));
        assert_eq!(attr(link, "aria-current"), Some("page"));
    }

    /// TIDAL 2.46.0's Collection submenu is in the document whether it is
    /// open or not (captured): `div._submenu_1951fe4` after the Collection
    /// button, `_visible_c258a15` while open, each page a
    /// `a[data-test=sidebar-collection-<page>]._submenuItem_3d0e609` with
    /// its icon and `span._label_cd5bc9e`, the page shown `_active_c099c70`
    /// (uwu-ifier and korean-translation rewrite the names as Home loads).
    #[test]
    fn the_collection_submenu_is_in_the_page_open_or_not() {
        let mut frame = sample_frame();
        frame.sidebar.items.push(SidebarItem {
            test: "sidebar-collection-menu".into(),
            label: "Collection".into(),
            href: Some("/my-collection".into()),
            selected: false,
            rect: None,
        });
        frame.sidebar.submenu = vec![
            SubmenuItem {
                test: "sidebar-collection-albums".into(),
                label: "Albums".into(),
                href: "/my-collection/albums".into(),
                active: true,
                rect: None,
            },
            SubmenuItem {
                test: "sidebar-collection-purchases".into(),
                label: "Purchases".into(),
                href: "/my-collection/purchases".into(),
                active: false,
                rect: None,
            },
        ];
        let tree = build(&frame);
        let submenu = find(&tree, keys::COLLECTION_SUBMENU);
        assert_eq!(submenu.parent.as_deref(), Some(keys::COLLECTION_WRAPPER));
        assert_eq!(attr(submenu, "class"), Some("_submenu_1951fe4"));
        assert_eq!(attr(submenu, "role"), Some("menu"));
        assert_eq!(attr(submenu, "tabindex"), Some("-1"));
        let albums = find(&tree, &keys::sidebar_item("sidebar-collection-albums"));
        assert_eq!(albums.parent.as_deref(), Some(keys::COLLECTION_SUBMENU));
        assert_eq!(albums.tag, "a");
        assert_eq!(attr(albums, "data-test"), Some("sidebar-collection-albums"));
        assert_eq!(attr(albums, "role"), Some("menuitem"));
        assert_eq!(
            attr(albums, "class"),
            Some("_submenuItem_3d0e609 _active_c099c70")
        );
        assert_eq!(attr(albums, "href"), Some("/my-collection/albums"));
        let label = find(
            &tree,
            &keys::sidebar_item_label("sidebar-collection-albums"),
        );
        assert_eq!(label.text.as_deref(), Some("Albums"));
        assert_eq!(
            attr(label, "class"),
            Some("_marketText_1lyag_1 _semibold20_1lyag_246 _label_cd5bc9e")
        );
        assert_eq!(
            find(&tree, &keys::sidebar_item_icon("sidebar-collection-albums"))
                .parent
                .as_deref(),
            Some(albums.key.as_str())
        );
        let purchases = keys::sidebar_item("sidebar-collection-purchases");
        assert_eq!(
            find(&tree, &format!("{purchases}:badge")).parent.as_deref(),
            Some(purchases.as_str())
        );
        // Open: the submenu is visible and its pages have their boxes.
        frame.sidebar.submenu_rect = Some([240.0, 300.0, 200.0, 330.0]);
        frame.sidebar.submenu[0].rect = Some([244.0, 304.0, 190.0, 40.0]);
        let tree = build(&frame);
        assert_eq!(
            attr(find(&tree, keys::COLLECTION_SUBMENU), "class"),
            Some("_submenu_1951fe4 _visible_c258a15")
        );
        assert_eq!(
            find(&tree, &keys::sidebar_item("sidebar-collection-albums")).rect,
            Some([244.0, 304.0, 190.0, 40.0])
        );
    }

    /// With the collection in the sidebar (`pinCollectionToSidebar`) TIDAL
    /// 2.46.0 renders no Collection submenu: its bundle lists the pages first
    /// in the list's scroll area, `div._collectionSection_d0e664b` with the
    /// heading `div._sectionHeader_f4932eb` and each page a navigation row,
    /// `a._navigationItem_4e9deae[data-test=sidebar-collection-<page>]` with
    /// its small icon and `span._title_f46b277` holding its name.
    #[test]
    fn with_the_collection_in_the_sidebar_its_pages_are_rows_not_a_submenu() {
        let mut frame = sample_frame();
        frame.sidebar.items.push(SidebarItem {
            test: "sidebar-collection-menu".into(),
            label: "Collection".into(),
            href: Some("/my-collection".into()),
            selected: false,
            rect: None,
        });
        frame.sidebar.collection = Some(CollectionSection {
            title: "Collection".into(),
            heading: Some([0.0, 300.0, 240.0, 54.0]),
            rows: vec![
                SidebarItem {
                    test: "sidebar-collection-albums".into(),
                    label: "Albums".into(),
                    href: Some("/my-collection/albums".into()),
                    selected: true,
                    rect: Some([16.0, 354.0, 208.0, 40.0]),
                },
                SidebarItem {
                    test: "sidebar-collection-tracks".into(),
                    label: "Tracks".into(),
                    href: Some("/my-collection/tracks".into()),
                    selected: false,
                    rect: Some([16.0, 394.0, 208.0, 40.0]),
                },
            ],
        });
        let tree = build(&frame);
        assert!(
            !tree.nodes.iter().any(|n| n.key == keys::COLLECTION_SUBMENU),
            "no submenu"
        );
        let section = find(&tree, keys::COLLECTION_SECTION);
        assert_eq!(section.parent.as_deref(), Some(keys::LIST_INNER));
        assert_eq!(attr(section, "class"), Some("_collectionSection_d0e664b"));
        assert_eq!(section.rect, Some([0.0, 300.0, 240.0, 134.0]));
        // First in the list's scroll area, before "All playlists".
        let inner = tree
            .nodes
            .iter()
            .position(|n| n.key == keys::LIST_INNER)
            .unwrap();
        assert_eq!(tree.nodes[inner + 1].key, keys::COLLECTION_SECTION);
        let header = find(&tree, keys::COLLECTION_SECTION_HEADER);
        assert_eq!(header.parent.as_deref(), Some(keys::COLLECTION_SECTION));
        assert_eq!(header.text.as_deref(), Some("Collection"));
        assert_eq!(
            attr(header, "class"),
            Some("_marketText_1lyag_1 _medium20_1lyag_192 _sectionHeader_f4932eb")
        );
        let albums = find(&tree, &keys::sidebar_item("sidebar-collection-albums"));
        assert_eq!(albums.parent.as_deref(), Some(keys::COLLECTION_SECTION));
        assert_eq!(albums.tag, "a");
        assert_eq!(attr(albums, "data-test"), Some("sidebar-collection-albums"));
        assert_eq!(
            attr(albums, "class"),
            Some("_navigationItem_4e9deae _selected_29027d1")
        );
        assert_eq!(attr(albums, "href"), Some("/my-collection/albums"));
        assert_eq!(albums.rect, Some([16.0, 354.0, 208.0, 40.0]));
        assert_eq!(
            attr(
                find(&tree, &keys::sidebar_item_icon("sidebar-collection-albums")),
                "class"
            ),
            Some("_icon_77f3f89 _icon_b8b52c1 _smallIcon_e87c031")
        );
        let label = find(
            &tree,
            &keys::sidebar_item_label("sidebar-collection-albums"),
        );
        assert_eq!(label.parent.as_deref(), Some(albums.key.as_str()));
        assert_eq!(label.text.as_deref(), Some("Albums"));
        assert_eq!(
            attr(label, "class"),
            Some("_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277")
        );
        assert_eq!(
            attr(
                find(&tree, &keys::sidebar_item("sidebar-collection-tracks")),
                "class"
            ),
            Some("_navigationItem_4e9deae")
        );
    }

    /// Before a song's stream says, TIDAL 2.46.0's badge names the quality
    /// the song is expected at (its selector: the stream's quality, else the
    /// user's streaming quality capped by the song's) and has TIDAL's words
    /// for a badge with no bit depth or sample rate yet: a lossy quality's
    /// bit rate, else "LOW". radiant-lyrics colours the progress bar by it
    /// at load. Without an expected quality it has none, and once the stream
    /// says, the stream's.
    #[test]
    fn a_badge_waiting_for_its_stream_names_the_expected_quality() {
        let badge_of = |quality: Option<&str>, expected: Option<&str>| {
            let mut frame = sample_frame();
            let p = frame.player.as_mut().unwrap();
            p.quality = quality.map(str::to_string);
            p.expected_quality = expected.map(str::to_string);
            let tree = build(&frame);
            let badge = find(&tree, keys::QUALITY_BADGE);
            (
                attr(badge, "data-test-quality-badge-streaming-quality").map(str::to_string),
                attr(badge, "data-test").map(str::to_string),
                attr(badge, "class").map(str::to_string),
                find(&tree, keys::QUALITY_LABEL).text.clone(),
            )
        };
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            badge_of(None, Some("LOSSLESS")),
            (
                s("LOSSLESS"),
                s("quality-badge-LOSSLESS"),
                s("_badge_7b2911e _high_4b5525b"),
                s("LOW")
            )
        );
        let max = badge_of(None, Some("HI_RES_LOSSLESS"));
        assert_eq!((max.0, max.3), (s("HI_RES_LOSSLESS"), s("LOW")));
        assert_eq!(badge_of(None, Some("HIGH")).3, s("320 kbps"));
        assert_eq!(badge_of(None, Some("LOW")).3, s("96 kbps"));
        assert_eq!(
            badge_of(None, None),
            (s(""), s("quality-badge-low"), s("_badge_7b2911e"), s(""))
        );
        assert_eq!(
            badge_of(Some("LOSSLESS"), Some("HI_RES_LOSSLESS")),
            (
                s("LOSSLESS"),
                s("quality-badge-LOSSLESS"),
                s("_badge_7b2911e _high_4b5525b"),
                s("16-bit 44.1kHz")
            )
        );
    }

    /// Once the stream here says, TIDAL 2.46.0's badge (its bundle, `m1e`)
    /// reads the stream's figures (a lossless stream's bit depth and sample
    /// rate); without them, its words for the quality alone: a lossy one's
    /// bit rate, else "LOW". The anchors read "HIGH", "HIGH" and "LOW".
    #[test]
    fn the_badge_of_a_stream_reads_tidals_words() {
        let words_of = |quality: &str, words: Option<&str>| {
            let mut frame = sample_frame();
            let p = frame.player.as_mut().unwrap();
            p.quality = Some(quality.to_string());
            p.quality_words = words.map(str::to_string);
            let tree = build(&frame);
            find(&tree, keys::QUALITY_LABEL)
                .text
                .clone()
                .unwrap_or_default()
        };
        assert_eq!(
            words_of("LOSSLESS", Some("16-bit 44.1kHz")),
            "16-bit 44.1kHz"
        );
        assert_eq!(
            words_of("HI_RES_LOSSLESS", Some("24-bit 96.0kHz")),
            "24-bit 96.0kHz"
        );
        assert_eq!(words_of("LOSSLESS", None), "LOW");
        assert_eq!(words_of("HIGH", None), "320 kbps");
        assert_eq!(words_of("LOW", None), "96 kbps");
    }

    /// TIDAL 2.46.0's player badge (its bundle, `m1e`) holds, for every
    /// quality, its three gradient layers (low, high, max), then the words
    /// (`span._badgeText_ > span`), then the glow; its sheet shows one
    /// gradient by the badge's tier.
    #[test]
    fn the_badge_holds_tidals_three_gradients_before_its_words() {
        for quality in ["HI_RES_LOSSLESS", "LOSSLESS", "HIGH", "LOW"] {
            for (stream, expected) in [(Some(quality), None), (None, Some(quality))] {
                let mut frame = sample_frame();
                let p = frame.player.as_mut().unwrap();
                p.quality = stream.map(str::to_string);
                p.expected_quality = expected.map(str::to_string);
                let tree = build(&frame);
                let children: Vec<_> = tree
                    .nodes
                    .iter()
                    .filter(|n| n.parent.as_deref() == Some(keys::QUALITY_BADGE))
                    .map(|n| (&*n.tag, attr(n, "class").unwrap_or_default()))
                    .collect();
                assert_eq!(
                    children,
                    [
                        ("div", "_gradientLow_3f9bc0d"),
                        ("div", "_gradientHigh_87f2c3b"),
                        ("div", "_gradientMax_9111fba"),
                        (
                            "span",
                            "_marketText_1lyag_1 _paragraph10_1lyag_156 _badgeText_1c9dd30",
                        ),
                        ("div", "_glowEffect_74c5e85"),
                    ],
                    "{quality}"
                );
            }
        }
    }

    /// TIDAL 2.46.0's player badge (its bundle, `m1e`) names the quality
    /// itself in its `data-test` (`quality-badge-LOSSLESS`, captured) and is
    /// `_high_` for LOSSLESS alone, `_max_` for HI_RES_LOSSLESS, and
    /// `_badge_` alone for the lossy HIGH and LOW, whose badge shows the
    /// low gradient; the same whether the stream said or the song waits for
    /// it. A theme matching `[class="_badge_7b2911e"]` reaches a High badge.
    #[test]
    fn the_player_badge_is_tidals_for_each_quality() {
        let badge_of = |quality: Option<&str>, expected: Option<&str>| {
            let mut frame = sample_frame();
            let p = frame.player.as_mut().unwrap();
            p.quality = quality.map(str::to_string);
            p.expected_quality = expected.map(str::to_string);
            let tree = build(&frame);
            let badge = find(&tree, keys::QUALITY_BADGE);
            let shown = shown_quality_gradient(quality.or(expected).unwrap_or_default());
            (
                attr(badge, "data-test").unwrap_or_default().to_string(),
                attr(badge, "class").unwrap_or_default().to_string(),
                attr(find(&tree, shown), "class")
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        let want = |test: &str, class: &str, gradient: &str| {
            (test.to_string(), class.to_string(), gradient.to_string())
        };
        for (quality, expected) in [
            (
                "HI_RES_LOSSLESS",
                want(
                    "quality-badge-HI_RES_LOSSLESS",
                    "_badge_7b2911e _max_894bc7c",
                    "_gradientMax_9111fba",
                ),
            ),
            (
                "LOSSLESS",
                want(
                    "quality-badge-LOSSLESS",
                    "_badge_7b2911e _high_4b5525b",
                    "_gradientHigh_87f2c3b",
                ),
            ),
            (
                "HIGH",
                want(
                    "quality-badge-HIGH",
                    "_badge_7b2911e",
                    "_gradientLow_3f9bc0d",
                ),
            ),
            (
                "LOW",
                want(
                    "quality-badge-LOW",
                    "_badge_7b2911e",
                    "_gradientLow_3f9bc0d",
                ),
            ),
        ] {
            assert_eq!(badge_of(Some(quality), None), expected, "{quality}");
            assert_eq!(
                badge_of(None, Some(quality)),
                expected,
                "{quality} expected"
            );
        }
    }

    /// AltPlay sizes the quality badge from the label span's `offsetWidth`
    /// (its mark plus the label's width): that must be the label's own
    /// width, not the pill's, or the badge grows by the mark's width on
    /// every pass until its texture is too big to draw.
    /// TIDAL's now-playing cover, as 3d-cover finds it: the picture is
    /// `img[data-test=now-playing-artwork]` inside a `_tilt_` box whose
    /// inline transform is the cover's lean; an animated cover is a video.
    #[test]
    fn the_now_playing_cover_sits_in_tidals_tilt_box() {
        let mut frame = sample_frame();
        if let Some(np) = frame.now_playing.as_mut() {
            np.artwork_rect = Some([300.0, 100.0, 400.0, 400.0]);
            np.cover_url = Some("https://resources.tidal.com/images/a/b/c/d/e/640x640.jpg".into());
            np.tilt = [3.256, -1.5];
        }
        let tree = build(&frame);
        let img = find(&tree, keys::NP_ARTWORK_IMG);
        assert_eq!(img.tag, "img");
        assert_eq!(attr(img, "data-test"), Some("now-playing-artwork"));
        assert_eq!(img.parent.as_deref(), Some(keys::NP_ARTWORK_TILT));
        let tilt = find(&tree, keys::NP_ARTWORK_TILT);
        let class = attr(tilt, "class").unwrap();
        assert!(
            class.contains("_tilt_") && class.contains("_artworkTilt_1c6d5cc"),
            "{class}"
        );
        assert_eq!(
            attr(tilt, "style"),
            Some("transform: perspective(1000px) rotateX(3.26deg) rotateY(-1.5deg);")
        );
        // TIDAL 2.47.0 has `div._artworkContainer_a3f2f92` between the
        // artwork's column and the tilting box.
        assert_eq!(tilt.parent.as_deref(), Some(keys::NP_ARTWORK_CONTAINER));
        assert_eq!(
            find(&tree, keys::NP_ARTWORK_CONTAINER).parent.as_deref(),
            Some(keys::NP_ARTWORK)
        );
        let wrapper = find(&tree, keys::NP_ARTWORK);
        assert_eq!(attr(wrapper, "data-test"), None);
        assert!(
            attr(wrapper, "class")
                .unwrap()
                .starts_with("_artworkWrapper_")
        );
        let glare = find(&tree, keys::NP_ARTWORK_GLARE);
        assert_eq!(attr(glare, "class"), Some("_glare_fdbaeab"));
        if let Some(np) = frame.now_playing.as_mut() {
            np.video = true;
        }
        let tree = build(&frame);
        assert_eq!(find(&tree, keys::NP_ARTWORK_IMG).tag, "video");
    }

    #[test]
    fn the_quality_label_has_its_own_width() {
        let mut frame = sample_frame();
        let r = |x: f32, w: f32| Some([x, 700.0, w, 24.0]);
        if let Some(player) = frame.player.as_mut() {
            player.rects[PlayerPart::Quality as usize] = r(900.0, 600.0);
            player.rects[PlayerPart::QualityLabel as usize] = r(1000.0, 50.0);
        }
        let tree = build(&frame);
        for key in [keys::QUALITY_BADGE, keys::QUALITY_TEXT, keys::QUALITY_LABEL] {
            let width = find(&tree, key).rect.map(|rect| rect[2]);
            let want = if key == keys::QUALITY_BADGE {
                600.0
            } else {
                50.0
            };
            assert_eq!(width, Some(want), "{key}");
        }
    }

    /// The play/pause button sits in a box of its own, its `parentElement`:
    /// AltPlay lays a round element over the button with `inset: 0` in it,
    /// which in the row of all the buttons would cover them all.
    #[test]
    fn the_play_button_has_its_own_box() {
        let mut frame = sample_frame();
        let r = Some([600.0, 700.0, 44.0, 44.0]);
        if let Some(player) = frame.player.as_mut() {
            player.rects[PlayerPart::Play as usize] = r;
        }
        let tree = build(&frame);
        let wrap = find(&tree, keys::PLAY_WRAP);
        assert_eq!(wrap.parent.as_deref(), Some(keys::CENTER_CONTROLS));
        assert_eq!(wrap.rect, r);
        assert_eq!(
            find(&tree, keys::PLAY).parent.as_deref(),
            Some(keys::PLAY_INNER)
        );
    }

    #[test]
    fn inner_spans_and_wrappers_exist() {
        let tree = sample_tree();
        for (key, parent, tag) in [
            (keys::TITLE_SPAN, keys::TITLE_LINK, "span"),
            (keys::QUALITY_LABEL, keys::QUALITY_TEXT, "span"),
            (keys::TITLE_STACK, keys::TRACK_CONTENT, "div"),
            // `div#sidebar-content._fixedNavigation_` in the aside (TIDAL 2.46.0).
            (keys::FIXED_NAV, keys::SIDEBAR_NAV, "div"),
            (keys::PROFILE_CONTAINER, keys::HEADER_BAR, "div"),
            (keys::PROFILE, keys::PROFILE_CONTAINER, "button"),
            (keys::HEADER_BAR, keys::HEADER, "div"),
            (keys::PROFILE_IMG, keys::PROFILE, "img"),
            (keys::NP_BUTTONS, keys::NP_HEADER, "div"),
            (keys::NP_CONTENT_BUTTONS, keys::NP_BUTTONS, "div"),
            (keys::NP_ACTION_BUTTONS, keys::NP_BUTTONS, "div"),
            (keys::NP_CLOSE, keys::NP_ACTION_BUTTONS, "button"),
            (keys::NP_FOOTER, keys::NOW_PLAYING, "div"),
        ] {
            let node = find(&tree, key);
            assert_eq!(node.parent.as_deref(), Some(parent), "{key}");
            assert_eq!(node.tag, tag, "{key}");
        }
        assert_eq!(
            find(&tree, keys::TITLE_SPAN).text.as_deref(),
            Some("Song One")
        );
        assert_eq!(find(&tree, keys::TITLE_LINK).text, None);
        assert_eq!(
            attr(find(&tree, keys::NP_CLOSE), "data-test"),
            Some("new-now-playing-close")
        );
        assert_eq!(
            attr(find(&tree, keys::PROFILE), "data-test"),
            Some("header-profile-menu-button")
        );
        assert_eq!(
            attr(find(&tree, keys::PROFILE_IMG), "class"),
            Some("_artworkImage_5bde5a4 _profilePicture_1786ea0")
        );
        assert!(
            attr(find(&tree, keys::FIXED_NAV), "class")
                .unwrap()
                .starts_with("_fixedNavigation_")
        );
        // The Collection entry is a button, the others links.
        let mut frame = sample_frame();
        frame.sidebar.items.push(SidebarItem {
            test: "sidebar-collection-menu".into(),
            ..SidebarItem::default()
        });
        let tree = build(&frame);
        assert_eq!(find(&tree, "sidebar:sidebar-collection-menu").tag, "button");
        assert_eq!(find(&tree, "sidebar:sidebar-music").tag, "a");
        assert_eq!(
            find(&tree, "sidebar:sidebar-collection-menu")
                .parent
                .as_deref(),
            Some(keys::COLLECTION_WRAPPER),
            "TIDAL's `div._collectionWrapper_` holds the Collection entry"
        );
        assert_eq!(
            find(&tree, keys::COLLECTION_WRAPPER).parent.as_deref(),
            Some(keys::FIXED_NAV)
        );
    }

    /// The open play queue panel has its title as TIDAL's has it
    /// (`[data-test=playqueue-title]`, TotalPlayTime fork's anchor).
    #[test]
    fn the_queue_panel_title_is_an_anchor_while_it_is_open() {
        let mut frame = sample_frame();
        assert!(
            build(&frame)
                .nodes
                .iter()
                .all(|n| n.key != keys::QUEUE_TITLE)
        );
        frame.queue_title = Some(("Play queue".into(), Some([1500.0, 60.0, 120.0, 24.0])));
        let tree = build(&frame);
        let title = find(&tree, keys::QUEUE_TITLE);
        assert_eq!(attr(title, "data-test"), Some("playqueue-title"));
        assert_eq!(title.text.as_deref(), Some("Play queue"));
    }

    #[test]
    fn page_header_filter_and_row_menu_anchors() {
        let mut frame = sample_frame();
        let page = frame.page.as_mut().unwrap();
        page.data = Some([240.0, 92.0, 800.0, 180.0]);
        page.meta = Some(MetaLine {
            rect: Some([260.0, 200.0, 300.0, 20.0]),
            release_date: "2020".into(),
            ..MetaLine::default()
        });
        page.filter = Some(FilterInput {
            rect: Some([260.0, 240.0, 200.0, 32.0]),
            value: "abc".into(),
        });
        frame.lists[0].time_header_rect = Some([900.0, 280.0, 60.0, 20.0]);
        let np = frame.now_playing.as_mut().unwrap();
        np.expand_rect = Some([900.0, 10.0, 30.0, 30.0]);
        let tree = build(&frame);
        let data = find(&tree, keys::PAGE_DATA);
        assert!(attr(data, "class").unwrap().starts_with("_dataContainer_"));
        let release = find(&tree, keys::PAGE_RELEASE);
        assert_eq!(attr(release, "data-test"), Some("meta-release-date"));
        assert_eq!(release.text.as_deref(), Some("2020"));
        // TIDAL 2.47.0 holds the meta line in `div._meta_32e4194` in the
        // details box (an album's, captured).
        assert_eq!(
            find(&tree, keys::PAGE_META).parent.as_deref(),
            Some(keys::PAGE_META_BOX)
        );
        let meta = find(&tree, keys::PAGE_META_BOX);
        assert_eq!(attr(meta, "class"), Some("_meta_32e4194"));
        assert_eq!(meta.parent.as_deref(), Some(keys::PAGE_DETAIL));
        let filter = find(&tree, keys::PAGE_FILTER);
        assert_eq!(attr(filter, "data-test"), Some("playlist-filter-input"));
        assert_eq!(filter.value.as_deref(), Some("abc"));
        assert_eq!(
            find(&tree, "list:album:55:time-col").rect,
            Some([900.0, 280.0, 60.0, 20.0])
        );
        let menu = find(&tree, "row:album:55:0:menu");
        assert_eq!(attr(menu, "data-type"), Some("contextmenu-open"));
        assert_eq!(menu.tag, "button");
        // TIDAL 2.43.2's now-playing view has no `[data-test=artist-info]`
        // (audio-visualizer's now-playing slots, which mount on it, never
        // appear there), so neither has this one.
        assert!(
            !tree
                .nodes
                .iter()
                .any(|n| attr(n, "data-test") == Some("artist-info"))
        );
        // The full screen button, which radiant-lyrics hides by this name.
        let expand = find(&tree, keys::NP_EXPAND);
        assert_eq!(attr(expand, "data-test"), Some("new-now-playing-expand"));
        assert_eq!(expand.parent.as_deref(), Some(keys::NP_ACTION_BUTTONS));
        // Absent unless the UI reported them.
        let tree = sample_tree();
        assert!(tree.nodes.iter().all(|n| n.key != keys::PAGE_DATA));
    }

    /// TIDAL 2.46.0's root holds `section._fullscreen_ > section#nowPlaying.
    /// _nowPlaying_` always and the docked `section#nowPlaying.
    /// _nowPlayingContainer_` unless the view is fullscreen; the view's
    /// parts are in the docked one, or in the fullscreen one while that
    /// shows, and the docked one is `_nowPlayingHidden_` while closed.
    #[test]
    fn the_now_playing_view_moves_into_the_fullscreen_section_as_in_tidal() {
        let classes =
            |tree: &HostTree, key: &str| attr(find(tree, key), "class").unwrap().to_string();
        let mut frame = sample_frame();
        let tree = build(&frame);
        let fs = find(&tree, keys::NP_FULLSCREEN);
        assert_eq!(
            (&*fs.tag, fs.parent.as_deref()),
            ("section", Some(keys::SHELL))
        );
        assert_eq!(classes(&tree, keys::NP_FULLSCREEN), "_fullscreen_236d61b");
        assert_eq!(fs.rect, None);
        let view = find(&tree, keys::NP_FULLSCREEN_VIEW);
        assert_eq!(view.parent.as_deref(), Some(keys::NP_FULLSCREEN));
        assert_eq!(
            classes(&tree, keys::NP_FULLSCREEN_VIEW),
            "_container_ad3e54e _nowPlaying_5cd5533"
        );
        assert_eq!(attr(view, "data-test"), Some("new-now-playing"));
        let docked = find(&tree, keys::NOW_PLAYING);
        assert_eq!(
            (&*docked.tag, docked.parent.as_deref()),
            ("section", Some(keys::SHELL))
        );
        assert_eq!(attr(docked, "id"), Some("nowPlaying"));
        assert!(
            classes(&tree, keys::NOW_PLAYING)
                .starts_with("_container_ad3e54e _nowPlayingContainer_")
        );
        assert!(!classes(&tree, keys::NOW_PLAYING).contains("_nowPlayingHidden_"));
        assert_eq!(
            find(&tree, keys::NP_HEADER).parent.as_deref(),
            Some(keys::NOW_PLAYING)
        );
        // The root's children in order: the fullscreen view and the docked
        // one after the main container (which holds the title bar, as in
        // TIDAL 2.46.0), the player bar last.
        let order: Vec<&str> = tree
            .nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some(keys::SHELL))
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(
            order,
            [
                keys::CONTEXT_MENU_LINE,
                keys::MAIN_CONTAINER,
                keys::NP_FULLSCREEN,
                keys::NOW_PLAYING,
                keys::FOOTER
            ]
        );
        // Fullscreen: the docked view is out, its parts in the fullscreen one.
        frame.shell.fullscreen = true;
        let tree = build(&frame);
        assert!(tree.nodes.iter().all(|n| n.key != keys::NOW_PLAYING));
        assert_eq!(find(&tree, keys::NP_FULLSCREEN).rect, frame.shell.rect);
        assert_eq!(
            find(&tree, keys::NP_HEADER).parent.as_deref(),
            Some(keys::NP_FULLSCREEN_VIEW)
        );
        // Closed: the docked view stays, hidden and holding only TIDAL
        // 2.47.0's bare `div._background_42cea4e`, fullscreen or not.
        frame.now_playing = None;
        for fullscreen in [true, false] {
            frame.shell.fullscreen = fullscreen;
            let tree = build(&frame);
            assert!(classes(&tree, keys::NOW_PLAYING).ends_with(" _nowPlayingHidden_7e74506"));
            assert_eq!(find(&tree, keys::NOW_PLAYING).rect, None);
            let held: Vec<&HostNode> = tree
                .nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some(keys::NOW_PLAYING))
                .collect();
            assert_eq!(held.len(), 1);
            assert_eq!(held[0].key, keys::NP_BACKGROUND);
            assert_eq!(attr(held[0], "class"), Some("_background_42cea4e"));
            assert_eq!(held[0].rect, None);
            assert_eq!(find(&tree, keys::NP_FULLSCREEN).rect, None);
        }
    }

    #[test]
    fn add_to_playlist_rows_and_the_confirm_modal() {
        let mut frame = sample_frame();
        let menu = frame.context_menu.as_mut().unwrap();
        menu.items.push(MenuItem {
            label: "Mix".into(),
            playlist: Some("abc-123".into()),
            ..MenuItem::default()
        });
        frame.modal = Some(ConfirmModal {
            title: "Track already in this playlist".into(),
            body: "Add it again?".into(),
            buttons: vec![("Cancel".into(), None), ("Add anyway".into(), None)],
            ..ConfirmModal::default()
        });
        let tree = build(&frame);
        let link = find(&tree, "contextmenu:1:a");
        assert_eq!(attr(link, "data-track--playlist-uuid"), Some("abc-123"));
        assert_eq!(attr(link, "data-tracktype--playlist-uuid"), Some("string"));
        assert_eq!(attr(link, "data-test"), None);
        assert_eq!(
            find(&tree, "contextmenu:1:label").text.as_deref(),
            Some("Mix")
        );
        assert_eq!(
            find(&tree, keys::MODAL_BODY).text.as_deref(),
            Some("Add it again?")
        );
        assert_eq!(
            find(&tree, &keys::modal_button(1)).text.as_deref(),
            Some("Add anyway")
        );
    }

    /// The Feed row's counter is TIDAL 2.46.0's span after the row's words,
    /// with its classes, `data-test` and the number as its text, so a
    /// plugin reads it and a theme's `._badgeCounter_` rules reach it; the
    /// narrowed sidebar adds `_collapsed_`, and at 0 there is none.
    #[test]
    fn the_feed_rows_counter_is_tidals_span_with_the_number() {
        let feed = || SidebarItem {
            test: "sidebar-feed".into(),
            label: "Feed".into(),
            href: Some("/feed".into()),
            selected: false,
            rect: Some([16.0, 168.0, 208.0, 40.0]),
        };
        let mut frame = sample_frame();
        frame.sidebar.items.push(feed());
        let tree = build(&frame);
        assert!(
            !tree.nodes.iter().any(|n| n.key == keys::FEED_COUNTER),
            "none at 0"
        );
        frame.sidebar.feed_counter = Some(FeedCounter {
            text: "1".into(),
            rect: Some([198.0, 179.0, 18.0, 18.0]),
        });
        let tree = build(&frame);
        let counter = find(&tree, keys::FEED_COUNTER);
        assert_eq!(counter.tag, "span");
        assert_eq!(
            counter.parent.as_deref(),
            Some(keys::sidebar_item("sidebar-feed").as_str())
        );
        assert_eq!(
            attr(counter, "class"),
            Some("_marketText_1lyag_1 _paragraph10_1lyag_156 _badgeCounter_bd84d2f")
        );
        assert_eq!(attr(counter, "data-test"), Some("feed-counter"));
        assert_eq!(counter.text.as_deref(), Some("1"));
        assert_eq!(counter.rect, Some([198.0, 179.0, 18.0, 18.0]));
        // After the row's icon and words, as TIDAL's children are.
        let order: Vec<&str> = tree
            .nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some("sidebar:sidebar-feed"))
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "sidebar:sidebar-feed:icon",
                "sidebar:sidebar-feed:label",
                keys::FEED_COUNTER
            ]
        );
        // Only the Feed row has one.
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|n| n.key == keys::FEED_COUNTER)
                .count(),
            1
        );
        frame.sidebar.collapsed = true;
        let tree = build(&frame);
        assert_eq!(
            attr(find(&tree, keys::FEED_COUNTER), "class"),
            Some(
                "_marketText_1lyag_1 _paragraph10_1lyag_156 _badgeCounter_bd84d2f _collapsed_f4061d3"
            )
        );
    }

    /// TIDAL 2.46.0's narrowed sidebar keeps its navigation rows and hides
    /// their words (`_hidden_7634c40` on the title, `_visuallyHidden_
    /// ac6ece2` on Collection's arrow); expanded, they have neither.
    #[test]
    fn the_narrowed_sidebar_hides_the_rows_words_as_tidal() {
        let mut frame = sample_frame();
        frame.sidebar.items.push(SidebarItem {
            test: "sidebar-collection-menu".into(),
            label: "Collection".into(),
            href: Some("/my-collection".into()),
            selected: false,
            rect: None,
        });
        let classes = |frame: &Frame| {
            let tree = build(frame);
            (
                attr(
                    find(&tree, &keys::sidebar_item_label("sidebar-music")),
                    "class",
                )
                .map(str::to_string),
                attr(
                    find(&tree, &keys::sidebar_item_arrow("sidebar-collection-menu")),
                    "class",
                )
                .map(str::to_string),
            )
        };
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            classes(&frame),
            (
                s("_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277"),
                s("_icon_77f3f89 _icon_b8b52c1 _arrowRight_f57b400")
            )
        );
        frame.sidebar.collapsed = true;
        assert_eq!(
            classes(&frame),
            (
                s("_marketText_1lyag_1 _semibold20_1lyag_246 _title_f46b277 _hidden_7634c40"),
                s("_icon_77f3f89 _icon_b8b52c1 _arrowRight_f57b400 _visuallyHidden_ac6ece2")
            )
        );
    }

    #[test]
    fn times_format_like_tidal() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(61.9), "1:01");
        assert_eq!(format_time(3725.0), "1:02:05");
    }

    /// The player bar's anchors report TIDAL 2.47.0's boxes where the
    /// native part notes a larger cell (captured: the rail 547 by 4 in its
    /// row, shuffle and repeat 32-point squares, the transport 224 by 40).
    #[test]
    fn the_player_bars_anchors_have_tidals_boxes() {
        use PlayerPart as P;
        let mut frame = sample_frame();
        // The cells the native bar notes at 1600 by 900 (the demo's).
        let p = frame.player.as_mut().unwrap();
        for (part, rect) in [
            (P::Controls, [478.5, 812.0, 643.0, 88.0]),
            (P::Shuffle, [688.0, 824.0, 32.0, 40.0]),
            (P::Previous, [732.0, 824.0, 40.0, 40.0]),
            (P::Play, [780.0, 824.0, 40.0, 40.0]),
            (P::Next, [828.0, 824.0, 40.0, 40.0]),
            (P::Repeat, [880.0, 824.0, 32.0, 40.0]),
            (P::Progress, [526.5, 871.0, 547.0, 16.0]),
            (P::CurrentTime, [486.5, 872.0, 32.0, 14.0]),
            (P::Duration, [1089.5, 872.0, 32.0, 14.0]),
        ] {
            p.rects[part as usize] = Some(rect);
        }
        let p = frame.player.as_ref().unwrap();
        let tree = build(&frame);
        assert_eq!(
            find(&tree, keys::CONTROLS).rect,
            Some([688.0, 824.0, 224.0, 40.0])
        );
        let progress = p.rect(P::Progress).unwrap();
        for key in [
            keys::SCRUBBER_BAR,
            keys::PROGRESS_BAR,
            keys::PROGRESS_WRAPPER,
            keys::PROGRESS_RANGE,
            keys::PROGRESS_INDICATOR,
        ] {
            let [x, y, w, h] = find(&tree, key).rect.unwrap();
            assert_eq!([x, w, h], [progress[0], progress[2], 4.0], "{key}");
            assert_eq!(
                y + h / 2.0,
                progress[1] + progress[3] / 2.0,
                "{key} centred"
            );
        }
        // The pointer's layer keeps the row the native bar takes clicks in.
        assert_eq!(find(&tree, keys::PROGRESS_INTERACTION).rect, Some(progress));
        for (key, part) in [(keys::SHUFFLE, P::Shuffle), (keys::REPEAT, P::Repeat)] {
            let cell = p.rect(part).unwrap();
            let [x, y, w, h] = find(&tree, key).rect.unwrap();
            assert_eq!(w, h, "{key} square");
            assert_eq!([x, w], [cell[0], cell[2]]);
            assert_eq!(y + h / 2.0, cell[1] + cell[3] / 2.0, "{key} centred");
        }
        let controls = find(&tree, keys::CONTROLS).rect.unwrap();
        let buttons = [keys::SHUFFLE, keys::CENTER_CONTROLS, keys::REPEAT]
            .map(|k| find(&tree, k).rect.unwrap())
            .into_iter()
            .reduce(union)
            .unwrap();
        assert_eq!(controls, buttons, "the transport is its buttons' box");
        let section = find(&tree, keys::CENTER_SECTION).rect.unwrap();
        assert_eq!(
            section,
            union(controls, find(&tree, keys::PROGRESS).rect.unwrap())
        );
    }

    /// Whether `node` is the child a fixture names: `tag`, `tag.name` (a
    /// module `_name_<hash>` or the plain class), `tag[test]` or `tag#id`.
    fn is_named(node: &HostNode, spec: &str) -> bool {
        let at = spec.find(['.', '[', '#']).unwrap_or(spec.len());
        let (tag, name) = spec.split_at(at);
        if node.tag != tag {
            return false;
        }
        let classes = attr(node, "class").unwrap_or("");
        match name.chars().next() {
            None => true,
            Some('.') => classes.split(' ').any(|c| {
                c == &name[1..]
                    || c.strip_prefix('_')
                        .and_then(|c| c.strip_prefix(&name[1..]))
                        .is_some_and(|hash| hash.starts_with('_'))
            }),
            Some('[') => attr(node, "data-test") == Some(name.trim_matches(['[', ']'])),
            _ => attr(node, "id") == Some(&name[1..]),
        }
    }

    /// The settings page as the fixture's scene has it: TIDAL's three tabs,
    /// an audio quality choice, the Playback section's switch and
    /// dropdown, and the player background's picker.
    fn fixture_settings() -> Page {
        let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
        let words = |w: &str, rect: Option<Rect>| Some((w.to_string(), rect));
        let tab = |name: &'static str, x: f32, active: bool| SettingsTab {
            name,
            words: name.into(),
            rect: r(x, 173.0, 49.0, 35.0),
            words_rect: r(x, 173.0, 49.0, 20.0),
            active,
        };
        let row =
            |y: f32, test: Option<&'static str>, controls: Vec<SettingsControl>| SettingsRow {
                rect: r(513.0, y, 814.0, 74.0),
                title: words("Title", r(530.0, y + 16.0, 200.0, 20.0)),
                description: words("Description", r(530.0, y + 40.0, 200.0, 18.0)),
                test,
                controls,
            };
        let control = |kind, rect, glyph, label: Option<&str>| SettingsControl {
            kind,
            rect,
            glyph,
            words: label.map(|l| (l.to_string(), r(1171.0, 1287.0, 34.0, 22.0))),
        };
        let section = |heading: &str, y: f32, rows: Vec<SettingsRow>| SettingsSection {
            heading: words(heading, r(529.0, y, 798.0, 24.0)),
            card: r(513.0, y + 40.0, 816.0, 76.0 * rows.len() as f32),
            carded: true,
            scroll_target: false,
            rows,
        };
        let mut playback = section(
            "Playback",
            568.0,
            vec![
                row(
                    609.0,
                    Some("switch-volume-normalization"),
                    vec![control(
                        SettingsControlKind::Switch(false),
                        r(1270.0, 633.0, 42.0, 26.0),
                        None,
                        None,
                    )],
                ),
                row(
                    683.0,
                    Some("select-sound-output"),
                    vec![control(
                        SettingsControlKind::Select,
                        r(1033.0, 704.0, 279.0, 32.0),
                        r(1288.0, 713.0, 14.0, 14.0),
                        None,
                    )],
                ),
            ],
        );
        playback.scroll_target = true;
        Page {
            rect: r(240.0, 86.0, 1360.0, 726.0),
            page_id: Some("settings".into()),
            settings: Some(SettingsPage {
                column: r(485.0, 86.0, 870.0, 2390.0),
                title: words("Settings", r(513.0, 114.0, 104.0, 34.0)),
                tab_row: r(513.0, 172.0, 814.0, 36.0),
                search: None,
                tabs: vec![
                    tab("general", 513.0, true),
                    tab("account", 586.0, false),
                    tab("about", 663.0, false),
                ],
                panel: "general",
                profile_name: None,
                sections: vec![
                    section(
                        "Audio quality",
                        256.0,
                        vec![row(
                            297.0,
                            Some("audio-quality-low"),
                            vec![control(
                                SettingsControlKind::Radio(true, "Low"),
                                r(534.0, 324.0, 20.0, 20.0),
                                None,
                                None,
                            )],
                        )],
                    ),
                    playback,
                    section(
                        "Display",
                        1174.0,
                        vec![row(
                            1215.0,
                            Some("appearance-settings"),
                            vec![
                                control(
                                    SettingsControlKind::Option(false, "color"),
                                    r(1152.0, 1231.0, 72.0, 78.0),
                                    r(1152.0, 1231.0, 72.0, 48.0),
                                    Some("Color"),
                                ),
                                control(
                                    SettingsControlKind::Option(true, "blur"),
                                    r(1240.0, 1231.0, 72.0, 78.0),
                                    r(1240.0, 1231.0, 72.0, 48.0),
                                    Some("Blur"),
                                ),
                            ],
                        )],
                    ),
                ],
                open_row: false,
            }),
            ..Page::default()
        }
    }

    /// An album's or a playlist's page with its header, as the fixture's
    /// scenes have it.
    fn fixture_page(page_id: &str) -> Page {
        let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
        Page {
            rect: r(240.0, 86.0, 1360.0, 726.0),
            page_id: Some(page_id.into()),
            title: Some("Title".into()),
            title_rect: r(560.0, 158.0, 161.0, 40.0),
            data: r(288.0, 110.0, 1264.0, 240.0),
            detail: r(560.0, 158.0, 161.0, 144.0),
            hero: r(288.0, 110.0, 240.0, 240.0),
            meta: Some(MetaLine {
                rect: r(560.0, 280.0, 161.0, 22.0),
                release_date: "2022".into(),
                ..MetaLine::default()
            }),
            // An album's byline picture (a playlist shows none).
            byline_picture: (page_id == "album").then_some(([560.0, 206.0, 22.0, 22.0], None)),
            byline_names: vec![("Artist".into(), r(590.0, 208.0, 18.0, 18.0), true)],
            // An album's count and length, the meta box's first line.
            meta_counts: vec![MetaCount {
                rect: r(560.0, 252.0, 161.0, 16.0),
                count: ("20 TRACKS".into(), r(560.0, 252.0, 63.0, 16.0)),
                time: Some(("(1:16:10)".into(), r(631.0, 252.0, 46.0, 16.0))),
            }],
            play: Some(HeaderButton {
                rect: r(288.0, 398.0, 160.0, 48.0),
                label: "Play".into(),
            }),
            shuffle: Some(HeaderButton {
                rect: r(464.0, 398.0, 160.0, 48.0),
                label: "Shuffle".into(),
            }),
            ..Page::default()
        }
    }

    /// The trees the fixture's scenes are of.
    fn fixture_scene(scene: &str) -> HostTree {
        let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
        let mut frame = sample_frame();
        if let Some(np) = frame.now_playing.as_mut() {
            np.video = true;
        }
        let header = fixture_page;
        match scene {
            "player" | "docked" => {}
            "songs" => {
                let row = &mut frame.lists[0].rows[0];
                row.image_rect = r(330.0, 607.0, 42.0, 42.0);
                row.added = Some("Date".into());
            }
            "tracks" | "tracks-by-uri" => {
                frame.lists.truncate(1);
                let list = &mut frame.lists[0];
                // The app's two names for the page's list.
                list.id = if scene == "tracks" {
                    "collection"
                } else {
                    "tracks"
                }
                .into();
                list.header_rect = r(288.0, 336.0, 1264.0, 36.0);
                list.rows.truncate(2);
                frame.page = Some(Page {
                    rect: r(240.0, 86.0, 1360.0, 726.0),
                    page_id: Some("mycollection_tracks".into()),
                    title: Some("Tracks".into()),
                    title_rect: r(288.0, 110.0, 82.0, 32.0),
                    list_panel: r(288.0, 336.0, 1264.0, 476.0),
                    filter: Some(FilterInput {
                        rect: r(288.0, 254.0, 1264.0, 42.0),
                        ..FilterInput::default()
                    }),
                    play: Some(HeaderButton {
                        rect: r(288.0, 174.0, 160.0, 48.0),
                        label: "Play".into(),
                    }),
                    shuffle: Some(HeaderButton {
                        rect: r(464.0, 174.0, 160.0, 48.0),
                        label: "Shuffle".into(),
                    }),
                    ..Page::default()
                });
            }
            "sidebar" => {
                frame.sidebar.heading = r(18.0, 312.0, 160.0, 22.0);
                frame.sidebar.heading_buttons =
                    [r(184.0, 315.0, 16.0, 16.0), r(212.0, 315.0, 16.0, 16.0)];
            }
            "closed" => frame.now_playing = None,
            "settings" => {
                frame.lists.clear();
                frame.page = Some(fixture_settings());
            }
            "album" | "playlist" => frame.page = Some(header(scene)),
            "shelf" => {
                frame.lists.clear();
                let card = |artist: bool, kind: CardKind, x: f32| GridCard {
                    rect: r(x, 384.0, 192.0, 222.0),
                    artist,
                    cover: r(x, 384.0, 192.0, 192.0),
                    shelf: Some(0),
                    item: Some(CardItem {
                        kind,
                        id: "1".into(),
                        ..CardItem::default()
                    }),
                    play: r(x + 78.0, 462.0, 36.0, 36.0),
                    ..GridCard::default()
                };
                frame.page = Some(Page {
                    rect: r(240.0, 86.0, 1360.0, 726.0),
                    feed: true,
                    shelves: vec![r(298.0, 384.0, 1244.0, 222.0)],
                    shelf_headers: vec![Some(ShelfHeader {
                        rect: r(304.0, 342.0, 1232.0, 26.0),
                        title: "Your favorite artists".into(),
                        title_rect: r(304.0, 342.0, 168.0, 26.0),
                        previous: Some((r(1411.0, 343.0, 24.0, 24.0), false)),
                        next: Some((r(1445.0, 343.0, 24.0, 24.0), true)),
                        view_all: Some(("View all".into(), r(1479.0, 343.0, 57.0, 25.0))),
                        page_module: None,
                    })],
                    cards: vec![
                        card(true, CardKind::Artist, 304.0),
                        card(false, CardKind::Playlist, 512.0),
                    ],
                    ..Page::default()
                })
            }
            "collection" => {
                frame.lists.clear();
                frame.page = Some(Page {
                    rect: r(240.0, 86.0, 1360.0, 726.0),
                    page_id: Some("mycollection_albums".into()),
                    grid: r(288.0, 252.0, 1264.0, 346.0),
                    cards: vec![GridCard {
                        rect: r(288.0, 252.0, 240.0, 314.0),
                        cover: r(288.0, 252.0, 240.0, 240.0),
                        item: Some(CardItem {
                            kind: CardKind::Album,
                            id: "1".into(),
                            ..CardItem::default()
                        }),
                        play: r(304.0, 436.0, 40.0, 40.0),
                        words: Some(CardWords {
                            title: "Album".into(),
                            title_rect: r(288.0, 506.0, 188.0, 20.0),
                            ..CardWords::default()
                        }),
                        explicit: r(484.0, 508.0, 16.0, 16.0),
                        ..GridCard::default()
                    }],
                    ..Page::default()
                })
            }
            "queue" => {
                frame.queue_panel = Some((r(1258.0, 60.0, 334.0, 732.0), false));
                frame.queue_title = Some(("Play queue".into(), r(1275.0, 114.0, 204.0, 26.0)));
                frame.queue_header_buttons =
                    [r(1487.0, 107.0, 40.0, 40.0), r(1535.0, 107.0, 40.0, 40.0)];
                frame.queue_rows = vec![
                    QueueRow {
                        id: "history:0".into(),
                        priority: "priority_history",
                        rect: r(1275.0, 193.0, 300.0, 44.0),
                        heading: Some(QueueHeading {
                            sticky: true,
                            rect: r(1275.0, 163.0, 300.0, 22.0),
                            words: r(1275.0, 163.0, 46.0, 22.0),
                            label: "History".into(),
                            ..QueueHeading::default()
                        }),
                        ..QueueRow::default()
                    },
                    QueueRow {
                        id: "current".into(),
                        priority: "priority_none",
                        now_playing: true,
                        rect: r(1275.0, 529.0, 300.0, 44.0),
                        heading: Some(QueueHeading {
                            rect: r(1275.0, 491.0, 300.0, 22.0),
                            words: r(1275.0, 491.0, 100.0, 22.0),
                            prefix: r(1275.0, 491.0, 82.0, 22.0),
                            label: "Playing from".into(),
                            link: Some(("Album".into(), r(1360.0, 493.0, 16.0, 18.0))),
                            clear: r(1542.0, 491.0, 33.0, 22.0),
                            ..QueueHeading::default()
                        }),
                        ..QueueRow::default()
                    },
                ];
            }
            "artist" => {
                frame.lists.truncate(1);
                frame.lists[0].id = "artist:a1".into();
                frame.page = Some(Page {
                    rect: r(240.0, 86.0, 1360.0, 726.0),
                    page_id: Some("artist".into()),
                    artist_header: r(240.0, 30.0, 1360.0, 541.0),
                    artist_name: r(304.0, 405.0, 109.0, 40.0),
                    artist_meta: Some(ArtistMeta {
                        fans: Some(("1M fans".into(), r(304.0, 449.0, 63.0, 22.0))),
                        ..ArtistMeta::default()
                    }),
                    play: Some(HeaderButton {
                        rect: r(304.0, 503.0, 48.0, 48.0),
                        label: "Play".into(),
                    }),
                    section_heading: Some(SectionHeading {
                        rect: r(304.0, 667.0, 1232.0, 26.0),
                        title: "Top Tracks".into(),
                        title_rect: r(304.0, 667.0, 87.0, 26.0),
                        view_all: None,
                    }),
                    shelves: vec![r(298.0, 1017.0, 1244.0, 266.0); 2],
                    ..Page::default()
                })
            }
            "explore" => {
                frame.lists.clear();
                frame.page = Some(Page {
                    rect: r(240.0, 86.0, 1360.0, 726.0),
                    page_links: vec![
                        (
                            r(288.0, 1094.0, 293.0, 48.0),
                            r(336.0, 1108.0, 229.0, 20.0),
                            "New".into()
                        );
                        2
                    ],
                    cloud_rows: vec![r(288.0, 618.0, 1264.0, 48.0)],
                    cloud_pills: vec![
                        (0, r(288.0, 618.0, 106.0, 48.0)),
                        (0, r(414.0, 618.0, 72.0, 48.0)),
                    ],
                    ..Page::default()
                })
            }
            other => panic!("no scene {other}"),
        }
        build(&frame)
    }

    /// An album's header boxes are TIDAL 2.47.0's (1600 by 900): the header
    /// box as tall as the art and from it to the page's edge, the details
    /// box round the title and the meta line, as wide as the title, the
    /// container round them and the controls under TIDAL's top padding.
    #[test]
    fn the_album_headers_anchors_have_tidals_boxes() {
        let mut frame = sample_frame();
        let mut page = fixture_page("album");
        page.data = Some([560.0, 158.0, 992.0, 144.0]);
        page.detail = None;
        page.meta.as_mut().unwrap().rect = Some([560.0, 280.0, 992.0, 22.0]);
        frame.page = Some(page);
        let tree = build(&frame);
        let rect = |key: &str| find(&tree, key).rect.unwrap();
        assert_eq!(rect(keys::PAGE_DATA), [288.0, 110.0, 1264.0, 240.0]);
        assert_eq!(rect(keys::PAGE_DETAIL), [560.0, 158.0, 161.0, 144.0]);
        assert_eq!(rect(keys::PAGE_HEADER_BOX), [288.0, 86.0, 1264.0, 360.0]);
        let art = find(&tree, keys::HERO_COVER_ART);
        assert_eq!(
            attr(art, "class"),
            Some("tidal-ui__geometry css-szds1q _coverArt_79d862c")
        );
    }

    /// The page box carries TIDAL 2.47.0's own marks: an album's
    /// `data-type=page`, a playlist's `data-test=playlist-page`, home's
    /// `data-test=home-page-feed`.
    #[test]
    fn the_page_box_is_marked_as_tidals() {
        let page = |id: &str| {
            let mut f = sample_frame();
            f.page = Some(Page {
                page_id: Some(id.into()),
                feed: id == "home",
                ..Page::default()
            });
            let tree = build(&f);
            let node = tree.nodes.iter().find(|n| n.key == keys::PAGE).cloned();
            node.expect("a page box")
        };
        assert_eq!(attr(&page("album"), "data-type"), Some("page"));
        assert_eq!(attr(&page("explore"), "data-type"), Some("page"));
        assert_eq!(attr(&page("playlist"), "data-test"), Some("playlist-page"));
        assert_eq!(attr(&page("home"), "data-test"), Some("home-page-feed"));
        assert_eq!(attr(&page("artist"), "data-type"), None);
    }

    /// TIDAL keeps the page and the sidebar mounted under the open
    /// now-playing view: the last frame's page, rows and sidebar rows stand
    /// in, with no boxes; a page drawn this frame, or another page, does not.
    #[test]
    fn the_page_stays_under_the_now_playing_view_without_boxes() {
        let drawn = {
            let mut f = sample_frame();
            f.page = Some(fixture_page("album"));
            f
        };
        assert!(drawn.now_playing.is_some() && !drawn.sidebar.items.is_empty());
        // The view open: nothing of the page or the sidebar's rows drawn.
        let covered = || {
            let mut f = drawn.clone();
            f.page = Some(Page {
                page_id: Some("album".into()),
                ..Page::default()
            });
            f.lists.clear();
            f.sidebar.items.clear();
            f
        };
        let mut frame = covered();
        keep_under_now_playing(&mut frame, Some(&drawn));
        assert!(frame.under_now_playing);
        let tree = build(&frame);
        let full = build(&drawn);
        let row = keys::row("album:55", 0);
        let item = keys::sidebar_item("sidebar-music");
        for key in [keys::PAGE, row.as_str(), item.as_str()] {
            let node = tree.nodes.iter().find(|n| n.key == key);
            assert!(node.is_some(), "{key} kept");
            assert_eq!(node.and_then(|n| n.rect), None, "{key} has no box");
        }
        assert!(tree.nodes.len() + 2 >= full.nodes.len());
        // The aside keeps its own box.
        let aside = |t: &HostTree| t.nodes.iter().find(|n| n.key == keys::SIDEBAR_NAV)?.rect;
        assert_eq!(aside(&tree), aside(&full));
        // Every node under the page has no box.
        let page_nodes = tree.nodes.iter().skip_while(|n| n.key != keys::PAGE);
        for n in page_nodes.take_while(|n| n.key != keys::THEME_ROLES) {
            assert_eq!(n.rect, None, "{}", n.key);
        }
        // Another page, or the page drawn: nothing carried.
        let mut other = covered();
        other.path = "/playlist/1".into();
        keep_under_now_playing(&mut other, Some(&drawn));
        assert!(!other.under_now_playing && other.lists.is_empty());
        let mut shown = drawn.clone();
        keep_under_now_playing(&mut shown, Some(&drawn));
        assert!(!shown.under_now_playing);
        assert_eq!(build(&shown), full);
    }

    /// The Tracks page's list is TIDAL's media table under either name the
    /// app gives it (songs given one by one are `tracks`): the labelled
    /// box in the panel, round the heading and the rows.
    #[test]
    fn the_tracks_pages_list_is_the_media_table_under_both_names() {
        let table = |scene: &str, key: &str| {
            let tree = fixture_scene(scene);
            let list = tree.nodes.iter().find(|n| n.key == key).expect(key);
            (
                attr(list, "role").map(str::to_string),
                attr(list, "class").map(str::to_string),
                list.rect,
            )
        };
        let by_uri = table("tracks-by-uri", "list:tracks");
        assert_eq!(by_uri.0.as_deref(), Some("table"));
        assert_eq!(by_uri.1, None, "no table module class");
        assert_eq!(by_uri, table("tracks", "list:collection"));
    }

    /// The anchor tree has TIDAL 2.47.0's children, in TIDAL's order, where
    /// it mirrors TIDAL's tree (`fixtures/tidal-2.47.0-tree.txt`, taken
    /// from TIDAL's own DOM): a change that drifts from it fails here.
    #[test]
    fn the_tree_has_tidals_children_in_tidals_order() {
        let fixture = include_str!("fixtures/tidal-2.47.0-tree.txt");
        let lines = fixture
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'));
        let extra: Vec<&str> = lines
            .clone()
            .filter_map(|l| l.strip_prefix("extra "))
            .flat_map(str::split_whitespace)
            .collect();
        let mut trees = std::collections::HashMap::new();
        let mut checked = 0;
        for line in lines.filter(|l| !l.starts_with("extra ")) {
            let (head, children) = line.split_once(" = ").expect(line);
            let (scene, key) = head.split_once(' ').expect(line);
            let tree = trees.entry(scene).or_insert_with(|| fixture_scene(scene));
            assert!(tree.nodes.iter().any(|n| n.key == key), "{scene}: no {key}");
            let tidal: Vec<&str> = children
                .split_whitespace()
                .filter(|c| !c.starts_with('-'))
                .map(|c| c.trim_start_matches('+'))
                .collect();
            let ours: Vec<&HostNode> = tree
                .nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some(key))
                .filter(|n| !extra.iter().any(|e| is_named(n, e)))
                .collect();
            let shown = |nodes: &[&HostNode]| {
                nodes
                    .iter()
                    .map(|n| format!("{} {:?}", n.tag, attr(n, "class")))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                ours.len(),
                tidal.len(),
                "{scene} {key}: TIDAL {tidal:?}, ours {:?}",
                shown(&ours)
            );
            for (node, spec) in ours.iter().zip(&tidal) {
                assert!(
                    is_named(node, spec),
                    "{scene} {key}: {spec} expected, ours {:?}",
                    shown(&ours)
                );
            }
            checked += 1;
        }
        assert!(checked >= 30, "{checked} lines checked");
    }

    /// Explore's icon links are named by their titles as TIDAL 2.47.0's
    /// (captured: `a[data-test="page-link-New"]`, `page-link-Clean
    /// Content`), their words in the link's `span._text_`.
    #[test]
    fn explores_icon_links_are_named_by_their_titles() {
        let mut frame = sample_frame();
        frame.page = Some(Page {
            page_id: Some("explore".into()),
            page_links: vec![
                (Some([288.0, 1094.0, 293.0, 48.0]), None, "New".into()),
                (
                    Some([591.0, 1152.0, 293.0, 48.0]),
                    Some([639.0, 1166.0, 229.0, 20.0]),
                    "Clean Content".into(),
                ),
            ],
            ..Page::default()
        });
        let tree = build(&frame);
        assert_eq!(
            attr(find(&tree, &keys::page_link(0)), "data-test"),
            Some("page-link-New")
        );
        assert_eq!(
            attr(find(&tree, &keys::page_link(1)), "data-test"),
            Some("page-link-Clean Content")
        );
        assert_eq!(
            find(&tree, &keys::page_link_text(1)).text.as_deref(),
            Some("Clean Content")
        );
    }

    /// On Explore (TIDAL 2.47.0, captured) a shelf's header is the page's
    /// `div._headers_44301eb` before its module, the Featured row's module
    /// `div.FEATURED_PROMOTIONS[data-test=occluded-module]` round the row
    /// alone, and the page's children run in the order shown; the app's
    /// Previous and Next sit in the header's `div._arrowsContainer_`.
    #[test]
    fn explores_shelves_are_headed_as_tidals_modules() {
        let mut frame = sample_frame();
        frame.lists.clear();
        frame.page = Some(Page {
            page_id: Some("explore".into()),
            title: Some("Explore".into()),
            title_rect: Some([288.0, 80.0, 97.0, 32.0]),
            shelves: vec![Some([288.0, 178.0, 1264.0, 254.0])],
            shelf_headers: vec![Some(ShelfHeader {
                rect: Some([288.0, 136.0, 1264.0, 26.0]),
                title: "Featured".into(),
                title_rect: Some([288.0, 136.0, 80.0, 26.0]),
                previous: Some((Some([1494.0, 137.0, 24.0, 24.0]), false)),
                next: Some((Some([1528.0, 137.0, 24.0, 24.0]), true)),
                ..ShelfHeader::default()
            })],
            shelf_modules: vec![String::new()],
            promos: vec![PromoCard {
                shelf: Some(0),
                rect: Some([288.0, 178.0, 300.0, 254.0]),
                ..PromoCard::default()
            }],
            ..Page::default()
        });
        let tree = build(&frame);
        let children: Vec<&str> = tree
            .nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some(keys::PAGE))
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(
            children,
            [keys::PAGE_TITLE_BOX, "shelf-header:0", "shelf-wrap:0"]
        );
        let header = find(&tree, &keys::shelf_header(0));
        assert_eq!(
            attr(header, "class"),
            Some("_defaultStyles_a1b9da9 _headers_44301eb")
        );
        let title = find(&tree, &keys::shelf_title(0));
        assert_eq!(title.text.as_deref(), Some("Featured"));
        // The title is a block from the row's start to the arrows.
        assert_eq!(title.rect, Some([288.0, 136.0, 1206.0, 26.0]));
        let wrap = find(&tree, "shelf-wrap:0");
        assert_eq!(attr(wrap, "data-test"), Some("occluded-module"));
        assert!(attr(wrap, "class").is_some_and(|c| c.contains("FEATURED_PROMOTIONS")));
        assert_eq!(
            find(&tree, &keys::shelf(0)).parent.as_deref(),
            Some("shelf-wrap:0")
        );
        for key in [keys::shelf_previous(0), keys::shelf_next(0)] {
            assert_eq!(
                find(&tree, &key).parent.as_deref(),
                Some(keys::shelf_buttons(0).as_str())
            );
        }
        assert_eq!(
            attr(find(&tree, &keys::shelf_previous(0)), "disabled"),
            Some("")
        );
        assert!(
            attr(find(&tree, &keys::shelf_buttons(0)), "class")
                .is_some_and(|c| c.contains("_arrowsContainer_6d3c121"))
        );
    }

    /// An album's credits page has the album's header (TIDAL 2.47.0,
    /// captured): `div.content-header._creditsPage_69809ea`, the page's
    /// child, round `div._headerContainer_e0cf17f > div._dataContainer_
    /// 66f4f40` and the title `h2._titleText_7494646`, with the pinned
    /// header after the header box. It had a page's plain `h1`.
    #[test]
    fn the_credits_page_has_the_albums_header() {
        let mut frame = sample_frame();
        frame.lists.clear();
        let mut page = fixture_page("album");
        page.page_id = Some("album_credits".into());
        frame.page = Some(page);
        let tree = build(&frame);
        let header = find(&tree, keys::PAGE_CONTENT_HEADER);
        assert_eq!(header.parent.as_deref(), Some(keys::PAGE));
        assert_eq!(
            attr(header, "class"),
            Some("content-header _creditsPage_69809ea")
        );
        assert!(!tree.nodes.iter().any(|n| n.key == keys::PAGE_HEADER_MODULE));
        let boxed = find(&tree, keys::PAGE_HEADER_BOX);
        assert_eq!(boxed.parent.as_deref(), Some(keys::PAGE_CONTENT_HEADER));
        assert_eq!(attr(boxed, "class"), Some("_headerContainer_e0cf17f"));
        assert_eq!(
            attr(find(&tree, keys::PAGE_DATA), "class"),
            Some("_dataContainer_66f4f40")
        );
        let title = find(&tree, keys::PAGE_TITLE);
        assert_eq!(title.tag, "h2");
        assert!(attr(title, "class").is_some_and(|c| c.contains("_titleText_7494646")));
        assert_eq!(
            find(&tree, keys::PAGE_SMALL_HEADER).parent.as_deref(),
            Some(keys::PAGE_CONTENT_HEADER)
        );
    }

    /// Only an album's meta line is its release date: a playlist's holds
    /// its items as TIDAL 2.47.0's (captured: `div[data-test=meta-row-item]
    /// ._item_136d9af > span._metaItem_1dfecf9` "569 tracks"), a mix's is
    /// no `meta-release-date` either. Both carried that `data-test`, so a
    /// plugin reading the release date got the track count.
    #[test]
    fn only_an_albums_meta_line_is_its_release_date() {
        let words = |page_id: &str| {
            let mut frame = sample_frame();
            frame.lists.clear();
            let mut page = fixture_page(if page_id == "album" {
                "album"
            } else {
                "playlist"
            });
            page.page_id = Some(page_id.into());
            page.meta = Some(MetaLine {
                rect: Some([560.0, 270.0, 400.0, 16.0]),
                words: Some([560.0, 270.0, 136.0, 16.0]),
                release_date: "30 TRACKS (2:27:15)".into(),
                badge: None,
            });
            frame.page = Some(page);
            let tree = build(&frame);
            let node = find(&tree, keys::PAGE_RELEASE).clone();
            (tree, node)
        };
        let (_, album) = words("album");
        assert_eq!(attr(&album, "data-test"), Some("meta-release-date"));
        let (tree, playlist) = words("playlist");
        assert_eq!(attr(&playlist, "data-test"), None);
        assert!(attr(&playlist, "class").is_some_and(|c| c.contains("_metaItem_1dfecf9")));
        let item = find(&tree, playlist.parent.as_deref().unwrap());
        assert_eq!(attr(item, "data-test"), Some("meta-row-item"));
        assert_eq!(item.parent.as_deref(), Some(keys::PAGE_META));
        let (_, mix) = words("mix");
        assert_eq!(attr(&mix, "data-test"), None);
    }

    /// A playlist's creator is TIDAL 2.47.0's (captured): `div._creator
    /// WithCollaborators_b27ade1 > span._byline_7fe4e61 > span[data-test=
    /// playlist-creator-text]._creatorText_4b3d852 > a._link_6a45a19`, in
    /// the details box between the title and the meta box. It had no
    /// element (TIDAL's own playlists' "TIDAL", with no link, is the
    /// span's words).
    #[test]
    fn a_playlists_creator_is_tidals_byline() {
        let tree = |names: Vec<(String, Option<Rect>, bool)>| {
            let mut frame = sample_frame();
            frame.lists.clear();
            let mut page = fixture_page("playlist");
            page.byline_names = names;
            page.meta = Some(MetaLine {
                rect: Some([560.0, 270.0, 400.0, 16.0]),
                words: Some([560.0, 270.0, 136.0, 16.0]),
                release_date: "30 TRACKS".into(),
                badge: None,
            });
            frame.page = Some(page);
            build(&frame)
        };
        let own = tree(vec![(
            "Cloud Guy".into(),
            Some([560.0, 222.0, 65.0, 20.0]),
            true,
        )]);
        let byline = find(&own, keys::PAGE_BYLINE);
        assert_eq!(byline.parent.as_deref(), Some(keys::PAGE_DETAIL));
        assert_eq!(
            attr(byline, "class"),
            Some("_creatorWithCollaborators_b27ade1")
        );
        let creator = find(&own, "page-byline:creator");
        assert_eq!(attr(creator, "data-test"), Some("playlist-creator-text"));
        let link = find(&own, "page-byline:creator:0");
        assert_eq!(
            (link.tag.as_ref(), link.text.as_deref()),
            ("a", Some("Cloud Guy"))
        );
        assert_eq!(link.rect, Some([560.0, 222.0, 65.0, 20.0]));
        let detail: Vec<&str> = own
            .nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some(keys::PAGE_DETAIL))
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(
            detail,
            [keys::PAGE_TITLE, keys::PAGE_BYLINE, keys::PAGE_META_BOX]
        );
        let tidal = tree(vec![(
            "TIDAL".into(),
            Some([560.0, 222.0, 40.0, 20.0]),
            false,
        )]);
        assert_eq!(
            find(&tidal, "page-byline:creator").text.as_deref(),
            Some("TIDAL")
        );
    }

    #[test]
    fn stack_level_assigns_foreground_levels_to_popovers_submenus_and_fullscreen() {
        assert_eq!(stack_level(keys::SEARCH_POPOVER), Some(5));
        assert_eq!(stack_level(keys::COLLECTION_SUBMENU), Some(5));
        assert_eq!(stack_level(keys::NP_FULLSCREEN), Some(3));
        assert_eq!(stack_level(keys::NP_FULLSCREEN_VIEW), Some(3));
    }

    #[test]
    fn tidal_247_anchor_parity_attributes_class_order_and_nesting() {
        let mut frame = sample_frame();
        frame.lists.push(TrackList {
            id: "mix:1".into(),
            rect: Some([288.0, 400.0, 1000.0, 200.0]),
            header_rect: Some([288.0, 364.0, 1000.0, 36.0]),
            rows: vec![TrackRow {
                index: 0,
                track_id: "t1".into(),
                title: "Song".into(),
                rect: Some([288.0, 400.0, 1000.0, 56.0]),
                ..TrackRow::default()
            }],
            ..TrackList::default()
        });
        let tree = build(&frame);
        assert_eq!(
            attr(find(&tree, keys::THEME_MENU), "data-test"),
            Some("contextmenu")
        );
        assert_eq!(
            attr(find(&tree, keys::THEME_MENU_HOVER_ROW), "data-type"),
            Some("contextmenu-item")
        );
        assert_eq!(
            attr(find(&tree, keys::THEME_SUBMENU_ROW), "data-type"),
            Some("contextmenu-item__submenu")
        );
        let artist_cls = attr(find(&tree, keys::ARTIST), "class").unwrap_or("");
        assert!(
            artist_cls.starts_with("_marketText_1lyag_1 "),
            "footer-artist-name classes should start with _marketText_1lyag_1: {artist_cls}"
        );
        let row_cls = attr(find(&tree, &keys::row("album:55", 0)), "class").unwrap_or("");
        assert!(
            !row_cls.contains("_rowContainer_ebb4cfc"),
            "tracklist-row must not carry stale _rowContainer_ebb4cfc: {row_cls}"
        );
        let fav_cls = attr(find(&tree, keys::FAVORITE), "class").unwrap_or("");
        assert!(
            fav_cls.contains("_favoriteButton_27f1fac")
                && !fav_cls.contains("_favoriteButton_499c518"),
            "footer-favorite-button must carry 2.47 _favoriteButton_27f1fac only: {fav_cls}"
        );
        let mix_table = find(&tree, &keys::list("mix:1"));
        assert_eq!(attr(mix_table, "data-test"), Some("media-table"));
        assert_eq!(attr(mix_table, "role"), None);
        let mix_rows = find(&tree, &format!("{}:rows", keys::list("mix:1")));
        assert_eq!(
            mix_rows.parent.as_deref(),
            Some(keys::list("mix:1").as_str())
        );
        assert_eq!(attr(mix_rows, "role"), Some("table"));
        assert_eq!(attr(mix_rows, "aria-label"), Some("Tracklist"));
    }

    #[test]
    fn patch_player_position_matches_full_tree_build_exactly() {
        let mut frame = sample_frame();
        if let Some(p) = frame.player.as_mut() {
            p.position = 12.0;
            p.duration = 240.0;
        }
        let mut patched = build(&frame);
        if let Some(p) = frame.player.as_mut() {
            p.position = 87.0;
        }
        let expected = build(&frame);
        assert!(patch_player_position(
            &mut patched,
            frame.player.as_ref().unwrap()
        ));
        assert_eq!(patched, expected);
    }

    #[test]
    fn playing_quality_classes_follow_max_lossless_and_lossy() {
        let tree_for = |quality: &str| {
            let mut frame = sample_frame();
            frame.player.as_mut().unwrap().quality = Some(quality.into());
            frame.sidebar.rows = vec![(Some([8.0, 200.0, 224.0, 52.0]), false)];
            frame.sidebar.playing = Some(0);
            frame.queue_panel = Some((Some([900.0, 60.0, 320.0, 600.0]), false));
            frame.queue_rows = vec![QueueRow {
                id: "0".into(),
                track_id: "1234".into(),
                title: "Song One".into(),
                artists: vec![],
                cover_url: None,
                priority: "priority_now",
                now_playing: true,
                removable: false,
                rect: Some([912.0, 120.0, 296.0, 56.0]),
                cover_rect: Some([916.0, 126.0, 44.0, 44.0]),
                title_rect: Some([972.0, 130.0, 180.0, 20.0]),
                title_words: None,
                artist_rect: None,
                artist_links: vec![],
                action_rect: None,
                heading: None,
            }];
            build(&frame)
        };
        let classes =
            |tree: &HostTree, key: &str| attr(find(tree, key), "class").unwrap_or("").to_string();
        let q_title = format!("{}:title", keys::queue_item("0"));
        let q_icon = format!("{}:playing-icon-svg", keys::queue_item("0"));

        let max = tree_for("HI_RES_LOSSLESS");
        assert!(classes(&max, &keys::lib_row_title(0)).contains("_qualityMax_749cef8"));
        assert!(!classes(&max, &keys::lib_row_title(0)).contains("_qualityHigh_39ef787"));
        assert!(
            classes(&max, &keys::row_cell("album:55", 0, "title-text"))
                .contains("_textMax_002bfe5")
        );
        assert!(
            classes(&max, &keys::row_cell("album:55", 0, "playing-indicator"))
                .contains("_qualityMax_749cef8")
        );
        assert!(classes(&max, keys::QUEUE_ROLE_PLAYING).contains("_textMax_26ee91a"));
        assert!(classes(&max, &q_title).contains("_textMax_26ee91a"));
        assert!(classes(&max, &q_icon).contains("_iconMax_a30a60b"));

        let lossless = tree_for("LOSSLESS");
        assert!(classes(&lossless, &keys::lib_row_title(0)).contains("_qualityHigh_39ef787"));
        assert!(
            classes(&lossless, &keys::row_cell("album:55", 0, "title-text"))
                .contains("_textHigh_bbc1075")
        );
        assert!(classes(&lossless, keys::QUEUE_ROLE_PLAYING).contains("_textHigh_ee6a2ff"));
        assert!(classes(&lossless, &q_title).contains("_textHigh_ee6a2ff"));
        assert!(classes(&lossless, &q_icon).contains("_iconHigh_968d0ec"));

        let lossy = tree_for("HIGH");
        let side_low = classes(&lossy, &keys::lib_row_title(0));
        assert!(!side_low.contains("_qualityMax_") && !side_low.contains("_qualityHigh_"));
        let row_low = classes(&lossy, &keys::row_cell("album:55", 0, "title-text"));
        assert!(!row_low.contains("_textMax_") && !row_low.contains("_textHigh_"));
        let queue_low = classes(&lossy, &q_title);
        assert!(!queue_low.contains("_textMax_") && !queue_low.contains("_textHigh_"));
        let icon_low = classes(&lossy, &q_icon);
        assert!(!icon_low.contains("_iconMax_") && !icon_low.contains("_iconHigh_"));
    }

    #[test]
    fn tidal_249_dual_hash_backwards_compatibility_matches_old_and_new() {
        let mut frame = sample_frame();
        let mut page = fixture_page("mycollection_tracks");
        page.feed = true;
        page.shelves = vec![Some([288.0, 380.0, 1200.0, 220.0])];
        page.search_hits = vec![SearchHit {
            index: 0,
            kind: "artist",
            detail_rect: Some([300.0, 200.0, 200.0, 20.0]),
            ..SearchHit::default()
        }];
        page.credits = Some(CreditsPage {
            tabs: Some([280.0, 320.0, 1280.0, 40.0]),
            tab: [
                ("Credits".into(), Some([280.0, 320.0, 80.0, 40.0]), true),
                ("Info".into(), Some([370.0, 320.0, 60.0, 40.0]), false),
            ],
            grid: Some([280.0, 380.0, 1280.0, 300.0]),
            cards: vec![CreditsCard {
                index: 0,
                rect: Some([280.0, 380.0, 600.0, 180.0]),
                band: Some([280.0, 380.0, 600.0, 48.0]),
                number: ("1".into(), Some([292.0, 394.0, 16.0, 20.0])),
                title_line: Some([320.0, 386.0, 200.0, 18.0]),
                title: ("Track One".into(), Some([320.0, 386.0, 80.0, 18.0])),
                artists: ("Artist".into(), Some([320.0, 406.0, 60.0, 16.0])),
                cells: vec![CreditsCell {
                    rect: Some([280.0, 440.0, 600.0, 40.0]),
                    role: ("Producer".into(), Some([292.0, 444.0, 80.0, 16.0])),
                    names: Some([292.0, 462.0, 180.0, 16.0]),
                    artists: vec![],
                    divider: Some([280.0, 480.0, 600.0, 1.0]),
                }],
                ..CreditsCard::default()
            }],
        });
        frame.page = Some(page);
        let tree = build(&frame);
        let cls = |key: &str| attr(find(&tree, key), "class").unwrap_or("");

        for (key, new_hash, old_hash) in [
            (
                keys::PAGE_HEADER_CONTROLS,
                "_headerButtons_303231d",
                "_headerButtons_8292d93",
            ),
            (
                "shelf:0",
                "_cardContainer_fac0dca",
                "_cardContainer_092d53a",
            ),
            (
                "search-hit:0:description",
                "_artistCellDetail_27a99eb",
                "_artistCellDetail_cc0ea7c",
            ),
            ("credits:tabs-box", "_tabs_961bc10", "_tabs_4428a34"),
            ("credits:tablist", "_tabs_961bc10", "_tabs_bd5998e"),
            ("credits:tab:0", "_tab_0605277", "_tab_de655ff"),
            ("credits:tab:0", "_tabActive_efeaad7", "_tabActive_a5f6bf0"),
            ("credits:0:item", "_item_235a32d", "_item_e08d6d4"),
            ("credits:0:header", "_header_b63e4d1", "_header_08270d6"),
            (
                "credits:0:number",
                "_trackNumber_8146bfc",
                "_trackNumber_fdb61dc",
            ),
            ("credits:0:title", "_title_3b8740e", "_title_46662dc"),
            (
                "credits:0:artists",
                "_artistName_9eba5aa",
                "_artistName_a1d1fe6",
            ),
            (
                "credits:0:cell:0:divider",
                "_container_f828f44",
                "_container_e7f3ee2",
            ),
            (
                "credits:0:cell:0:divider:li",
                "_divider_6f8a95c",
                "_divider_244b269",
            ),
            (keys::COVER, "_artwork_633cf14", "_artwork_941d1cf"),
            (keys::ARTIST, "_artistName_9eba5aa", "_artistName_a1d1fe6"),
        ] {
            let c = cls(key);
            assert!(
                c.contains(new_hash) && c.contains(old_hash),
                "{key} expected both {new_hash} and {old_hash}, got: {c}"
            );
        }
    }

    #[test]
    fn tidal_249_shell_studio_uploads_profile_settings_and_blocked_anchors() {
        let r = |x: f32, y: f32, w: f32, h: f32| Some([x, y, w, h]);
        let has_test = |tree: &HostTree, test: &str| {
            tree.nodes
                .iter()
                .any(|n| attr(n, "data-test") == Some(test))
        };

        // Shell + sidebar + player bar + track row BPM/Key/Block
        let mut frame = sample_frame();
        frame.shell.settings_menu_button = true;
        frame.sidebar.items.push(SidebarItem {
            test: "sidebar-studio".into(),
            label: "Studio".into(),
            href: Some("/studio".into()),
            selected: false,
            rect: r(8.0, 140.0, 224.0, 36.0),
        });
        if let Some(p) = frame.player.as_mut() {
            p.studio_tab = true;
            p.block_rect = r(250.0, 840.0, 24.0, 24.0);
        }
        frame.lists[0].rows[0].bpm_rect = r(800.0, 400.0, 48.0, 20.0);
        frame.lists[0].rows[0].key_rect = r(856.0, 400.0, 48.0, 20.0);
        frame.lists[0].rows[0].block_rect = r(920.0, 400.0, 24.0, 24.0);
        let shell_tree = build(&frame);
        for dt in [
            "header-settings-menu-button",
            "sidebar-studio",
            "tab-bar-studio",
            "block",
            "search-popover-search-field",
            "search-popover-container",
            "track-row-bpm",
            "track-row-key",
        ] {
            assert!(has_test(&shell_tree, dt), "missing shell anchor {dt}");
        }
        assert_eq!(
            attr(
                find(&shell_tree, &keys::track_row_block("album:55", 0)),
                "data-test"
            ),
            Some("block")
        );

        // Studio + Edit Profile
        let mut studio_frame = sample_frame();
        studio_frame.page = Some(Page {
            page_id: Some("studio".into()),
            studio: Some(StudioPage {
                rect: r(240.0, 64.0, 1200.0, 700.0),
                title: Some(("Studio".into(), r(280.0, 96.0, 200.0, 36.0))),
                theme_rect: r(280.0, 150.0, 800.0, 240.0),
                avatar: Some((None, r(300.0, 170.0, 64.0, 64.0))),
                view_profile: Some(("/artist/1".into(), r(960.0, 170.0, 40.0, 40.0))),
                uploads_tile: r(280.0, 410.0, 380.0, 200.0),
                stats_card: r(680.0, 410.0, 380.0, 200.0),
            }),
            profile_editor: Some(ProfileEditor {
                rect: r(400.0, 120.0, 600.0, 500.0),
                edit_colors_button: r(420.0, 200.0, 120.0, 32.0),
                colors_editor: r(420.0, 240.0, 560.0, 240.0),
                save_colors_button: r(420.0, 500.0, 120.0, 36.0),
            }),
            ..Page::default()
        });
        let studio_tree = build(&studio_frame);
        for dt in [
            "studio-page",
            "studio-avatar",
            "studio-theme",
            "studio-view-profile",
            "studio-uploads-tile",
            "studio-stats-card",
            "edit-profile-section",
            "edit-profile-colors-button",
            "profile-colors-editor",
            "save-profile-colors",
        ] {
            assert!(has_test(&studio_tree, dt), "missing studio anchor {dt}");
        }

        // Studio Stats
        let mut stats_frame = sample_frame();
        stats_frame.page = Some(Page {
            page_id: Some("studio_stats".into()),
            studio_stats: Some(StudioStatsPage {
                rect: r(240.0, 64.0, 1200.0, 700.0),
                title: Some(("Insights".into(), r(280.0, 96.0, 200.0, 36.0))),
                range_label: Some(("Last 30 days".into(), r(280.0, 150.0, 140.0, 34.0))),
                streams_rect: r(280.0, 200.0, 900.0, 320.0),
                streams_chart_rect: r(280.0, 220.0, 900.0, 280.0),
            }),
            ..Page::default()
        });
        let stats_tree = build(&stats_frame);
        for dt in [
            "studio-stats-page",
            "studio-stats-range",
            "studio-stats-streams",
            "studio-stats-streams-chart",
        ] {
            assert!(has_test(&stats_tree, dt), "missing stats anchor {dt}");
        }

        // Artist / Profile poster & sections
        let mut profile_frame = sample_frame();
        profile_frame.page = Some(Page {
            page_id: Some("artist".into()),
            artist_header: r(240.0, 30.0, 1360.0, 500.0),
            profile_poster: r(240.0, 30.0, 1360.0, 500.0),
            profile_sections: vec![
                (
                    "ALL".into(),
                    "All".into(),
                    true,
                    r(280.0, 550.0, 60.0, 32.0),
                ),
                (
                    "MUSIC".into(),
                    "Music".into(),
                    false,
                    r(350.0, 550.0, 70.0, 32.0),
                ),
            ],
            ..Page::default()
        });
        let profile_tree = build(&profile_frame);
        for dt in ["profile-backdrop", "profile-poster", "profile-sections"] {
            assert!(has_test(&profile_tree, dt), "missing profile anchor {dt}");
        }

        // Your Uploads + Folder Cards
        let mut uploads_frame = sample_frame();
        uploads_frame.page = Some(Page {
            page_id: Some("your_uploads".into()),
            uploads: Some(UploadsPage {
                rect: r(240.0, 64.0, 1200.0, 700.0),
                browser_rect: r(260.0, 120.0, 1160.0, 620.0),
                grid_rect: r(260.0, 160.0, 1160.0, 560.0),
                folders: vec![FolderCard {
                    rect: r(260.0, 160.0, 200.0, 240.0),
                    title: "Demos".into(),
                    title_rect: r(260.0, 368.0, 200.0, 20.0),
                    subtitle: Some(("3 tracks".into(), r(260.0, 390.0, 200.0, 16.0))),
                }],
            }),
            ..Page::default()
        });
        let uploads_tree = build(&uploads_frame);
        for dt in [
            "your-uploads-page",
            "uploads-browser",
            "uploads-grid",
            "folder-card",
            "folder-card-title",
            "folder-card-subtitle",
        ] {
            assert!(has_test(&uploads_tree, dt), "missing uploads anchor {dt}");
        }

        // Settings rows (quality select, switches, links, account/about buttons, profile-name)
        let mut settings_page = fixture_settings();
        if let Some(s) = settings_page.settings.as_mut() {
            s.profile_name = Some(("Cloud Guy".into(), r(530.0, 220.0, 160.0, 24.0)));
            // Add audio-quality-low-select to the Low quality radio row.
            s.sections[0].rows[0].controls.push(SettingsControl {
                kind: SettingsControlKind::Select,
                rect: r(1050.0, 315.0, 140.0, 32.0),
                glyph: r(1170.0, 323.0, 14.0, 14.0),
                words: None,
            });
            for (test, level) in [
                (keys::AUDIO_QUALITY_HIGH, "High"),
                (keys::AUDIO_QUALITY_MAX, "Max"),
            ] {
                s.sections[0].rows.push(SettingsRow {
                    rect: r(513.0, 370.0, 814.0, 74.0),
                    test: Some(test),
                    controls: vec![SettingsControl {
                        kind: SettingsControlKind::Radio(false, level),
                        rect: r(534.0, 395.0, 20.0, 20.0),
                        glyph: None,
                        words: None,
                    }],
                    ..SettingsRow::default()
                });
            }
            for test in [
                keys::SWITCH_AUTOPLAY,
                keys::SWITCH_EXPLICIT_CONTENT,
                keys::SWITCH_AI_CONTENT,
                keys::SWITCH_DJ_METADATA,
                keys::SWITCH_DJ_METADATA_KEY_CAMELOT,
                keys::SWITCH_HIDE_UPLOAD_TAB,
                keys::SWITCH_PIN_COLLECTION_TO_SIDEBAR,
                keys::SWITCH_STARTUP,
                keys::SWITCH_CLOSE_TO_TRAY,
            ] {
                s.sections[1].rows.push(SettingsRow {
                    rect: r(513.0, 760.0, 814.0, 64.0),
                    test: Some(test),
                    controls: vec![SettingsControl {
                        kind: SettingsControlKind::Switch(true),
                        rect: r(1270.0, 780.0, 42.0, 26.0),
                        glyph: None,
                        words: None,
                    }],
                    ..SettingsRow::default()
                });
            }
            s.sections[1].rows.push(SettingsRow {
                rect: r(513.0, 830.0, 814.0, 64.0),
                title: Some(("Blocked".into(), r(530.0, 845.0, 120.0, 20.0))),
                test: Some(keys::LINK_BLOCKED_CONTENT),
                ..SettingsRow::default()
            });
            for test in [
                keys::BUTTON_LASTFM,
                keys::BUTTON_MANAGE_PROFILE,
                keys::BUTTON_MANAGE_SUBSCRIPTION,
                keys::BUTTON_PRIVACY_PREFERENCES,
                keys::BUTTON_DESKTOP_RELEASE_NOTES,
                keys::BUTTON_RELEASE_NOTES,
            ] {
                s.sections[1].rows.push(SettingsRow {
                    rect: r(513.0, 900.0, 814.0, 64.0),
                    test: Some(test),
                    controls: vec![SettingsControl {
                        kind: SettingsControlKind::Button(false),
                        rect: r(1150.0, 916.0, 140.0, 32.0),
                        glyph: None,
                        words: Some(("Action".into(), r(1170.0, 922.0, 100.0, 20.0))),
                    }],
                    ..SettingsRow::default()
                });
            }
        }
        let mut settings_frame = sample_frame();
        settings_frame.page = Some(settings_page);
        let settings_tree = build(&settings_frame);
        for panel_name in ["account", "about"] {
            let mut f = sample_frame();
            let mut p = fixture_settings();
            if let Some(s) = p.settings.as_mut() {
                s.panel = panel_name;
            }
            f.page = Some(p);
            let t = build(&f);
            assert!(
                has_test(&t, &format!("settings-page-{panel_name}")),
                "missing settings-page-{panel_name}"
            );
        }
        for dt in [
            "settings-page-general",
            "settings-tab--general",
            "settings-tab--account",
            "settings-tab--about",
            "profile-name",
            "audio-quality-low",
            "audio-quality-high",
            "audio-quality-max",
            "audio-quality-low-select",
            "appearance-color",
            "appearance-blur",
            "switch-volume-normalization",
            "switch-autoplay",
            "switch-explicit-content",
            "switch-ai-content",
            "switch-dj-metadata",
            "switch-dj-metadata-key-camelot",
            "switch-hide-upload-tab",
            "switch-pin-collection-to-sidebar",
            "switch-startup",
            "switch-close-to-tray",
            "link-blocked-content",
            "button-lastfm",
            "button-manage-profile",
            "button-manage-subscription",
            "button-privacy-preferences",
            "button-desktop-release-notes",
            "button-release-notes",
        ] {
            assert!(has_test(&settings_tree, dt), "missing settings anchor {dt}");
        }

        // Blocked content page
        let mut blocked_frame = sample_frame();
        blocked_frame.page = Some(Page {
            page_id: Some("settings_blocks".into()),
            blocked: Some(BlockedPage {
                rect: r(240.0, 64.0, 870.0, 700.0),
                title: Some(("Blocked".into(), r(268.0, 92.0, 120.0, 32.0))),
                tab_row: r(268.0, 140.0, 814.0, 36.0),
                active_tab: "tracks",
                tab_rects: [
                    r(268.0, 140.0, 60.0, 35.0),
                    r(340.0, 140.0, 60.0, 35.0),
                    r(412.0, 140.0, 70.0, 35.0),
                ],
            }),
            ..Page::default()
        });
        let blocked_tree = build(&blocked_frame);
        for dt in ["blocks--tracks", "blocks--videos", "blocks--artists"] {
            assert!(has_test(&blocked_tree, dt), "missing blocked anchor {dt}");
        }
    }

    #[test]
    fn dj_key_cells_emit_market_pill_for_camelot_and_plain_span_for_standard_keys() {
        let mut frame = sample_frame();
        frame.lists[0].rows[0].bpm_rect = Some([800.0, 400.0, 48.0, 20.0]);
        frame.lists[0].rows[0].bpm_text = Some("128".into());
        frame.lists[0].rows[0].key_rect = Some([856.0, 400.0, 48.0, 20.0]);
        frame.lists[0].rows[0].key_text = Some("10A".into());
        frame.lists[0].rows[0].key_pill_rect = Some([856.0, 400.0, 34.0, 20.0]);
        frame.lists[0].rows[0].key_pill_status = Some("insight");

        let tree = build(&frame);
        let bpm = find(&tree, &keys::row_cell("album:55", 0, "bpm"));
        assert_eq!(bpm.text.as_deref(), Some("128"));
        assert!(
            attr(bpm, "class")
                .unwrap_or("")
                .contains("_bpmColumn_586ca98")
        );
        let key_cell = find(&tree, &keys::row_cell("album:55", 0, "key"));
        assert!(
            attr(key_cell, "class")
                .unwrap_or("")
                .contains("_keyColumn_0b612a0")
        );
        let pill = find(&tree, &keys::row_cell("album:55", 0, "key-pill"));
        let pill_cls = attr(pill, "class").unwrap_or("");
        assert!(pill_cls.contains("_marketPill_mgnrp_3"), "{pill_cls}");
        assert!(pill_cls.contains("_small_mgnrp_44"), "{pill_cls}");
        assert!(pill_cls.contains("_insight_mgnrp_160"), "{pill_cls}");
        let label = find(&tree, &keys::row_cell("album:55", 0, "key-pill-label"));
        assert_eq!(label.text.as_deref(), Some("10A"));
        assert!(
            attr(label, "class")
                .unwrap_or("")
                .contains("_label_mgnrp_21")
        );

        // Standard (non-Camelot) keys omit MarketPill and emit plain text in <span>.
        frame.lists[0].rows[0].key_text = Some("Bm".into());
        frame.lists[0].rows[0].key_pill_rect = None;
        frame.lists[0].rows[0].key_pill_status = None;
        let plain_tree = build(&frame);
        let wrap = find(&plain_tree, &keys::row_cell("album:55", 0, "key-wrap"));
        assert_eq!(wrap.tag, "span");
        assert_eq!(wrap.text.as_deref(), Some("Bm"));
        assert!(
            !plain_tree
                .nodes
                .iter()
                .any(|n| n.key == keys::row_cell("album:55", 0, "key-pill")),
            "standard keys must not emit a MarketPill node"
        );
    }
}
