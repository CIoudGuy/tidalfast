---
title: Getting Started
description: Install the app, sign in to TIDAL through your browser, and start playing.
nav_order: 2
---

## Install

Choose your system on the [Download page]({{ '/download/' | relative_url }})
and follow its installation steps. Then open **Tidalfast**.

## Sign in

Press **Log in**. Your browser opens TIDAL's verification page with a short
code already filled in. Approve it there and Tidalfast signs in automatically.
This gives up to 16-bit Lossless FLAC, and Tidalfast never sees your TIDAL
password.

For 24-bit hi-res audio, press **Log in with Max** instead. Your browser opens
TIDAL's sign-in page; when it finishes on TIDAL's redirect page, copy that
page's full address and paste it into Tidalfast, then choose **Max** from the
player bar's quality picker or **Settings > Playback**.

Tidalfast remembers your sign-in using your computer's protected storage
(Credential Manager on Windows, Secret Service on Linux), so you normally do
not need to sign in again when you reopen the app.

## Basics

- **Music plays on this computer.** Pick the quality (Low, High, Lossless, or
  Max) directly from the player bar's inline quality picker or in Settings.
- **Hover the seek bar for timestamps.** Moving the pointer along the seek bar
  previews the exact timestamp before you click.
- **Closing the window can keep music playing.** Turn on **Keep playing when
  closed** in Settings to hide to the system tray instead of quitting; reopen
  from the tray icon and quit from the tray menu or `Ctrl+Q`. On Linux,
  including Flatpak, a desktop with a working system tray is required.
- **Artist names are links.** Click a credited artist in the player bar to
  open their page.
- **Common actions have shortcuts.** `Space` plays and pauses, `Ctrl+F` or `/`
  searches, `Q` opens the queue, `L` opens lyrics, `Ctrl+Shift+M` toggles
  Compact mode, and `F11` toggles full screen. `Ctrl+/` shows the full list.
- **Right-click for more actions.** Right-click a song, playlist, album, mix,
  video, or artist to see its menu. Your own playlists include **Edit details**
  and **Delete**. In **Add to playlist**, type a playlist name to find it, or
  choose **New playlist**. If the playlist already contains the song,
  Tidalfast asks before adding another copy.
- **TIDAL links open in Tidalfast.** A `tidal:` link shared from another app
  opens its page, starting Tidalfast if it is not running. `tidalfast <link>`
  does the same from a terminal.

## Plugins

Tidalfast has no built-in plugins. In **Settings > Plugins (TidaLuna)**, the
**Enable TidaLuna plugins** switch (off by default) turns on a runtime that
runs TidaLuna plugins from plugin stores. Turning it off unloads them while
keeping them installed. Heavy plugin workers run on dedicated background
threads so playback and UI scrolling stay responsive. Plugins that depend on
TIDAL's own web code cannot run; the Plugin Store marks plugins that work only
in part or are not supported.

A plugin asks before it runs an external program, connects to a local pipe,
reads your TIDAL sign-in, calls TIDAL's official API as you, saves TIDAL
songs as files, switches exclusive audio output, registers global keyboard
shortcuts (Windows), or plays local files from disk. Each permission is off
until you allow it, prompts show right away with an **Ask again** option, and
**Always allow** grants can be revoked at any time under the plugin's
**Permissions** list. **Reset to defaults** on a plugin's card clears its
settings, saved data, and permissions and starts it fresh. Removing a plugin
deletes everything it left. The **Plugin Store** tab lists the plugin stores,
and the **Themes** tab offers a catalogue of 51 themes.

## Light or dark

Open **Settings > Appearance > Theme** and choose **Dark** (TIDAL's black, the
default), **Light**, or **Follow system**. Follow system matches your
desktop's appearance.

## If song titles show empty boxes

Tidalfast uses your computer's fonts to display titles in different languages.
Windows already includes fonts for most scripts. On Linux, install
`noto-fonts` and `noto-fonts-cjk` (Arch) or `fonts-noto` and `fonts-noto-cjk`
(Debian or Ubuntu) if letters are missing. For colour emoji, install
`noto-fonts-emoji` (Arch) or `fonts-noto-color-emoji` (Debian or Ubuntu).

![Japanese, Chinese, and Korean titles in a playlist]({{ '/assets/images/scripts.png' | relative_url }})

## Choosing the interface language

Tidalfast uses your computer's language when it has a translation for it, and
English otherwise. To pick another language, open **Settings > Appearance >
Language**; the change applies at once. Choose **System** to follow your
computer again. Anything not yet translated appears in English. See
[Translating Tidalfast]({{ '/translating/' | relative_url }}) to help.

## Choosing which app opens TIDAL links

On Windows, choose the app in **Settings > Apps > Default apps**. On Linux,
after installing the current app launcher:

```sh
xdg-mime default tidalfast.desktop x-scheme-handler/tidal
xdg-mime default tidalfast.desktop x-scheme-handler/tidaluna
```

## Build from source

Build the single binary with Rust (pinned in `rust-toolchain.toml`):

```bash
cargo install --git https://github.com/CIoudGuy/tidalfast --locked
```

On Linux, you need the development packages for ALSA, PulseAudio or
PipeWire, and the windowing libraries. Nothing else is needed. A plain
`cargo build --release` works on Linux and Windows. On Arch:

```bash
sudo pacman -S --needed alsa-lib libpulse libxkbcommon wayland
```

On Debian or Ubuntu:

```bash
sudo apt install libasound2-dev libpulse-dev libxkbcommon-dev libwayland-dev
```

On Fedora:

```bash
sudo dnf install alsa-lib-devel pulseaudio-libs-devel libxkbcommon-devel \
  wayland-devel
```

With [Nix](https://nixos.org), `nix develop` in a checkout provides all of it,
along with the exact toolchain `rust-toolchain.toml` pins.
