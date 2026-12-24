---
redirect_from: /what-is-fastpotify/
title: What is Tidalfast?
description: What Tidalfast does, what you need, and its boundaries.
nav_order: 0
---

Tidalfast is a native desktop TIDAL client for Linux and Windows, written in Rust with no browser engine inside. It opens in under a second, stays light on RAM and CPU, and uses your own TIDAL subscription.

<div class="tf-doc-shot">
  <img class="VPImage dark" src="{{ '/assets/images/readme-home-dark.jpg' | relative_url }}" alt="Tidalfast Home in dark mode" width="1600" height="1000">
  <img class="VPImage light" src="{{ '/assets/images/readme-home-light.jpg' | relative_url }}" alt="Tidalfast Home in light mode" width="1600" height="1000">
</div>

## Highlights

- **Lossless and Max:** 16-bit FLAC by default, 24-bit Max with **Log in with Max**, instant streaming starts, and preloaded skips.
- **Bit-perfect output and EQ:** optional WASAPI (Windows) and ALSA (Linux) exclusive mode, ReplayGain, crossfeed, and graphic/parametric EQ.
- **Native scrobbling:** built-in Last.fm and free ListenBrainz (including self-hosted servers) with Now Playing, loved-track sync, tag cleanup, and an offline queue.
- **Music videos and Compact mode:** up to 1080p in your queue, Compact mode (`Ctrl+Shift+M`), fullscreen (`F11`), or resizable PiP.
- **Library, Upload, and Activity:** Home, Explore, Feed, Collection, playlist editing, lyrics, credits, TIDAL Upload, and My Activity.
- **Offline mode:** download albums, playlists, and mixes, and play offline with zero network requests.
- **TidaLuna plugins and themes:** optional runtime (off by default, zero idle overhead), 51 catalogue themes, background workers, and per-plugin permissions.
- **Desktop integration:** system tray playback, media keys, 16 languages, Dark/Light/System themes.

## Boundaries

- Requires an active TIDAL subscription.
- Plays unencrypted streams only (no Dolby Atmos or DRM decryption).
- Plays locally on this computer (no remote-device control or podcasts).
- Unofficial client; TIDAL API changes can temporarily affect features.

Report bugs on [GitHub Issues](https://github.com/CIoudGuy/tidalfast/issues/new/choose) with `tidalfast.log` (and `panic.log` after a crash).

## Prior art

Written in Rust with [egui](https://www.egui.rs) and [fastframe](https://fastframe.dev), based on [Spotifast](https://github.com/crmne/spotifast), with plugin support following [TidaLuna](https://github.com/Inrixia/TidaLuna).

Tidalfast is an independent project, not affiliated with or endorsed by TIDAL. TIDAL is a trademark of its owner.
