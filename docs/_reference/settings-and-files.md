---
title: Settings & Files
description: File paths, credential storage, settings.json keys, and CLI options.
nav_order: 0
---

## File locations

- **Windows:** config `%APPDATA%\tidalfast\tidalfast\config`, state/logs `%LOCALAPPDATA%\tidalfast\tidalfast\data`, cache `%LOCALAPPDATA%\tidalfast\tidalfast\cache`.
- **Linux:** config `~/.config/tidalfast/`, state/logs `~/.local/state/tidalfast/`, cache `~/.cache/tidalfast/`.
- **Flatpak:** `~/.var/app/rocks.tidalfast.Tidalfast/` (`config/`, `.local/state/tidalfast/`, `cache/`).
- **macOS:** config/state `~/Library/Application Support/rocks.tidalfast.Tidalfast/`, cache `~/Library/Caches/rocks.tidalfast.Tidalfast/`.

| File / folder | Location | Safe to delete? |
| --- | --- | --- |
| `settings.json` | Config | Yes (resets preferences). A file that is not readable JSON is kept as `settings.unreadable.json` before defaults are used |
| `themes/` | Config | Yes (removes saved and imported themes). `before-update/` in it keeps an imported theme as it was before a new version of Tidalfast converted it again |
| TIDAL grant, proxy password, Last.fm & ListenBrainz secrets | OS credential store (`rocks.tidalfast.Tidalfast`) | Use Sign out / Disconnect in Settings |
| `session.json`, `history.json`, `recent_plays.json` | State | Yes |
| `listens.jsonl` | State | Yes (resets local stats) |
| `offline/`, `downloads.json`, `download-queue.json` | State | Yes (removes downloads) |
| `luna/` | State | Yes (removes plugins and data) |
| `play-reports.json`, `lastfm_queue.json`, `listenbrainz_queue.json` | State | Yes (drops unsent queues) |
| `tidalfast.log`, `panic.log` | State | Always |
| `audio/`, `art/`, `activity-art.json`, `lyrics/`, `playlists/`, `library/`, `home/`, `liked-songs/` | Cache | Always (keeps sign-in) |

Signing out removes the TIDAL grant and account-scoped caches (`playlists/`, `library/`, `home/`, `liked-songs/`, `activity-art.json`). Last.fm and ListenBrainz credentials remain until disconnected.

## Key `settings.json` fields

`settings.json` is atomic plain JSON:

| Field | Default | Meaning |
| --- | --- | --- |
| `tidal_quality` | `LOSSLESS` | `LOW`, `HIGH`, `LOSSLESS`, or `HI_RES_LOSSLESS` (Max) |
| `adaptive_streaming` | `true` | Step down next track quality on slow networks |
| `bit_perfect` / `release_device_when_paused` | `false` / `true` | Exclusive mode (WASAPI / ALSA `hw:`) and pause release |
| `resampler_quality` | `system` | `system`, `standard`, `high`, or `best` |
| `normalisation` / `gapless` / `autoplay` | `false` / `true` / `true` | ReplayGain, gapless playback, autoplay |
| `allow_explicit` / `allow_ai` | `true` / `false` | Filter explicit or AI-labelled tracks |
| `alphanumeric_keys` | `true` | Display track keys in Camelot alphanumeric format |
| `eq_on`, `eq_mode`, `eq_crossfeed`, `eq_per_device` | `false`, `graphic`, `off`, `false` | EQ, BS2B crossfeed, per-device profiles |
| `theme` / `language` / `accent_from_art` | `dark` / `system` / `true` | Appearance and language |
| `custom_titlebar` / `keep_playing_when_closed` | `false` / `false` | Custom title bar and tray behaviour |
| `launch_at_login` / `start_minimized` | `false` / `false` | Autostart and minimized launch |
| `offline_mode` / `download_quality` / `download_concurrency` | `false` / `""` / `2` | Offline playback and downloads |
| `report_plays` | `true` | Report listens to TIDAL (`ec.tidal.com`) |
| `lastfm_enabled`, `lastfm_api_key` | `false`, `""` | Native Last.fm scrobbling |
| `listenbrainz_enabled`, `listenbrainz_url` | `false`, `""` | Native ListenBrainz (or custom server) scrobbling |
| `lastfm_now_playing`, `lastfm_sync_loved`, `lastfm_scrobble_percent` | `true`, `false`, `50` | Shared scrobble Now Playing, love sync, and threshold (50 to 95%) |
| `lastfm_all_artists`, `lastfm_clean_tags`, `lastfm_strip_feat`, `lastfm_scrobble_videos` | `false` | Shared scrobble formatting and video options |
| `proxy_mode`, `proxy_host`, `proxy_port`, `proxy_username` | `system` | `off`, `system`, `http`, or `socks` |
| `check_for_updates`, `download_updates_automatically`, `update_channel` | `true`, `false`, `stable` | Self-updater (`stable`, `beta`, `dev`) |
| `anonymous_install_id` | `true` | Opt out of `X-Install-Id` on update checks |
| `plugins.luna_enabled` | `false` | TidaLuna plugins master toggle |

Hide Home sections by adding to `settings.json` while closed:

```json
"home": { "made_for_you": { "visible": false }, "recommendations": { "visible": false } }
```

## CLI options

- `tidalfast [LINK]` opens a `tidal:` URI or `tidal.com` URL in the running window.
- `--profile <NAME>` (or `TIDALFAST_PROFILE`): isolated config, cache, keyring, and instance slot.
- `--minimized`: start minimized; `-v, --verbose`: verbose logging.
- `--demo` (requires `--features demo`): run with sample data (`--demo-page`, `--demo-show`, `--demo-language`, `--demo-shot`, `--demo-bench`). Run `tidalfast --help` for all subcommands.
