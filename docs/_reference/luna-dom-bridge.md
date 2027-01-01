# Luna DOM Bridge

TidaLuna plugins and themes expect TIDAL's web markup. Tidalfast has no browser: the native UI describes its widgets as a TIDAL-shaped `HostTree` (`src/luna/dom.rs`, `src/luna/dom_anchors.rs`), `src/luna/js/dom.js` and `css.js` mirror it into `document`, and plugin/theme changes return as a `DomOverlay` drawn natively (`src/ui/plugin_dom.rs`, `src/ui/plugin_slots.rs`). When `plugins.luna_enabled` is false, anchor calls cost a single thread-local bool check.

## Runtime pipeline

- **Document root:** `html > head, body > div#wimp` (`#wimp > div` market theme wrapper, `#wimp > div > div` app shell).
- **Incremental reconcile (`Luna::sync_dom`):** coalesces pending trees and sends wire diffs (`HostTree::wire`). Preserves plugin-added classes/nodes, emits real `MutationObserver` records, dispatches `page/SET_PAGE_ID` on route changes, and fires `resize` on viewport changes. Startup holds plugins up to 3 s (`wait_for_dom`) for the initial tree.
- **CSS cascade (`css.js`):** parses stylesheets (including `@import`, CSS variables, relative colours, `color-mix()`, `oklab`/`oklch`, `:has()`, `:dir(rtl)`, `:hover`, `:active`, pseudo-elements, `@keyframes`, `@font-face` WOFF/WOFF2). Clicks invalidate only `:active`-matched elements rather than recascading the whole document; runtime drains yield to due `requestAnimationFrame` callbacks under input bursts.
- **Hiding native elements:** `display: none` and inherited `visibility: hidden` propagate through `plugin_dom::shown(key)` / `anchored(...)`. Gone anchors keep their descriptor so rules keep matching.
- **Geometry and layout sync:** `getBoundingClientRect` / `offset*` / `client*` read host or measured plugin rects (`position: fixed` measures against the window). `offset*`, `client*` and computed sizes are those of the box before its `transform`, `getBoundingClientRect` where it is seen after it, for the app's own elements too. Reads following a layout-affecting overlay wait briefly (`src/luna/layout.rs`) for the UI's next frame (`laid_out`) so measurements see updated boxes.
- **Events and motion:** `Luna::dom_event` delivers pointer, mouse, wheel, key, focus, input, scroll, contextmenu, and `fullscreenchange` events with capture/target/bubble and `preventDefault`. As the pointer moves from element to element, `pointerout`/`leave`/`over`/`enter` and their mouse twins come in Chromium's order, to the element drawn on top. What a script writes into a text field shows while the user is still in it. `ui/motion_events.rs` fires `transition*` and `animation*` events timed from the UI frame.
- **Fullscreen:** `requestFullscreen`/`exitFullscreen` trigger `HostCommand::SetFullscreen` and update `document.fullscreenElement`.

## Anchor coverage

Native regions mapped to TIDAL 2.46/2.47/2.48 `data-test` and module classes (`src/luna/dom_anchors.rs`):

- **Shell and chrome:** `#wimp`, `#main`, `#mainHeader`, sidebar (`aside`), navigation links, Collection flyout, playlist list, search pill, profile menu button.
- **Pages and lists:** Home shelves/tiles/vibe tabs, Explore, Feed, Collection grids/filters, Album/Playlist/Mix/Artist headers (`_dataContainer_`, `_smallHeader_`, `_primaryActions_`), track table headers and rows (`table-cell-title`, play/heart/menu buttons, covers), Play queue (`#playQueueSidebar`), Now Playing and lyrics (`[data-test=now-playing-lyrics]`, `[data-test=lyrics-text]`).
- **Player bar:** `#footerPlayer`, cover art, title/artists, transport buttons, seek bar, quality badge, lyrics/queue/volume controls.
- **Context menu (`dom_menu.rs`, `ui/plugin_menu.rs`):** TIDAL 2.49's markup, `[data-test=contextmenu] > ul[data-type=list-container__context-menu] > li > div[data-type=contextmenu-item]`, with the rows of a submenu inside the row that opens it (Share's `copy-share-link` is there while the submenu is closed). Plugin elements are drawn between, inside and after the rows they were put at; copied rows take TIDAL's look and light up under the pointer. Each menu opened is a new element with its own `contextMenu/OPEN...` action, `contextMenu/CLOSE` is told when it closes, and taking the menu out of the document closes it.
- **Dialogs:** native modals and permission prompts always paint above plugin overlays.

## Media, canvas, workers, and themes

- **Canvas and WebGL2:** 2D canvas (`src/luna/canvas.rs`), WebGL2 subset (`src/ui/luna_canvas.rs`, GLSL ES 1.00 -> desktop 330), blank/identical frame dedup, and post-EQ audio tap (`src/audio_tap.rs`, silent when paused or in exclusive mode).
- **Video and ML:** VP9/WebM `<video>` with alpha (`src/luna/video.rs`, `rusty_vp9`), WebCodecs `AudioDecoder`, `OffscreenCanvas`, `ImageBitmap`, and pure-Rust ONNX depth-model operators (`src/luna/onnx_run.rs`).
- **Plugins' own elements:** fills, gradients, pictures, borders, every layer of `box-shadow` (`inset` ones too), `outline`, `text-shadow` with its blur, `filter`, `backdrop-filter`, and `scrollbar-color` (`src/ui/plugin_slots.rs`, `src/ui/box_effects.rs`).
- **Workers:** dedicated background threads (`src/luna/worker.rs`) with structured clone, `MessageChannel`, blob/module URLs, and CPU-time watchdogs.
- **Themes:** static vs animated layer splitting, cached gradient meshes and compiled keyframes, backdrop blur (`backdrop-filter`), custom scrollbars, `mask-image`, and TIDAL's own cascade defaults (`tidal_cascade.js`).

## Plugin windows (`BrowserWindow`)

Secondary plugin windows (`src/luna/page.rs`, `src/ui/plugin_windows.rs`) run each `data:` or `file:` page in an isolated QuickJS document + native egui viewport:

- Supports frameless transparent windows, drag regions, `contextBridge` + `ipcRenderer` preload bridge, `executeJavaScript`, `insertCSS`/`removeInsertedCSS`, `center`, `setOpacity`, `setIgnoreMouseEvents`, `setAlwaysOnTop` (with Windows `WS_EX_NOACTIVATE`/`SetWindowPos`/foreground-hook taskbar z-order), keyboard/pointer/`:active` events, and app Dark/Light theme sync.
- Paced at 60 FPS focused / 30 FPS unfocused while animating, 0 FPS when still. Remote web URLs, `<script src>`, and `sendSync` are not supported.
