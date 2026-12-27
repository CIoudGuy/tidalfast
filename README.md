<div align="center">

<img src="packaging/icons/tidalfast.svg" width="112" alt="Tidalfast icon">

# Tidalfast

**A native desktop client for TIDAL. Written in Rust, no browser inside.**

[![Latest release](https://img.shields.io/github/v/release/CIoudGuy/tidalfast?style=flat-square&label=release&labelColor=000000&color=33ffee)](https://github.com/CIoudGuy/tidalfast/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/CIoudGuy/tidalfast/total?style=flat-square&labelColor=000000&color=33ffee)](https://github.com/CIoudGuy/tidalfast/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-33ffee?style=flat-square&labelColor=000000)](LICENSE)
[![Platforms: Windows, Linux, and macOS](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-33ffee?style=flat-square&labelColor=000000)](#install)
[![Written in Rust](https://img.shields.io/badge/Rust-33ffee?style=flat-square&logo=rust&logoColor=ffffff&labelColor=000000)](https://www.rust-lang.org)

[Install](#install) · [Features](#features) · [Screenshots](#screenshots) · [Plugins](#tidaluna-plugins) · [FAQ](#faq) · [Build](#build-from-source) · [Credits](#credits)

<br>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/images/readme-home-light.jpg">
  <img src="docs/assets/images/readme-home-dark.jpg" alt="Tidalfast Home with library, recommendations, and player bar" width="900">
</picture>

**[▶ Watch the trailer](https://github.com/CIoudGuy/tidalfast/releases/download/v1.0.0/tidalfast-1.0.0-trailer.mp4)**

</div>

## Features

<table>
  <tr>
    <td width="33%"><b>Lossless & Max</b><br>Bit-exact 16-bit FLAC and 24-bit Max streams.</td>
    <td width="33%"><b>Bit-perfect output</b><br>Optional WASAPI / ALSA exclusive mode at native rates.</td>
    <td width="33%"><b>Fast & light</b><br>Sub-second start, ~120 MB RAM, near 0% idle CPU.</td>
  </tr>
  <tr>
    <td><b>Native TIDAL UI</b><br>Home, Explore, Feed, Collection, lyrics, credits, similar tracks.</td>
    <td><b>Music videos</b><br>Up to 1080p in queue, Compact mode, or PiP.</td>
    <td><b>Offline mode</b><br>Download albums, playlists, and mixes. Zero network offline.</td>
  </tr>
  <tr>
    <td><b>Studio & Upload</b><br>Studio hub, in-app Profile editing, Upload folders, mic recording, and Insights.</td>
    <td><b>Activity & scrobbling</b><br>My Activity stats, plus native Last.fm and ListenBrainz.</td>
    <td><b>TidaLuna plugins</b><br>Optional runtime (off by default) and 51 catalogue themes.</td>
  </tr>
</table>

<details>
<summary><b>More features</b></summary>

- **Audio:** Adaptive streaming, ReplayGain, graphic/parametric EQ, AutoEQ search, BS2B crossfeed.
- **Scrobbling:** Built-in Last.fm and free ListenBrainz (plus custom servers) with love sync, tag cleanup, and offline queue.
- **Desktop:** Quality-tinted playback highlights, tray playback, media keys, MPRIS/SMTC, launch at login, 16 languages.

</details>

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/assets/images/readme-home-dark.jpg" alt="Home in the dark theme"></td>
    <td width="50%"><img src="docs/assets/images/readme-home-light.jpg" alt="Home in the light theme"></td>
  </tr>
  <tr>
    <td align="center">Dark theme</td>
    <td align="center">Light theme</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/assets/images/readme-now-playing.jpg" alt="Now playing with similar tracks, credits, and lyrics"></td>
    <td width="50%"><img src="docs/assets/images/readme-album-light.jpg" alt="Album page in the light theme"></td>
  </tr>
  <tr>
    <td align="center">Now playing</td>
    <td align="center">Album page</td>
  </tr>
</table>

<sub>Screenshots use Tidalfast's demo mode.</sub>

## Install

Get builds from the **[latest release](https://github.com/CIoudGuy/tidalfast/releases/latest)** or **[download page](https://cioudguy.github.io/tidalfast/download/)**. Requires a TIDAL subscription.

- **Windows 10/11 (`x86_64` and `aarch64` ARM64 for Snapdragon X / NVIDIA N1X):** per-user `-setup.exe` / `.msi` installer (no admin) or portable `.zip`. On SmartScreen warning: **More info > Run anyway**.
- **Linux (`x86_64` and `aarch64` ARM64 for Asahi / ARM laptops):** `.AppImage` (self-updating), `.deb`, `.rpm`, or portable `.tar.gz`. Needs glibc 2.39+ (Ubuntu 24.04, Debian 13, Fedora 41+), ALSA/PulseAudio/PipeWire, and Wayland or X11.
- **macOS (Universal Apple Silicon & Intel, macOS 11+):** `-macos-universal.dmg`. Ad-hoc signed; on first launch use **System Settings > Privacy & Security > Open Anyway**.

## Quick start

1. Click **Log in** (Lossless) or **Log in with Max** (24-bit Max) and approve in your browser.
2. Click the quality pill in the player bar anytime to open **Settings > Playback**.

<details>
<summary><b>Keyboard shortcuts</b></summary>

| Keys | Action |
| --- | --- |
| `Space` / `M` / `B` | Play/pause / mute / favourite |
| `Ctrl+←` / `Ctrl+→` / `Shift+←` / `Shift+→` | Prev/next / seek 10 s |
| `Ctrl+↑` / `Ctrl+↓` | Volume |
| `S` or `Ctrl+S` / `R` | Shuffle / repeat |
| `Q` / `L` / `Ctrl+Shift+M` / `F11` | Queue / lyrics / Compact / fullscreen |
| `Ctrl+F` or `/` / `Ctrl+B` / `Alt+←` / `Alt+→` | Search / sidebar / back & forward |
| `Ctrl+H` / `Ctrl+L` / `Ctrl+Shift+A` / `Ctrl+Shift+B` | Home / Tracks / playing artist / album |
| `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Delete` | Track list selection & playlist edits |
| `Ctrl+,` / `Ctrl+/` / `Esc` / `Ctrl+W` / `Ctrl+Q` | Settings / shortcuts / close / quit |

</details>

## TidaLuna plugins

Off by default (zero overhead). Enable under **Settings > Plugins (TidaLuna)** for plugin stores, 51 themes, and Luna settings import.

- HTTPS-only remote installs; sensitive capabilities (programs, sign-in, OpenAPI, saving audio, local files, global hotkeys, pipes) prompt per plugin.
- Uninstall removes all plugin data; **Reset to defaults** clears settings and permissions. DRM/Atmos streams are never decrypted.

> [!WARNING]
> Plugins share one JavaScript engine, as in TidaLuna. Install only plugins you trust.

Developer guide: [Making plugins for Tidalfast](docs/_guide/making-plugins.md).

## Privacy

No accounts, ads, or analytics. Connects to TIDAL, the update host (version, OS, optional random install ID), and services you enable. See [How it connects](docs/_reference/how-it-connects.md) and [Privacy](docs/_reference/privacy.md).

## FAQ

- **Official?** No. Independent project, not affiliated with TIDAL.
- **Lossless or Max?** **Log in** = 16-bit Lossless; **Log in with Max** = 24-bit Max. No Dolby Atmos.
- **Do plays count?** Yes (toggle in Settings). Music videos count in local stats only.

## Build from source

Requires [Rust](https://rustup.rs) (pinned in `rust-toolchain.toml`):

```sh
git clone https://github.com/CIoudGuy/tidalfast
cd tidalfast
cargo build --release
```

Linux needs ALSA, PulseAudio, xkbcommon, Wayland, and OpenGL dev packages ([Getting Started](docs/_guide/getting-started.md)). Demo mode: `cargo run --features demo -- --demo`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md), [translating](docs/_reference/translating.md), and [SECURITY.md](SECURITY.md).

## Credits

- Based on [Spotifast](https://github.com/crmne/spotifast) (MIT), built on [fastframe](https://github.com/crmne/fastframe), [egui](https://github.com/emilk/egui), [winit](https://github.com/rust-windowing/winit), and [TidaLuna](https://github.com/Inrixia/TidaLuna).
- Fonts: [Hanken Grotesk](https://github.com/marcologous/hanken-grotesk), [Inter](https://github.com/rsms/inter), [Noto Emoji](https://github.com/googlefonts/noto-emoji) (OFL-1.1). Icons: [Lucide](https://lucide.dev) (ISC).
- Turkish translation by Barış Berke Çetin. Runtime OpenH264 by Cisco Systems, Inc. outside Windows. Crates: [THIRD-PARTY.md](THIRD-PARTY.md).

Tidalfast was developed with the help of AI coding tools.

## License

[MIT](LICENSE). TIDAL is a trademark of its owner; Tidalfast is not affiliated with or endorsed by TIDAL.
