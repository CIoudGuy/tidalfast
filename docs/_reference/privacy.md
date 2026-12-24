---
title: Privacy
description: What Tidalfast stores locally, which external services it contacts, and what it never collects.
nav_order: 4
---

Tidalfast runs locally on your computer with no Tidalfast account, no telemetry, no analytics, and no ads.

## Stored locally

- **Credentials:** TIDAL OAuth tokens, manual proxy passwords, optional Last.fm secret/session key, and optional ListenBrainz tokens stay in your OS credential store (Windows Credential Manager or Linux Secret Service).
- **Settings and state:** preferences (`settings.json`), session queue (`session.json`), history (`history.json`), and local listening log (`listens.jsonl`) stay on disk and are never sent to Tidalfast's author.
- **Caches and logs:** audio, artwork, lyrics, and library metadata caches can be deleted anytime. `tidalfast.log` never contains credentials. Signing out deletes your TIDAL grant and account-scoped library caches.

See [Settings & Files]({{ '/settings-and-files/' | relative_url }}) for exact folder paths.

## External services

Tidalfast only contacts the services below:

- **TIDAL (`*.tidal.com`):** sign-in, catalog, library, artwork, and audio/video streams under your TIDAL account.
- **TIDAL play log (`ec.tidal.com`, on by default):** reports listens to TIDAL for your history, My Activity, and recommendations. Turn off **Report plays to TIDAL** in Settings to disable it.
- **Last.fm and ListenBrainz (optional, off by default):** only when enabled and connected under **Settings > Playback > Scrobbling**, Tidalfast sends Now Playing, scrobbles, and optional liked-track status to `ws.audioscrobbler.com` or `api.listenbrainz.org` (or your configured ListenBrainz-compatible server). Nothing is sent while off or in Offline mode.
- **LRCLIB (`lrclib.net`):** queried only when you open lyrics and TIDAL has none, sending only artist, title, album, and duration.
- **Cisco OpenH264 (Linux, one-time):** if no system/Flatpak OpenH264 library is installed and you play animated covers or music videos, Tidalfast downloads Cisco's verified binary once from `ciscobinary.openh264.org`.
- **AutoEQ (on request):** downloaded from `raw.githubusercontent.com` only when you click **Find your headphones** in the Equalizer.
- **Update host (`files.devalt.cloud`):** builds with self-updates check about once a day for signed releases (can be disabled in Settings). Requests include `X-Client` (`windows`, `linux`, or `macos`) and a random per-install `X-Install-Id` (stored as `install-id`, hashed server-side to count active installs). Opt out with `"anonymous_install_id": false` in `settings.json` or `TIDALFAST_NO_INSTALL_ID=1`. No TIDAL data is ever sent.
- **TidaLuna plugins (optional, off by default):** installed plugins only run if you turn on **Enable TidaLuna plugins** and may contact their own services. Sensitive capabilities require your explicit permission prompt.

## This website

This website uses no cookies and no analytics. Questions or bug reports can be opened on [GitHub](https://github.com/CIoudGuy/tidalfast/issues).
