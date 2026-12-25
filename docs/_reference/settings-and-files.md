---
title: Settings & Files
description: File paths, credential storage, settings.json reference, and CLI flags.
nav_order: 0
---

## File locations

- **Linux:** config in `~/.config/tidalfast/`, state and logs in `~/.local/state/tidalfast/`, caches in `~/.cache/tidalfast/`.
- **Flatpak:** under `~/.var/app/rocks.tidalfast.Tidalfast/` (`config/`, `.local/state/tidalfast/`, `cache/`).
- **Windows:** config in `%APPDATA%\tidalfast\tidalfast\config`, state and logs in `%LOCALAPPDATA%\tidalfast\tidalfast\data`, caches in `%LOCALAPPDATA%\tidalfast\tidalfast\cache`.

| File / folder | Location | Safe to delete? |
| --- | --- | --- |
| `settings.json` | Config | Yes (resets preferences) |
| TIDAL grant, proxy password, Last.fm & ListenBrainz secrets | OS credential store (`rocks.tidalfast.Tidalfast`) | Use Sign out / Disconnect in Settings |
| `session.json`, `history.json`, `recent_plays.json` | State | Yes |
| `listens.jsonl` | State | Yes (resets local listening stats) |
| `offline/`, `downloads.json`, `download-queue.json` | State | Yes (removes offline downloads) |
| `luna/` | State | Yes (removes installed plugins and storage) |
| `play-reports.json`, `lastfm_queue.json`, `listenbrainz_queue.json` | State | Yes (drops unsent plays/scrobbles) |
| `tidalfast.log`, `panic.log` | State | Always |
| `audio/`, `art/`, `activity-art.json`, `lyrics/`, `playlists/`, `library/`, `home/`, `liked-songs/` | Cache | Always (never signs you out) |

Signing out in Settings deletes the TIDAL grant and all account-scoped library caches (`playlists/`, `library/`, `home/`, `liked-songs/`, `activity-art.json`). Optional Last.fm and ListenBrainz credentials survive TIDAL sign-out until you disconnect them in Settings.

## Credential storage

Sensitive secrets are kept in **Windows Credential Manager** or **Linux Secret Service** (GNOME Keyring / KWallet) under `rocks.tidalfast.Tidalfast`, never in `settings.json` or logs:

- TIDAL OAuth grant
- Manual proxy password
- Last.fm shared secret and session key
- ListenBrainz user token

On Linux, enable and unlock a Secret Service keyring to persist sign-ins across restarts (with no plaintext fallback).

## Key `settings.json` fields

`settings.json` is plain JSON written atomically. Key options:

| Field | Default | Meaning |
| --- | --- | --- |
| `tidal_quality` | `LOSSLESS` | `LOW`, `HIGH`, `LOSSLESS`, or `HI_RES_LOSSLESS` (Max) |
| `adaptive_streaming` | `true` | Step down next track quality on slow connections |
| `bit_perfect` | `false` | Exclusive mode (WASAPI on Windows, ALSA `hw:` on Linux) |
| `release_device_when_paused` | `true` | Free exclusive device during pause |
| `resampler_quality` | `system` | `system` (Same as TIDAL), `standard`, `high`, or `best` |
| `normalisation` / `gapless` / `autoplay` | `false` / `true` / `true` | ReplayGain, gapless playback, autoplay |
| `allow_explicit` / `allow_ai` | `true` / `false` | Filter explicit or AI-labelled tracks |
| `eq_on`, `eq_mode`, `eq_crossfeed`, `eq_per_device` | `false`, `graphic`, `off`, `false` | Graphic/parametric EQ, BS2B crossfeed, per-device profiles |
| `theme` / `language` / `accent_from_art` | `dark` / `system` / `true` | Appearance and language |
| `custom_titlebar` / `keep_playing_when_closed` | `false` / `false` | Custom title bar and close-to-tray behavior |
| `launch_at_login` / `start_minimized` | `false` / `false` | Autostart entry (Windows Run key / Linux autostart `.desktop`) |
| `offline_mode` / `download_quality` / `download_concurrency` | `false` / `""` / `2` | Offline listening and download settings |
| `report_plays` | `true` | Report plays to TIDAL (`ec.tidal.com`) |
| `lastfm_enabled`, `lastfm_api_key` | `false`, `""` | Native Last.fm scrobbling |
| `listenbrainz_enabled`, `listenbrainz_url` | `false`, `""` | Native ListenBrainz (or custom compatible endpoint) scrobbling |
| `lastfm_now_playing`, `lastfm_sync_loved`, `lastfm_scrobble_percent` | `true`, `false`, `50` | Shared scrobble Now Playing, Love sync, and threshold (50 to 95%) |
| `lastfm_all_artists`, `lastfm_clean_tags`, `lastfm_strip_feat`, `lastfm_scrobble_videos` | `false` | Shared scrobble artist/title cleanup and video options |
| `proxy_mode`, `proxy_host`, `proxy_port`, `proxy_username` | `system` | `off`, `system`, `http`, or `socks` |
| `check_for_updates`, `download_updates_automatically`, `update_channel` | `true`, `false`, `stable` | Self-updater (`stable`, `beta`, `dev`) |
| `anonymous_install_id` | `true` | Opt out of `X-Install-Id` on update checks |
| `plugins.luna_enabled` | `false` | Master switch for TidaLuna plugins |

To hide **Made for you** or **Recommended for you** on Home, quit Tidalfast and add to `settings.json`:

```json
"home": {
  "made_for_you": { "visible": false },
  "recommendations": { "visible": false }
}
```

## Command-line options

```sh
tidalfast [OPTIONS] [LINK]
tidalfast <play-pause|play|pause|next|previous|seek|seek-to|volume|...>
```

- `LINK`: opens a `tidal:` URI or `tidal.com` link in the running app.
- `--profile <NAME>` (or `TIDALFAST_PROFILE=<NAME>`): isolated config, cache, credential store, and window slot that runs beside your main profile.
- `--minimized`: starts minimized (used by Launch at login + Start minimized).
- `-v, --verbose`: extra diagnostic logs in `tidalfast.log`.
- `--demo` (requires `--features demo`): runs with sample data and no TIDAL account (`--demo-page`, `--demo-show`, `--demo-language`, `--demo-shot`, `--demo-bench`). Run `tidalfast --help` for the full list.
