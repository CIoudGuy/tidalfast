# TIDAL UI Specification

Layout metrics, colour tokens, and responsive breakpoints aligned with TIDAL Desktop (`src/theme.rs`, `src/ui/`).

## Tokens and typography

- **Fonts:** Hanken Grotesk (OFL substitute for proprietary Square Sans; weights 400/500/600/700; body 14/20 w500; page title 32/40 w700 `-0.32px`).
- **Dark palette:** window `#000000`, panel `#0a0a0c` / surface-10 `#141414`, card/surface `#18181b`, placeholder `#242429`, menu `#2d2d2d`, divider `white@8%`, row hover `white@10%` (`r5`), text `#ffffff` / `white@55%` / `white@30%`.
- **Accents and quality colours:**
  - Accent `#33ffee` (seek bar played fill, links, active markers).
  - Playing track rows, queue items, uploads, Home compact items, and Settings quality controls: `#ffd432` (Max), `#33ffee` (Lossless), plain text (High/Low).
  - Sidebar playing playlist and player bar quality pill: `#ffbf00` (Max), `#16d8a7` (Lossless), plain text (High/Low).
  - Seek bar stays accent `#33ffee` regardless of quality.

## Layout skeleton and components

- **Sidebar (`src/ui/sidebar.rs`):** 240 px wide; nav items 40 px tall (`r12`), hover `#141414`, active `white@15%`; Feed badge counter `#cc0023` pill (6 px dot when collapsed); Collection flyout 200 px wide `#2d2d2d` (`r12`).
- **Top bar (`src/ui/topbar.rs`):** 56 px tall; back/forward pill `70x36`; search pill `280x36` (expands to `400` focused with 1 px white ring, `Ctrl+F` selects existing query); frosted sticky small header on scroll.
- **Page headers (`src/ui/collection.rs`, `sticky.rs`, `artist.rs`):**
  - Album/Playlist/Mix: 240x240 cover (`r2`), 32/40 title, Play/Shuffle pills (`160x48`, `r1000`), icon-over-caption action cluster (`80x48`), darkened cover backdrop (450 px high). Pinned bar (88 px) appears once header scrolls away. Multi-disc albums group under `Volume N` headings.
  - Album Credits (`/album/{id}/credits`, `src/ui/album_credits.rs`): Credits card grid (`minmax(350px, 1fr)`) + Info tab (TiVo review + release roles).
  - Artist: blurred/darkened hero backdrop, circular avatar, bio (3 lines + Read more), Play/Shuffle + Follow.
- **Track tables (`src/ui/widgets.rs`):** 36 px uppercase header; 48 px rows (54 px for Artist Top Tracks); hover `white@10%` (`r5`) swaps index number for play glyph.
- **Shelves and cards (`src/ui/home.rs`):** 204 px square covers (`r2`; circular for artists), 16 px gap, hover gradient + bottom-left Play (40 px) and bottom-right Heart/`...`. Explicit albums show `E` badge after title; spatial albums note `"PLAYS AS STEREO"`.
- **Player bar (`src/ui/player_bar.rs`):** 88 px tall, frosted fill (`#282828` ~75% alpha). Left: 52 px cover (hidden while Now Playing is open), title, artist, heart/`...`. Centre: transport + seek bar (up to 704 px, hover highlights timestamps). Right: lyrics, queue, output device, volume, quality pill (clicking opens **Settings > Playback** directly).
- **Floating panels and modals:** Play queue panel 334 px wide (`#171717`, `#2e2e2e` border, `r12`, reserves page width rather than overlapping); context menus `#2d2d2d` (`r12`); modals/dialogs dim window (`black@80%`) and render on `egui::Order::Tooltip` above plugin overlays.

## Narrow window

Breakpoints operate on the page column width (including when the 334 px queue panel is open):

- **Track tables (`widgets::tidal_columns`):** `< 600` (`TABLE_TITLE_ONLY`) shows `#`, cover, and title only (`...` on hover); `600..800` (`TABLE_NO_TIME`) adds artist; `>= 800` shows full columns.
- **Headers (`collection::hero`, `stacked_header`, `header_fit`):** `< 720` album cover stays 240 with wrapped title; `< 600` playlist header stacks centred (192 cover, 58 round Play/Shuffle). A title wider than its line takes two at 32, shrinks to 24 where TIDAL would cut it, then ends in an ellipsis with the full title on hover. `600..800` drops Credits/Share; `< 600` keeps only the primary action (and hides `More` matching TIDAL).
- **Search and Explore pills:** single horizontally scrollable row with wheel/drag scrolling (Explore adds fade + Previous/Next arrows).
- **Shelves and Now Playing:** artist shelf portraits cap at 200 px circle; Now Playing hides cover when too narrow beside an open tab.
