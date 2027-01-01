# Luna Compatibility: Store Plugins and Catalogue Themes

Compatibility status of TidaLuna store plugins and catalogue themes running through Tidalfast's QuickJS + DOM compatibility runtime (`src/luna/`). API coverage lives in [luna-api-coverage.md](luna-api-coverage.md) and [luna-api-surface.md](luna-api-surface.md).

## Summary

| Category | Live | Tests only | Permission | By design | External | Open | Total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Store plugins | 78 | 9 | 9 | 7 | 1 | 2 | 106 |
| Catalogue themes | 51 | 0 | 0 | 0 | 0 | 0 | 51 |

Store badges ("Not supported", "Partly supported", "Needs your permission") come from `COMPAT` in `src/luna/mod.rs` (checked by `luna::compat_label_tests`). `LastFM` is refused (`luna::UNSUPPORTED`) because it reads TIDAL's web-bundle Last.fm credentials; use Tidalfast's built-in Last.fm / ListenBrainz scrobbling under **Settings > General > Connect** instead.

## Status key

- **Live:** verified working in the app (demo or signed-in).
- **Tests:** verified against automated runtime/mock tests.
- **Permission:** works once approved via per-plugin prompt (off by default).
- **By design:** refused intentionally (browser engine, `.node` addons, `original.asar` / TIDAL Connect daemon, DRM, or TIDAL web-bundle secrets).
- **External:** requires an external third-party account or host-specific setup.
- **Open:** known gap or partial support.

## Per plugin

| Plugin | Store | Status | Notes |
| --- | --- | --- | --- |
| DiscordRPC | Inrixia/luna-plugins | Live | Discord IPC presence + bundled llhttp WebAssembly |
| ListenBrainz | Inrixia/luna-plugins | Live | Native ListenBrainz also built in under Settings > General > Connect |
| NoBuffer | Inrixia/luna-plugins | Live | Stall detection + host-drained CDN kick without audio prompt |
| PersistSettings | Inrixia/luna-plugins | Live | Prompts before switching exclusive mode |
| RealMAX | Inrixia/luna-plugins | Live | Replaces playback queue items with Max quality versions |
| Avatar | Inrixia/luna-plugins | Live (Partly supported) | Matches TIDAL 2.46+ header DOM; email hidden from plugins |
| CoverTheme | Inrixia/luna-plugins | Live | Cover-derived palette and backdrop glows |
| NativeFullscreen | Inrixia/luna-plugins | Live | F11 and `view/*` interceptors |
| Shazam | Inrixia/luna-plugins | Live | WAV drop fingerprinting via WebAssembly |
| SmallWindow | Inrixia/luna-plugins | Live | Adjusts native window minimum size |
| Themer | Inrixia/luna-plugins | Live (Partly supported) | Opens Tidalfast's built-in CSS editor instead of Monaco |
| Tidal Tags | Inrixia/luna-plugins | Live | Quality pill format details, progress tint, and tracklist columns |
| VolumeScroll | Inrixia/luna-plugins | Live | Mouse wheel over volume bar adjusts volume |
| Song Downloader | Inrixia/luna-plugins | Permission | Saves tagged FLAC / remuxed M4A behind `SaveAudio` prompt |
| DesktopConnect | Inrixia/luna-plugins | By design | Requires TIDAL's `original.asar` remote daemon and UDP mDNS |
| NoPlaylistBackgroundImage | SuperslowJelly/TIDAL-Clear-Coat | Live | Hides blurred album/playlist header art |
| @meowarex/audio-visualizer | meowarex/TidalLuna-Plugins | Live | WebGL2/2D visualizers from post-EQ tap (silent in exclusive mode) |
| @meowarex/colorama-lyrics | meowarex/TidalLuna-Plugins | Live | Lyrics colour picker overlay |
| @meowarex/copy-lyrics | meowarex/TidalLuna-Plugins | Live | Drag-select and copy now-playing lyrics |
| @meowarex/element-hider | meowarex/TidalLuna-Plugins | Live | Context menu Hide/Unhide across TIDAL anchors |
| @meowarex/radiant-lyrics | meowarex/TidalLuna-Plugins | Live | Word-by-word lyrics, WebGL backdrop, WOFF2 fonts, RTL support |
| @seth/CatJam | wont-stream/lunar | Live | VP9 WebM alpha overlay over player bar cover |
| @jxnxsdev/utils | jxnxsdev/luna-plugins | Live | Shared helper library (`getTidalCredentials` prompts first) |
| @jxnxsdev/streamer-tools | jxnxsdev/luna-plugins | Live | Local HTTP overlay server (configure port if 2403 is reserved) |
| @jxnxsdev/qr-share | jxnxsdev/luna-plugins | Live | Share via QR Code menu action and overlay card |
| @jxnxsdev/audiovisualiser | jxnxsdev/luna-plugins | Permission | Prompts for `SaveAudio` and `ffmpeg` via `child_process.fork` |
| @jxnxsdev/cover-colored-ui | jxnxsdev/luna-plugins | Live | Cover-derived flat UI tint |
| @jxnxsdev/custom-fonts | jxnxsdev/luna-plugins | Live | Custom fonts from plugin data folder |
| @jxnxsdev/discord-utils | jxnxsdev/luna-plugins | Permission | Prompts for TIDAL sign-in (`getCredentials`) |
| @jxnxsdev/lyrics-everywhere | jxnxsdev/luna-plugins | Live | Floating pill + frameless transparent lyrics `BrowserWindow` |
| @jxnxsdev/miniplayer | jxnxsdev/luna-plugins | Live | Native frameless transparent miniplayer and Windows taskbar widget |
| @jxnxsdev/spinny-cover | jxnxsdev/luna-plugins | Live | Blurred spinning cover backdrop |
| @jxnxsdev/total-play-time | jxnxsdev/luna-plugins | Live | Matches TIDAL 2.46+ bar (use thororen1234's TotalPlayTime fork for queue pill) |
| @jxnxsdev/uwu-ifier | jxnxsdev/luna-plugins | Live | Text and cover replacement across pages and queue |
| @espeon/eddyapi | espeon/luna-plugins | Live | Local HTTP now-playing API |
| MediaKeysFixer | Aztup/luna-plugins | Permission | Windows `globalShortcut` prompt; deduplicated with native media keys |
| DeviceDisconnectFix | Aztup/luna-plugins | Live | Loads cleanly (no TIDAL Connect devices in Tidalfast) |
| @vmohammad/api | vMohammad24/luna-plugins | Live | Local HTTP control API |
| @vmohammad/QoL | vMohammad24/luna-plugins | Live | Loads cleanly |
| @vmohammad/noTrack | vMohammad24/luna-plugins | Live | Loads cleanly (Tidalfast sends no Sentry/DataDome telemetry) |
| @vmohammad/betterFullscreen | vMohammad24/luna-plugins | Live | Fullscreen player overlay with art and lyrics |
| @vmohammad/quickExclusiveMode | vMohammad24/luna-plugins | Live | Exclusive mode toggle button (prompts on switch) |
| @vmohammad/mpv | vMohammad24/luna-plugins | Permission | Prompts for `child_process` (`mpv`) and local pipe connection |
| Deleter | MathDesigns/luna-plugins | Live | Delete key removes selected playlist rows |
| @otomir23/oneko | otomir23/luna-plugins | Live | Animated pointer-chasing cat sprite |
| @dantraynor/multipleplaylists | dantraynor/lunaplugins | Live | Add to Multiple Playlists modal |
| @akasiek/LuckyLP | Akasiek/tidaluna-plugins | Live | Opens a random saved album |
| @foukapik/HorizontalVolumeSlider | Foukapik/TidaLuna-Plugins | Live | Horizontal volume slider in player bar |
| @foukapik/OneClickLyrics | Foukapik/TidaLuna-Plugins | Live | Works with TIDAL and LRCLIB lyrics |
| @foukapik/PlayerKeyScroller | Foukapik/TidaLuna-Plugins | Live | `Shift+Left`/`Shift+Right` 10 s seeking |
| SongReleaseDate | Renskursa/tidaluna-plugins | Live | Shows release date beside player bar title |
| MusicVideoButton | Renskursa/tidaluna-plugins | Live | Quick music video button in player bar |
| @Henr1ES/LangRomanizer | Henr1ES/TidalLunaPlugins | Live | Romanized lyric lines |
| @sinnerk0n/cover-fetcher | SinnerK0N/tidaluna-plugins | Live | Download/copy cover art context menu items |
| @sinnerk0n/up-next | SinnerK0N/tidaluna-plugins | Live | Up Next pill in player bar |
| @sinnerk0n/right-click-context-menu | SinnerK0N/tidaluna-plugins | Live | Right-click player bar track info for track menu |
| @squadgazzz/clear-favorites | squadgazzz/luna-plugins | Tests | Account write permission prompt verified in tests |
| @squadgazzz/playlist-tools | squadgazzz/luna-plugins | Live | Playlist analysis reads + write confirmation prompt |
| @squadgazzz/spotify-sync | squadgazzz/luna-plugins | External | Settings and `tidaluna://` OAuth redirect work; requires external account |
| @squadgazzz/filtered-queue-fix | squadgazzz/luna-plugins | Live | Queues only filtered playlist matches |
| @squadgazzz/playlist-indicator | squadgazzz/luna-plugins | Tests | Context menu `ADD_TO` integration |
| @squadgazzz/scroll-to-playing | squadgazzz/luna-plugins | Live | Highlights and scrolls to the playing row |
| @squadgazzz/track-radio | squadgazzz/luna-plugins | Live | Opens track radio |
| @minseokk7/korean-translation | minseokk7/luna-plugins | Live | Rewrites DOM text nodes (native Korean/i18n catalogs also supported) |
| TidalAPI | FireWall-code/TidaLuna-Plugins | Live | Local HTTP control and query API |
| TidalLyricsTranslate | FireWall-code/TidaLuna-Plugins | Live | Inline translated lyrics over HTTP/1.1 |
| TidalMediaControls | FireWall-code/TidaLuna-Plugins | By design | Requires native `.node` addon (Tidalfast has native SMTC/MPRIS) |
| TidalPlaylistRescue | FireWall-code/TidaLuna-Plugins | Live | Playlist rescue reads |
| @flazeiguess/star-ratings | FlazeIGuess/tidaluna-plugins | Live | Half-star ratings in player bar, track rows, and Rated folder |
| @flazeiguess/altplay | FlazeIGuess/tidaluna-plugins | Live | Plays matching user media-server files (Jellyfin) |
| @imp/local-files | Drousis3/Tidaluna-nice-to-have-plugins | Permission | Plays local audio via `Access::LocalPlayback` prompt |
| LyricsPorter | seomin0610/luna-plugins | Live | Local HTTP lyrics/metadata server |
| KoreanSearch | seomin0610/luna-plugins | Live | Korean search query rewrite and results section |
| Hunminjeongeum | seomin0610/luna-plugins | Live | Search result interception |
| StarryNight | seomin0610/luna-plugins | Live | Animated starfield canvas backdrop |
| @visiuun/quick-queue | visiuun/tidaluna-plugins | Live | Inline row quick-queue button |
| @visiuun/tidal-genres | visiuun/tidaluna-plugins | Live | Monospace genre pills in player bar and track rows |
| @visiuun/3d-cover | visiuun/tidaluna-plugins | Live | Parallax 3D now-playing cover via pure-Rust ONNX depth inference |
| @visiuun/true-taste | visiuun/tidaluna-plugins | Permission | Daily discovery playlist builder behind `OpenApi` prompt |
| @visiuun/dj | visiuun/tidaluna-plugins | By design | Requires hidden Chromium `WebContentsView` audio/WebGPU mixer |
| @visiuun/optimizer | visiuun/tidaluna-plugins | Open (Partly supported) | Electron-specific optimization toggles do not apply natively |
| @visiuun/immersive-bloom | visiuun/tidaluna-plugins | Live | Full animated bloom canvas and theme effects |
| album-editions | pimull/tidaluna-album-editions | Live | Album editions switcher |
| @solomag/lunatic-ui | Solomag/lunatic-ui | By design | Targets Electron browser shell internals |
| @solomag/lunatic-appearance | Solomag/lunatic-ui | Open (Partly supported) | Partial native theme mapping |
| @solomag/copy-artist-title | Solomag/lunatic-ui | Tests | Context-menu copy artist/title action |
| @solomag/custom-covers | Solomag/lunatic-ui | Tests | Custom cover overrides via file input |
| @solomag/desktop-connect-native | Solomag/lunatic-ui | By design | Requires UDP multicast (`dgram`) TIDAL Connect receiver |
| @solomag/lunatic-shortcuts | Solomag/lunatic-ui | Tests | Customizable keyboard shortcuts |
| @solomag/remote-api | Solomag/lunatic-ui | Tests | Loopback HTTP/WebSocket control API |
| @solomag/scroll-restore | Solomag/lunatic-ui | Tests | Per-route scroll offset restore |
| lunajam | Fuchs-Fox/lunajam | Tests | Group listening sync over WebSocket + Redux |
| @cioudguy/no-remix | CIoudGuy/TidaLuna-Plugins | Live | Skips/filters remixes from queue |
| PlayerAPI | thororen1234/luna-plugins | Live | Local HTTP player API |
| DiscordRPC+ | thororen1234/luna-plugins | Live | Discord IPC presence with buttons |
| TidalPresence | BaeHyolyn/luna-plugins | Tests | Discord Rich Presence |
| TidalDJ | BaeHyolyn/luna-plugins | Live | Queue/DJ helper |
| TidalEQ | BaeHyolyn/luna-plugins | By design | Requires raw TIDAL stream URL handoff to external `mpv` (native EQ built in) |
| TranslateLyrics | thororen1234/luna-plugins | Live | Translated lyrics over HTTP/1.1 |
| BetterFullscreen (fork) | thororen1234/luna-plugins | Live | Fullscreen overlay fork |
| TotalPlayTime (fork) | thororen1234/luna-plugins | Live | Queue total time pill anchored on `[data-test="playqueue-title"]` |
| ScrobbleFix | ZakME/ScrobbleFix | By design | Needs TIDAL's web Last.fm bundle (use native Last.fm under Settings > Playback) |
| obs-now-playing | 0xVacent/tidal-luna-plugins | Live | Writes now-playing info files inside plugin data folder |
| WhyArentYouLooping | SowrenCode/luna-plugins | Live | Loads cleanly |
| SongDownloader ElVigilante | np3ir/songdownloader-store | Permission | FLAC downloader behind `SaveAudio` prompt |
| DownloadManager | Kisakay/luna-plugins | Permission | FLAC downloader behind `SaveAudio` prompt |

## Plugins in other stores

The table covers the stores TidaLuna lists and six more. `LUNA_SWEEP_STORES=<file>` adds stores of your own choice to the sweep (`src/luna/sweep.rs`), one URL a line, to see how plugins do that nobody looked at before. In December 2026 that was 55 plugins in 35 stores: 43 load, run, show their settings, and unload without an error. The other 12:

| Plugin | Store | What is in the way |
| --- | --- | --- |
| QoL, api | Shlould/luna-plugins | The store lists files that are gone (404) |
| ImprovedSongDownloader | DanielRailean/luna-plugins | Imports Node's `fs/promises` in the part that runs in the page |
| MediaKeysFixer | DefNotAPenguin/luna-plugins | Uses `globalShortcut` without importing it |
| link-copy | paul-wtf/luna-plugins | Calls `contextMenu.addButton`, which current TidaLuna does not have |
| @justdazza/queue-bridge | JustDazza/tidaluna | Needs its own server; puts a click event into its settings, which cannot be saved |
| @zerotenfuras/song-request | ZeroTenFuras/Tidaluna-SongRequest | Needs Streamer.bot running |
| TealFM scrobbler | xaiyadev/luna-plugins | Needs an account with the service |
| Omniphony EX Audio Engine | Cxsmo-ai/Omniphony-EX-Audio-Engine-plugin-for-TIDAL-Luna | Needs the files of its own Windows program |
| TidalEQ 1.4.1 | BaeHyolyn/TidalEqualizer | Needs `mpv` |
| Song Downloader Deluxe | dizzoo-debug/dizzoo-tidaluna-plugins | Writes to a folder nobody picked in a dialog |
| @stealth/audio-compressor | StealthClobber/tidaluna-audio-compressor | Needs a browser's audio element |

Plugins that work on the sound through Web Audio (`AudioWorkletNode`, `createMediaElementSource`, `MediaRecorder`, `getUserMedia`) load and show their controls, but the player's sound does not pass through them.

## Themes

All **51 catalogue themes** run live, including Catppuccin (Mocha, Macchiato, Frappe, Mocha Blue), Lunallena (default, macOS, visible sidebar), Cotton Candy + 14 colourways + adaptive variants, Cotton Candy Nights + 8 colourways, Cotton Candy Twilight (+ adaptive), Sugarcoat, Meteor Night, Tidal TUI, Tidal Light, Sunken Tidal, Giorgeous, Black Glow, Tidal Amoled, Tidalify, Rosé Pine, Synthwave '77, Abyss Neptune, TidalCustomTheme, Minimalist Black, and Blur.

### How a theme's CSS is drawn

Tidalfast draws its own interface, so a theme's CSS is converted once, when it is installed or updated, into a native theme (`src/native_theme/importer/`). Its rules are matched against a copy of TIDAL's page in the browser's order: conditions (`@media`, `@supports`, `@container`) at a 1400x900 window, `!important`, layers, specificity, and inheritance. What the page would then look like is kept.

- **Carried over:** the page's colours, gradients, dots and pictures; the sidebar, top bar, player bar, queue, menus, dialogs, and cards with their fill, blur, saturation, brightness, corners, and borders; the gradients of menus and of Home's tiles; a floating player bar and sidebar; the sidebar's entries with their fill, words, corners, glow, and the gap between them; the boxes a theme draws round the song list, the search field and the player bar's ends, and the line under each song; what sidebar entries, song rows, and cards look like under the pointer; text, title, Play button, progress, and scrollbar colours, and a tint over the played part of the player bar; the background of Now Playing; the picture behind album and playlist headers; the app's font, with the web fonts a theme brings.
- **Left out:** animations and transitions, `transform` and masks, conic gradients, the gradients of cards and of the Play button (their mean colour is used), what buttons and tiles look like under the pointer, fonts of single parts (lyrics, headings), text a theme writes with `content`, and layout changes other than the floating bars and the sidebar's gaps. Conditions are not looked at again when the window changes size.
- **Kept readable:** the sidebar, top bar, title bar, player bar, queue, menus, dialogs, and cards each have words of their own, in the theme's colour for them there: a light menu over a dark page has dark words. Words too close to the colour behind them are moved away from it until they can be read, and a menu of dark glass is made dense enough for its words to be read over a bright picture.
- **Dialogs:** a dark theme that says nothing of TIDAL's dialogs leaves them in TIDAL's grey. One that makes them see-through without a blur gets the blur of TIDAL's own glass, so that the page does not run through their words.

A theme converted by an older version of Tidalfast is converted again on start, unless it was edited in Customize. **Reload theme** on its card fetches the CSS again and converts what the author has changed; edits made in Customize are kept as a theme of their own.

CSS that a plugin adds is not converted: it goes through the cascade below while the plugin runs. What it gives a bar, a panel, a menu, or the page takes the place of what the theme gives it there, and the theme's look is back once the plugin is off. A plugin that makes the page dark, or lays a dark sheet behind it, turns a light theme to its dark side; a theme without one keeps its shapes in TIDAL's colours. A colour that a plugin gives every word is left out where it cannot be read.

### TIDAL's own rules and values

`src/luna/js/tidal_cascade.js` and `src/luna/tidal_pseudo.rs` supply TIDAL's baseline CSS cascade defaults and module-class matching (`_name_hash`) so a plugin's selectors compete with TIDAL's own specificity, border radii, shadows, and glass effects accurately.

`src/luna/tidal_tokens.json` holds the custom properties that TIDAL 2.49.0's style sheets set on `:root` and `[data-market-theme]` (`--sidebarWidth`, `--wave-color-*`, `--market-core-*`, ...), with a value for dark and one for light where they differ. A plugin's script reads them with `getComputedStyle`, its CSS is drawn with them, and a theme's `var()` is followed through them. In the light look and under a theme, the window's own colours take the place of the ones they stand for.

## Permissions a plugin asks for

Off by default; prompted on first use (`src/luna/permits.rs`, `src/ui/dialogs.rs`; **Deny** is default focus). **Always allow** grants live in `plugins.json` (never exported in Settings Transfer) and can be revoked anytime under each plugin's **Permissions** card:

- **TIDAL sign-in (`getCredentials`):** hands over the session access token (redacted from logs).
- **TIDAL official API (`Access::OpenApi`):** forwards `openapi.tidal.com/v2/*` and read-only `home/feed/*` / `home/pages/*/view-all` using Tidalfast's session without exposing the token; `trackManifests`/`videoManifests` stay blocked here.
- **System-wide shortcuts (`globalShortcut`):** Windows `RegisterHotKey` (`src/luna/hotkeys.rs`), deduplicated against native media keys.
- **Local pipes/sockets (`net.createConnection`):** local pipe/socket path only (no UNC or `..`); Discord IPC needs no prompt.
- **Saving TIDAL audio (`SaveAudio`):** unencrypted streams only (`MediaItem.download`, `fetchMediaItemStream`); writes tagged FLAC or remuxed M4A to user-picked folders.
- **Local loopback playback (`Access::LocalPlayback`):** unencrypted BTS streams served from `127.0.0.1`/`localhost` owned by the same plugin.
- **External programs (`child_process`):** prompts per executable and strips dangerous loader/interpreter/path environment variables.

## Security model and limits

Verified by `src/luna/harden_tests.rs`, `security_tests.rs`, and `permits_flow_tests.rs`:

- **Identity and isolation:** host natives leave `globalThis` via `luna:lockdown.js` before plugin code runs; caller identity comes from live engine frames and internal WeakMaps. Plugins share one JS realm (as in TidaLuna) and cannot import each other's modules.
- **Network and installs:** HTTPS only for remote installs/updates (plain HTTP on localhost for dev); redirects re-checked; TIDAL auth hosts blocked from plugin `fetch`; HTTP/1.1 client; servers bind `127.0.0.1` only.
- **Quotas and caps:** 512 MiB JS heap cap, 128 MiB Wasm memory cap, CPU-time watchdog, 64 sockets/plugin, 16 MB per store, 256 MB data folder (canonicalized dialog picks, no symlinks out or Windows NTFS ADS), 512 MB download spool, 10,000 overlay elements nested up to 56 deep (what a box further in holds is drawn without that box), 4 MB CSS cap, GPU max-texture scaling.
- **Turning off:** a plugin's elements, styles, listeners, timers, requests, and interceptors go with it. Work it started before and finishes later is swept as it ends, and its connections, servers, child processes, and workers are closed about 10 seconds later.
- **Cleanup:** Uninstall deletes code, data folder, settings, stores, `localStorage` claims, and grants (keeping keys shared with other installed plugins). **Reset to defaults** clears settings/stores/grants while keeping the plugin and data folder.

## Upgrading Luna

1. Run `python scripts/luna-api-diff.py` to compare upstream TidaLuna exports against `src/luna/api-surface.json`.
2. Close shim gaps in `src/luna/js/`, then run `LUNA_API_SURFACE_UPDATE=1 cargo test api_surface` and `python scripts/luna-api-diff.py --markdown` to refresh `luna-api-surface.md` and `src/luna/action-types.txt`.
3. Update `LUNA_API` in `src/luna/versions.rs`. Unknown newer exports degrade safely with a logged warning.

## What the host emits (intercept-based plugins)

`src/plugins/gate.rs` offers user actions as TIDAL Redux actions before applying them (cancel-and-redispatch supported without self-looping; bounded wait so stuck plugins never freeze UI):

| User action | Redux action(s) |
| --- | --- |
| Next / Previous | `playbackControls/SKIP_NEXT` + `playQueue/MOVE_NEXT` (or `SKIP_PREVIOUS` + `MOVE_PREVIOUS`) |
| Play album / playlist / mix | `playQueue/ADD_TRACK_LIST_TO_PLAY_QUEUE` or `FETCH_FIRST_PAGE_AND_ADD_TO_QUEUE` |
| Play loose/filtered tracks | `playQueue/ADD_NOW` |
| Play next / Add to queue | `playQueue/ADD_ALREADY_LOADED_ITEMS_TO_QUEUE` |
| Jump / remove / reorder / shuffle / clear | `playQueue/MOVE_TO`, `REMOVE_ELEMENT`, `MOVE_TRACK`, `TOGGLE_SHUFFLE`, `CLEAR_QUEUE_REQUESTED` |
| Track prefill | `playbackControls/PREFILL_MEDIA_PRODUCT_TRANSITION` |
| Search | `search/SET_SEARCH_PHRASE` + `search/SEARCH_COMMIT` |
| Navigation | `router/PUSH`, `router/NAVIGATED`, `page/SET_PAGE_ID` |
| Favourites / playlist add | `content/TOGGLE_FAVORITE_ITEMS`, `content/ADD_MEDIA_ITEMS_TO_PLAYLIST` |
