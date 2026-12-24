---
title: Getting Started
description: Install Tidalfast, sign in to TIDAL, and start listening.
nav_order: 2
---

## 1. Install and sign in

Download Tidalfast from the [Download page]({{ '/download/' | relative_url }}) and open it:

- **Log in:** opens TIDAL in your browser with a code filled in. Gives up to **16-bit Lossless FLAC**.
- **Log in with Max:** opens TIDAL sign-in; paste the final redirect URL back into Tidalfast to unlock **24-bit Max** audio.

Your password never touches Tidalfast. Sign-ins stay in your OS credential store (Windows Credential Manager or Linux Secret Service).

## 2. Quick basics

- **Audio quality:** click the quality badge in the player bar (Low, High, Lossless, Max).
- **Seek preview:** hover the seek bar for exact timestamps.
- **Tray playback:** enable **Keep playing when closed** in Settings to keep music running when the window closes (`Ctrl+Q` quits).
- **Shortcuts:** `Space` play/pause, `Ctrl+F` or `/` search, `Q` queue, `L` lyrics, `Ctrl+Shift+M` Compact mode, `F11` fullscreen, `Ctrl+/` all shortcuts.
- **Scrobbling:** turn on **Last.fm** or free **ListenBrainz** (including custom servers) under **Settings > Playback > Scrobbling**.
- **Themes and language:** change Dark, Light, Follow system, or language (16 bundled) under **Settings > Appearance**.

## 3. TidaLuna plugins (optional)

Off by default (zero CPU or RAM cost). Turn on **Enable TidaLuna plugins** under **Settings > Plugins (TidaLuna)** to browse plugin stores and 51 catalogue themes.

- Heavy plugin workers run on background threads so playback and scrolling stay smooth.
- Sensitive actions (saving songs, external programs, TIDAL sign-in, local files, exclusive audio) ask first and can be revoked per plugin.
- Removing a plugin deletes its files, models, and settings.

## 4. Missing fonts or TIDAL links

If CJK or emoji characters show empty boxes on Linux, install Noto fonts (`noto-fonts`, `noto-fonts-cjk`, `noto-fonts-emoji` on Arch; `fonts-noto`, `fonts-noto-cjk`, `fonts-noto-color-emoji` on Debian/Ubuntu).

![Japanese, Chinese, and Korean titles in a playlist]({{ '/assets/images/scripts.png' | relative_url }})

To make Tidalfast handle `tidal://` links on Linux:

```sh
xdg-mime default tidalfast.desktop x-scheme-handler/tidal
xdg-mime default tidalfast.desktop x-scheme-handler/tidaluna
```

## Build from source

Requires [Rust](https://rustup.rs) (version pinned in `rust-toolchain.toml`):

```sh
cargo install --git https://github.com/CIoudGuy/tidalfast --locked
```

Linux build packages:

- **Arch:** `sudo pacman -S --needed alsa-lib libpulse libxkbcommon wayland`
- **Debian / Ubuntu:** `sudo apt install libasound2-dev libpulse-dev libxkbcommon-dev libwayland-dev`
- **Fedora:** `sudo dnf install alsa-lib-devel pulseaudio-libs-devel libxkbcommon-devel wayland-devel`
- **Nix:** `nix develop`
