---
title: Everyday Use
description: Playback, scrobbling, offline mode, lyrics, equalizer, bit-perfect audio, shortcuts, and CLI.
nav_order: 3
---

## Playback and player bar

- **Quality pill and colours:** Click the player bar quality pill to open **Settings > Playback**. Playing rows, queue items, sidebar playlists, and quality controls tint by tier (gold Max, cyan Lossless, plain High/Low).
- **Seek preview:** Hover the seek bar to highlight timestamps before seeking.
- **Now Playing:** Click the track info or empty bar area for cover art, **Similar tracks**, **Credits**, and **Lyrics** (`Esc` closes).
- **Play, Shuffle, and Normalisation:** **Play** starts in order (Shuffle off); **Shuffle** starts a fresh shuffle; double-clicking any row plays immediately. Enable **Volume normalisation** in Settings for TIDAL ReplayGain.

## Scrobbling

Off by default under **Settings > General > Connect**:

- **Last.fm:** save your API key and shared secret, then click **Connect**.
- **ListenBrainz (free):** paste your user token (or custom server URL like Maloja/Koito) and click **Connect**.
- **Shared options:** Now Playing, Love/Unlove sync, threshold (50% to 95%, max 4 min), primary vs all artists, remaster/`feat.` cleanup, music videos, and offline retry queue. Windows SMTC, Linux MPRIS, and macOS Now Playing also expose full metadata to external scrobblers.

## Videos, Compact mode, and Library

- **Videos & modes:** Unprotected videos up to 1080p in queue or **My Collection > Videos**, Compact mode (`Ctrl+Shift+M`), resizable PiP, and fullscreen (`F11`).
- **Playlists & drag-and-drop:** Multi-select (`Ctrl`/`Shift`-click, `Ctrl+A`), copy/cut/paste track links (`Ctrl+C`/`X`/`V`), `Delete` to remove, drag songs onto playlists or Favourites, `Shift`+wheel for horizontal shelves.
- **Studio, Upload & My Activity:** Use **Studio** for in-app Profile editing (Color theme, Avatar/Banner/Logo, Bio, Social links), Upload folders and mic recording, and Insights charts. **My Activity** shows monthly TIDAL Top Artists and local stats (Today through All Time, charts, artwork across tabs, Import/Export/Clear).
- **Offline mode:** Download albums, playlists, and mixes in the background; toggle **Settings > Downloads > Offline mode** for zero-network playback.

## Bit-perfect audio and Equalizer

- **Bit-perfect (`Settings > Playback > Audio quality`):** Exclusive output (WASAPI on Windows, ALSA `hw:` on Linux) at native sample rate and bit depth, bypassing EQ, normalisation, and crossfade. **Release the device when paused** is on by default.
- **Equalizer (`Settings > Playback > Equalizer`):** 10-band graphic or 20-band parametric EQ, Equalizer APO / AutoEQ import/export, **Find your headphones**, automatic preamp, and BS2B headphone crossfeed.

## Lyrics

Press `L` or click the microphone button for synced lyrics. Click lines to seek, click **Follow** to resume auto-scroll, or expand to full-screen (`Esc` exits).

| Dark theme | Light theme |
| --- | --- |
| ![Full-screen lyrics with the dark player bar]({{ '/assets/images/lyrics-fullscreen-dark.png' | relative_url }}) | ![Full-screen lyrics with the light player bar]({{ '/assets/images/lyrics-fullscreen-light.png' | relative_url }}) |

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` / `M` / `B` | Play/pause / mute / favourite |
| `Ctrl+Left` / `Right` / `Shift+Left` / `Right` | Prev/next / seek 10 s |
| `Ctrl+Up` / `Down` | Volume |
| `S` or `Ctrl+S` / `R` | Shuffle / repeat |
| `Q` / `L` / `Ctrl+Shift+M` / `F11` | Queue / lyrics / Compact / fullscreen |
| `Ctrl+F` or `/` / `Ctrl+B` / `Alt+Left` / `Right` | Search / sidebar / back & forward |
| `Ctrl+H` / `Ctrl+L` / `Ctrl+Shift+A` / `B` | Home / Tracks / playing artist / album |
| `Ctrl+A` / `C` / `X` / `V` / `Delete` | Select / copy / cut / paste / remove |
| `Ctrl+,` / `Ctrl+/` or `?` / `Esc` | Settings / shortcuts / close |
| `Ctrl+W` / `Ctrl+Q` | Close window / quit |

## CLI and updates

```sh
tidalfast play-pause | play | pause | next | previous | mute | like | show
tidalfast seek 15 | seek -- -15 | seek-to 90 | volume 40 | volume-up | volume-down
tidalfast shuffle [on|off] | repeat [off|context|track] | now-playing [--raw]
tidalfast play-uri tidal:playlist:<id> | play-search [--kind artist] <words>
```

Pass any TIDAL URL or `tidal:` URI to open it in the running window (Linux also supports MPRIS via `playerctl --player=tidalfast`).

Installers, portable archives, writable AppImages, and macOS `.app` bundles self-update with Ed25519 + SHA-256 verification (**Settings > About > Updates**: Stable, Beta, Dev). Package-managed installs update through their package manager.
