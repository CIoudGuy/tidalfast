---
title: Privacy
description: Local storage, external hosts, and opt-outs.
nav_order: 4
---

Tidalfast has no accounts, ads, telemetry, or analytics.

## Local data

- **Credentials:** TIDAL OAuth tokens, manual proxy password, Last.fm secret/session key, and ListenBrainz token live in Windows Credential Manager, macOS Keychain, or Linux Secret Service.
- **Settings and state:** `settings.json`, `session.json`, `history.json`, and `listens.jsonl` stay on disk.
- **Caches and logs:** safely deletable anytime. `tidalfast.log` never contains credentials. Signing out removes the TIDAL grant and account-scoped library caches.

See [Settings & Files]({{ '/settings-and-files/' | relative_url }}) for paths.

## External hosts

- **TIDAL (`*.tidal.com`):** sign-in, catalog, library, artwork, and streams.
- **TIDAL play log (`ec.tidal.com`, on by default):** reports plays for TIDAL history and My Activity; disable via **Report plays to TIDAL** in Settings.
- **Last.fm / ListenBrainz (off by default):** contacts `ws.audioscrobbler.com` or `api.listenbrainz.org` (or your custom server) only when enabled under **Settings > Playback > Scrobbling** and online.
- **LRCLIB (`lrclib.net`):** queried only when opening lyrics that TIDAL lacks (sends artist, title, album, duration).
- **Cisco OpenH264 (Linux/macOS, one-time):** downloads Cisco's SHA-256 verified binary from `ciscobinary.openh264.org` only if no local OpenH264 is installed when playing animated covers or videos.
- **AutoEQ (on request):** fetches from `raw.githubusercontent.com` only when clicking **Find your headphones** in Equalizer.
- **Update host (`files.devalt.cloud`):** daily signed update checks (can be disabled). Sends `X-Client` (`windows`/`linux`/`macos`) and random per-install `X-Install-Id` (opt out via `"anonymous_install_id": false` or `TIDALFAST_NO_INSTALL_ID=1`). Never sends TIDAL data.
- **TidaLuna plugins (off by default):** run only when enabled; sensitive capabilities require explicit approval.

This website uses no cookies or analytics. Report issues on [GitHub](https://github.com/CIoudGuy/tidalfast/issues).
