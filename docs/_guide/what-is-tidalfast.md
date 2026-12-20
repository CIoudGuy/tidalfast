---
redirect_from: /what-is-fastpotify/
title: What is Tidalfast?
description: What Tidalfast offers, what you need to use it, and its current limits.
nav_order: 0
---

## Why Tidalfast

**TIDAL, native and fast.** Tidalfast is a lightweight TIDAL client for
Linux and Windows, written in Rust. It plays your TIDAL music on your
computer without a browser engine inside, so it starts in well under a second
and stays light on memory and CPU.

Your favourites, playlists, and library stay on your TIDAL account.

**You need a TIDAL subscription.** Tidalfast signs in to your own account and
plays what that account is allowed to play.

<div class="tf-doc-shot">
  <img class="VPImage dark" src="{{ '/assets/images/readme-home-dark.jpg' | relative_url }}" alt="Tidalfast Home in dark mode with the playlist library, recommendations, queue, and player visible" width="1600" height="1000">
  <img class="VPImage light" src="{{ '/assets/images/readme-home-light.jpg' | relative_url }}" alt="Tidalfast Home in light mode with the playlist library, recommendations, queue, and player visible" width="1600" height="1000">
</div>

## What it does

- **Fast local playback.** Lossless (16-bit FLAC) by default, with AAC as an
  option, and Max (24-bit hi-res) when you use **Log in with Max** and TIDAL
  has the master. Songs start as the first audio arrives, skips do not wait
  for fades, and the next track preloads early. Switch quality straight from
  the player bar or Settings.
- **Bit-perfect output and equalizer.** Optional exclusive mode (WASAPI on
  Windows, ALSA hardware output on Linux) sends each track to your DAC at its
  own sample rate and bit depth. Shared output includes ReplayGain volume
  normalisation, headphone crossfeed, and a graphic and parametric equalizer.
- **Music videos and Picture-in-Picture.** Play unprotected TIDAL music videos
  up to 1080p mixed into your queue, inside Compact mode (`Ctrl+Shift+M`), or
  in a resizable PiP window, with video sorting and filtering in My Collection.
- **Library and search.** Browse Home, Explore, Feed, favourites, playlists,
  albums, artists, videos, and **Mixes & Radio**. Create, edit, and reorder
  your playlists, or open song, album, playlist, and artist radio pages.
- **Now playing, lyrics, and Compact mode.** Click the player bar for a big
  cover with similar tracks, credits, and synced or full-screen lyrics (`L`),
  switch to Compact mode (`Ctrl+Shift+M`), or toggle window fullscreen (`F11`).
- **Offline downloads.** Download albums, playlists, and mixes, and turn on
  Offline mode to play only your downloads with zero network requests. When a
  connection drops, the playing song waits and resumes once you are back online.
- **TIDAL Upload and My Activity.** Upload your own music, edit your releases,
  and view your monthly top artists from TIDAL alongside local listening stats.
- **TidaLuna plugins.** Optional TidaLuna plugin support, off until you turn on
  **Enable TidaLuna plugins** in **Settings > Plugins (TidaLuna)**. Heavy
  plugin workers run on background threads, risky actions ask first with
  per-plugin permission prompts, and there are no built-in plugins.
- **Background playback, themes, and languages.** Closing the window can keep
  music playing from the system tray with media key controls. Pick Dark, Light,
  or Follow system, add any of 51 plugin themes when plugins are on, and use
  the interface in 16 languages.

## What it does not do

- It needs a TIDAL subscription. It does not unlock features your plan lacks.
- It plays only streams TIDAL delivers unencrypted. It never decrypts
  protected streams such as Dolby Atmos. Downloads are offline copies kept
  inside Tidalfast, not exported files; a plugin can save songs as files only
  after you explicitly allow it.
- It does not control other devices: music plays on the computer running
  Tidalfast.
- No podcasts or social features. Music videos play only when TIDAL serves
  them unprotected.
- Tidalfast is **unofficial**. Changes at TIDAL can temporarily break features
  until Tidalfast is updated.

Bug reports should include `tidalfast.log`, `panic.log` after a crash, and
steps to reproduce the problem. See the
[issue form](https://github.com/CIoudGuy/tidalfast/issues/new/choose).

## Prior art

Tidalfast is written in Rust, with [egui](https://www.egui.rs) and
[fastframe](https://fastframe.dev) for its interface, based on
[Spotifast](https://github.com/crmne/spotifast). Its plugin support follows
[TidaLuna](https://github.com/Inrixia/TidaLuna).

Tidalfast is an independent project, not affiliated with or endorsed by
TIDAL. TIDAL is a trademark of its owner.
