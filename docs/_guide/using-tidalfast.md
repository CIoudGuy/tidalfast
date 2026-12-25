---
redirect_from: /using-fastpotify/
title: Everyday Use
description: Playback, scrobbling, offline listening, lyrics, equalizer, bit-perfect audio, shortcuts, and CLI control.
nav_order: 3
---

## Player bar and playback

- **Quality switcher and highlights.** Click the quality badge in the player bar to switch between **Low**, **High**, **Lossless**, and **Max** on the fly. Playing songs, queue items, sidebar playlists, and quality controls follow the active stream quality (gold for Max, cyan/teal for Lossless, plain text for High/Low), matching TIDAL desktop.
- **Seek preview.** Hover along the seek bar to preview timestamps before clicking.
- **Now Playing.** Click the track info or an empty area of the player bar to slide up the Now Playing view with large cover art, **Similar tracks**, **Credits**, and **Lyrics** tabs. Press `Esc` to close it.
- **Play vs Shuffle.** **Play** starts from the first available song (with Shuffle off). **Shuffle** starts a fresh shuffled run. Double-clicking a row starts immediately at that row without waiting for earlier pages of a long playlist to load.
- **Volume and normalisation.** Enable **Volume normalisation** in Settings to apply TIDAL's ReplayGain loudness levelling.

## Scrobbling (Last.fm and ListenBrainz)

Open **Settings > Playback > Scrobbling** to connect either or both services (both are off by default):

- **Last.fm.** Enter your Last.fm API key and shared secret, save, and click **Connect** to authorize in your browser.
- **ListenBrainz (free).** Paste your ListenBrainz user token (or point to a custom ListenBrainz-compatible server such as Maloja or Koito) and click **Connect**.
- **Shared options.** Configure Now Playing updates, Love/Unlove sync with TIDAL Favourites, scrobble threshold (50% to 95%, capped at 4 minutes), primary vs all artists, stripping remaster/deluxe or `feat.` tags, and optional music video scrobbling. Failed scrobbles queue locally on disk and retry automatically when you come back online.
- **External scrobblers.** Tidalfast publishes full metadata and playback position through Windows SMTC and Linux MPRIS so external tools like Pano Scrobbler or `rescrobbled` work out of the box.

## Music videos, Compact mode, and Fullscreen

- **Music videos.** Play unprotected TIDAL music videos up to 1080p right in your queue, or browse and filter them under **My Collection > Videos**.
- **Compact mode (`Ctrl+Shift+M`).** Shrinks Tidalfast into a floating player window for music and videos, remembering its size and position.
- **Picture-in-Picture.** Pop a playing video into a resizable floating window while browsing your library.
- **Fullscreen (`F11`).** Toggles window fullscreen; press `F11` or `Esc` to exit.

## Playlists, drag-and-drop, and library

- **Multi-select.** Use `Ctrl`-click, `Shift`-click, `Shift+Up`/`Shift+Down`, or `Ctrl+A` to select songs.
- **Copy, cut, paste.** `Ctrl+C` copies TIDAL track links, `Ctrl+V` appends links into an editable playlist, and `Ctrl+X` moves them. `Delete` removes selected songs from an editable playlist.
- **Drag-and-drop.** Drag songs from any list, the queue, or the player bar onto a sidebar playlist, Favourites, or directly into an open editable playlist. Hold near the top or bottom edge to auto-scroll while dragging.
- **Sidebar and shelves.** Double-click a sidebar item to play it right away. Hold `Shift` while scrolling the mouse wheel to scroll horizontal shelves. Middle-click any list to autoscroll (automatic on Windows; enable under **Settings > Appearance** on Linux).
- **Credits and recommendations.** Open **Credits** on any album for full contributor roles and album reviews. Editable playlists show **Recommended songs** at the bottom.
- **Upload and My Activity.** Drop audio files on **Upload** to manage your TIDAL uploads, and check **My Activity** for scrollable monthly TIDAL Top Artists plus local listening stats (Today through All Time ranges, interactive charts, artwork across every tab, and Import/Export/Clear history tools).

## Offline downloads and Offline mode

Download albums, playlists, and mixes for offline listening. Downloads run in the background, resume across restarts, and follow playlist updates. Turn on **Offline mode** under **Settings > Downloads** to play only downloaded tracks with zero network requests.

## Bit-perfect audio and Equalizer

- **Bit-perfect (exclusive mode).** Under **Settings > Playback > Audio quality**, send each track directly to your DAC at its native sample rate and bit depth (WASAPI exclusive on Windows, ALSA `hw:` on Linux). The equalizer, normalisation, and crossfade are bypassed while active. **Release the device when paused** (on by default) frees the DAC for other apps during pauses.
- **Equalizer.** Under **Settings > Playback > Equalizer**, choose between a 10-band graphic EQ and a 20-band parametric EQ, save presets, import or export Equalizer APO / AutoEQ profiles, search headphones with **Find your headphones**, enable **Automatic** preamp, or turn on Bauer BS2B **Headphone crossfeed**.

## Lyrics

Click the microphone button in the player bar or press `L` to open synced lyrics. Click any line to jump to it, or scroll manually and click **Follow** to resume auto-scrolling. Use the expand button for full-screen lyrics (`Esc` to exit).

| Dark theme | Light theme |
| --- | --- |
| ![Full-screen lyrics with the dark player bar]({{ '/assets/images/lyrics-fullscreen-dark.png' | relative_url }}) | ![Full-screen lyrics with the light player bar]({{ '/assets/images/lyrics-fullscreen-light.png' | relative_url }}) |

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play or pause |
| `Ctrl+Left` / `Ctrl+Right` | Previous or next track |
| `Shift+Left` / `Shift+Right` | Seek 10 seconds |
| `Ctrl+Up` / `Ctrl+Down` | Volume up or down |
| `M` | Mute or unmute |
| `B` | Add or remove playing track from Favourites |
| `S` or `Ctrl+S` / `R` | Toggle shuffle / cycle repeat |
| `Q` or `Ctrl+Shift+Q` | Toggle queue panel |
| `L` | Toggle lyrics panel |
| `Ctrl+Shift+M` | Toggle Compact mode |
| `F11` | Toggle fullscreen |
| `Esc` | Close popups, panels, Now Playing, or fullscreen |
| `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Select all / copy / cut / paste track links |
| `Delete` | Remove selected tracks from an editable playlist |
| `Ctrl+F` or `/` | Focus search |
| `Ctrl+B` | Toggle sidebar |
| `Alt+Left` / `Alt+Right` | Back or forward |
| `Ctrl+H` / `Ctrl+L` | Home / My Collection Tracks |
| `Ctrl+Shift+A` / `Ctrl+Shift+B` | Open playing artist / album |
| `Ctrl+,` | Open Settings |
| `Ctrl+/` or `?` | Show all shortcuts |
| `Ctrl+W` / `Ctrl+Q` | Close window / quit |

## Command-line control

Run `tidalfast` commands to control the running instance on Linux and Windows:

```sh
tidalfast play-pause          tidalfast volume 40
tidalfast play                tidalfast volume-up [percent]
tidalfast pause               tidalfast volume-down [percent]
tidalfast next                tidalfast mute
tidalfast previous            tidalfast shuffle [on|off]
tidalfast seek 15             tidalfast repeat [off|context|track]
tidalfast seek -- -15         tidalfast like
tidalfast seek-to 90          tidalfast play-uri tidal:playlist:<id>
tidalfast show                tidalfast now-playing [--raw]
tidalfast play-search <words> tidalfast play-search --kind artist <name>
```

Passing a TIDAL URL or `tidal:` URI opens it in the running window. On Linux, Tidalfast also exposes MPRIS (`playerctl --player=tidalfast play-pause`).

## Updates and tray controls

Windows installers, portable archives, and writable Linux AppImages self-update in place with Ed25519 signature and SHA-256 verification. Choose **Stable**, **Beta**, or **Dev** under **Settings > About > Updates**; restarts always wait for your click. Package-managed builds (Flatpak, apt, dnf, pacman, Nix, Cargo) update through their package manager.

On Windows, hovering the taskbar button gives direct **Previous**, **Play/Pause**, and **Next** controls. Enabling **Keep playing when closed** keeps music running in the system tray when you close the window.
