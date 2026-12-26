---
title: What is Tidalfast?
description: What Tidalfast does, what you need, and its boundaries.
nav_order: 0
---

Tidalfast is a native desktop TIDAL client for Windows, Linux, and macOS, written in Rust with no browser engine. It starts in under a second, stays light on RAM and CPU, and uses your own TIDAL subscription.

<div class="tf-doc-shot">
  <img class="VPImage dark" src="{{ '/assets/images/readme-home-dark.jpg' | relative_url }}" alt="Tidalfast Home in dark mode" width="1600" height="1000">
  <img class="VPImage light" src="{{ '/assets/images/readme-home-light.jpg' | relative_url }}" alt="Tidalfast Home in light mode" width="1600" height="1000">
</div>

## Highlights

- **Lossless and Max:** 16-bit FLAC by default, 24-bit Max via **Log in with Max**, instant starts, and preloaded skips.
- **Bit-perfect and EQ:** WASAPI/ALSA exclusive mode, ReplayGain, BS2B crossfeed, and graphic/parametric EQ.
- **Native scrobbling:** Last.fm and free ListenBrainz (plus custom servers) with love sync and offline retry queue.
- **Videos and modes:** Up to 1080p in the queue, Compact mode (`Ctrl+Shift+M`), fullscreen (`F11`), and resizable PiP.
- **Library, Upload, Activity:** Home, Explore, Feed, Collection, synced lyrics, album credits, TIDAL Upload, and My Activity.
- **Offline mode:** Background downloads and zero-network offline playback.
- **TidaLuna plugins:** Optional runtime (off by default, zero overhead), 51 themes, and per-plugin permissions.
- **Cross-platform:** Native x86_64 and ARM64 builds, system tray, media keys, and 16 languages.

## Boundaries

- Requires an active TIDAL subscription.
- Plays unencrypted streams only (no Dolby Atmos or DRM decryption).
- Plays locally on this device (no remote-device control or podcasts).
- Unofficial client; TIDAL API changes can temporarily affect features.

Report bugs on [GitHub Issues](https://github.com/CIoudGuy/tidalfast/issues/new/choose) with `tidalfast.log` (and `panic.log` after crashes).

## Prior art

Written in Rust with [egui](https://www.egui.rs) and [fastframe](https://fastframe.dev), based on [Spotifast](https://github.com/crmne/spotifast), with plugin support following [TidaLuna](https://github.com/Inrixia/TidaLuna). Not affiliated with or endorsed by TIDAL.
