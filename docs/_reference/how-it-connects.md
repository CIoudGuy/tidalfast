---
title: How It Connects
description: Sign-in flows, TIDAL API endpoints, playback recovery, credentials, and network routing.
nav_order: 1
---

Tidalfast is a native desktop client with no backend server of its own. Every music request goes straight from your computer to TIDAL (plus optional services listed in [Privacy]({{ '/privacy/' | relative_url }})). Audio is always decoded and played locally.

## Sign-in flows

Both flows authenticate with `https://auth.tidal.com/v1/oauth2/` (`r_usr w_usr w_sub`). Your TIDAL password never enters Tidalfast.

- **Device code:** displays a short code and opens `link.tidal.com` in your browser. Streams up to 16-bit FLAC (Lossless).
- **Browser (PKCE):** opens `login.tidal.com/authorize` in your browser; paste the final redirect URL back into Tidalfast. Streams up to 24-bit / 192 kHz hi-res FLAC (Max).

Tokens refresh automatically before expiry. Public open-source TIDAL OAuth client IDs are built in, and optional overrides can be configured in `settings.json`.

## TIDAL endpoints

| Surface | Base URL | Purpose |
| --- | --- | --- |
| Legacy v1 | `https://api.tidal.com/v1/` | Catalog, favourites, playlists, search, pages, `playbackinfopostpaywall`, logout |
| Internal v2 | `https://api.tidal.com/v2/` | Library folders, favourite playlists/mixes, Home feed, Feed notifications |
| OpenAPI v2 | `https://openapi.tidal.com/v2/` | `trackManifests` (Lossless), lyrics, similar artists, playlists, Save for Later, Upload |
| Images | `https://resources.tidal.com/images/`, `https://images.tidal.com/` | Cover art and mix artwork |

Lyrics come from TIDAL first, falling back to [LRCLIB](https://lrclib.net) when TIDAL has none.

## Playback and outage recovery

- **Manifests:** Tidalfast plays unencrypted BTS (`application/vnd.tidal.bts`) and MPEG-DASH (`application/dash+xml`) FLAC/AAC streams, plus HLS music videos up to 1080p. DRM-protected streams (such as Dolby Atmos) are not supported.
- **Actual quality display:** TIDAL may return a lower tier than requested; Tidalfast reads the actual codec, bit depth, and sample rate from the stream and displays what you are hearing.
- **Resilient streaming:** interrupted downloads resume with HTTP Range requests and refresh expired stream URLs. During network outages or TIDAL 5xx/429 errors, Tidalfast never skips your queue; it pauses at the current position and resumes automatically when the network returns. Only definitive TIDAL refusals (403/404/DRM) skip a track.
- **Offline mode:** when enabled under **Settings > Downloads**, only downloaded tracks play and Tidalfast makes zero network requests.

## Credentials and proxies

- **System credential store:** TIDAL tokens, manual proxy passwords, optional Last.fm secret/session key, and optional ListenBrainz user tokens are stored in Windows Credential Manager or Linux Secret Service (`rocks.tidalfast.Tidalfast`). They are never written to `settings.json` or logs.
- **Shared HTTP client & proxies:** all Tidalfast traffic shares one client supporting **Off**, **System**, manual **HTTP**, or **SOCKS5** proxy settings without restarting.
- **Optional scrobbling & plugins:** Last.fm (`ws.audioscrobbler.com`), ListenBrainz (`api.listenbrainz.org` or custom server), and TidaLuna plugins only make requests when explicitly enabled.
