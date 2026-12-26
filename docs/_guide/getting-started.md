---
title: Getting Started
description: Install Tidalfast, sign in to TIDAL, and start listening.
nav_order: 2
---

## 1. Install and sign in

Download Tidalfast from the [Download page]({{ '/download/' | relative_url }}) and sign in:

- **Log in:** browser device code flow, up to **16-bit Lossless FLAC**.
- **Log in with Max:** browser PKCE flow (paste the final redirect URL back into Tidalfast), up to **24-bit Max**.

Your password never touches Tidalfast; tokens live in your OS credential store (Windows Credential Manager, macOS Keychain, or Linux Secret Service).

## 2. Essentials

- **Audio quality:** click the quality pill in the player bar to jump straight to **Settings > Playback**.
- **Seek preview:** hover the seek bar to highlight exact timestamps before clicking.
- **Tray playback:** enable **Keep playing when closed** in Settings (`Ctrl+Q` quits).
- **Shortcuts:** `Space` play/pause, `Ctrl+F` or `/` search, `Q` queue, `L` lyrics, `Ctrl+Shift+M` Compact mode, `F11` fullscreen, `Ctrl+/` all shortcuts.
- **Scrobbling:** enable **Last.fm** or free **ListenBrainz** (including custom servers) under **Settings > Playback > Scrobbling**.
- **Appearance:** switch Dark, Light, Follow system, or any of the 16 bundled languages under **Settings > Appearance**.

## 3. TidaLuna plugins (optional)

Off by default (zero CPU or RAM overhead). Enable **Settings > Plugins (TidaLuna)** to browse stores and 51 themes. Sensitive actions (saving audio, external programs, TIDAL sign-in, local files, exclusive audio) prompt first and can be revoked per plugin.

## 4. Linux fonts and TIDAL links

If CJK or emoji characters show boxes on Linux, install Noto fonts (`noto-fonts`, `noto-fonts-cjk`, `noto-fonts-emoji` on Arch; `fonts-noto`, `fonts-noto-cjk`, `fonts-noto-color-emoji` on Debian/Ubuntu).

![Japanese, Chinese, and Korean titles in a playlist]({{ '/assets/images/scripts.png' | relative_url }})

Register `tidal://` and `tidaluna://` links on Linux:

```sh
xdg-mime default tidalfast.desktop x-scheme-handler/tidal
xdg-mime default tidalfast.desktop x-scheme-handler/tidaluna
```

## Build from source

Requires [Rust](https://rustup.rs) (pinned in `rust-toolchain.toml`):

```sh
cargo install --git https://github.com/CIoudGuy/tidalfast --locked
```

Linux build libraries:

- **Arch:** `sudo pacman -S --needed alsa-lib libpulse libxkbcommon wayland`
- **Debian / Ubuntu:** `sudo apt install libasound2-dev libpulse-dev libxkbcommon-dev libwayland-dev`
- **Fedora:** `sudo dnf install alsa-lib-devel pulseaudio-libs-devel libxkbcommon-devel wayland-devel`
- **Nix:** `nix develop`
