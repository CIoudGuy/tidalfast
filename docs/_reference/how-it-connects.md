---
title: How It Connects
description: Sign-in flows, TIDAL API endpoints, playback recovery, credentials, and proxies.
nav_order: 1
---

Tidalfast has no backend server. Music traffic goes directly to TIDAL (plus optional services in [Privacy]({{ '/privacy/' | relative_url }})), and audio decodes locally.

## Sign-in flows

Both authenticate with `https://auth.tidal.com/v1/oauth2/` (`r_usr w_usr w_sub`); your password never enters Tidalfast.

- **Device code:** opens `link.tidal.com` with a short code; streams up to 16-bit Lossless FLAC.
- **Browser PKCE:** opens `login.tidal.com/authorize` (paste redirect URL back); streams up to 24-bit / 192 kHz Max FLAC.

Tokens refresh automatically. Public open-source TIDAL OAuth client IDs are built in, with optional overrides in `settings.json`.

## TIDAL endpoints

| Surface | Base URL | Purpose |
| --- | --- | --- |
| Legacy v1 | `https://api.tidal.com/v1/` | Catalog, favourites, playlists, search, pages, `playbackinfopostpaywall`, logout |
| Internal v2 | `https://api.tidal.com/v2/` | Folders, favourite playlists/mixes, Home feed, Feed, My Activity |
| OpenAPI v2 | `https://openapi.tidal.com/v2/` | `trackManifests` (Lossless), lyrics, similar artists/videos, playlists, Save for Later, Upload |
| Images | `https://resources.tidal.com/images/`, `https://images.tidal.com/` | Cover and mix artwork |

Lyrics query TIDAL first, falling back to [LRCLIB](https://lrclib.net) when TIDAL has none.

## Playback and recovery

- **Streams:** unencrypted BTS (`application/vnd.tidal.bts`), MPEG-DASH (`application/dash+xml`), and HLS music videos up to 1080p. DRM streams (Dolby Atmos) are not supported.
- **Actual quality:** displays the stream's decoded codec, bit depth, and sample rate.
- **Outages:** interrupted downloads resume with HTTP `Range` and refresh expired URLs. Network drops or 5xx/429 errors pause in place and resume online without skipping your queue; only hard refusals (403/404/DRM) skip.
- **Offline mode:** plays downloaded tracks only with zero network traffic.

## Credentials and proxies

- **OS credential store:** TIDAL tokens, proxy password, Last.fm secret/session key, and ListenBrainz token live in Windows Credential Manager, macOS Keychain, or Linux Secret Service (`rocks.tidalfast.Tidalfast`), never in `settings.json` or logs.
- **Proxies:** shared HTTP client supports **Off**, **System**, manual **HTTP**, or **SOCKS5** without restarting.
- **Optional integrations:** Last.fm, ListenBrainz, and TidaLuna plugins only connect when explicitly enabled.
