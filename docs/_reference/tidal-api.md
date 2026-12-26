# TIDAL API Reference

Concise reference for the three TIDAL API surfaces used by Tidalfast (`src/api/tidal/`). No client IDs, secrets, or tokens belong in this file.

## 1. Three API surfaces

| Surface | Base URL | Format | Used for |
| --- | --- | --- | --- |
| Legacy v1 | `https://api.tidal.com/v1/` | Plain JSON (`countryCode`) | Catalog, favourites, playlist items/ETag edits, blocks, credits, search, `playbackinfopostpaywall`, logout |
| Internal v2 | `https://api.tidal.com/v2/` (`tidal.com/v2/`) | Plain JSON (cursor paging) | Home feed, artist release shelves, my-collection folders/playlists, favourite mixes, Feed, My Activity |
| OpenAPI v2 | `https://openapi.tidal.com/v2/` | JSON:API (`application/vnd.api+json`) | `trackManifests` (Lossless on device client), lyrics, similar artists/videos, playlist create/patch/video items, Save for Later, Upload |

## 2. Authentication (`https://auth.tidal.com/v1/oauth2/`)

Bodies are `application/x-www-form-urlencoded`; tokens mint with scope `r_usr w_usr w_sub`. The OAuth client ID determines stream quality ceilings and manifest types.

- **Device code (Lossless):** `POST /device_authorization` -> open `https://<verificationUriComplete>` -> poll `POST /token` (`grant_type=urn:ietf:params:oauth:grant-type:device_code`) until 200 (400 `authorization_pending` keeps polling; `expired_token`/`access_denied` stop).
- **Browser PKCE (Max):** open `https://login.tidal.com/authorize` with `S256` `code_challenge`, `redirect_uri`, `client_unique_key`; exchange pasted `?code=` via `POST /token` (`grant_type=authorization_code`, `code_verifier`).
- **Refresh:** `POST /token` (`grant_type=refresh_token`) with the same client ID/flow; preserve prior `refresh_token` if omitted in response. Logout via `POST https://api.tidal.com/v1/logout`.
- **Session:** `GET /v1/sessions` returns `userId` and store `countryCode` (required on v1 calls).

## 3. Catalog, library, and mutations

- **Paging:** v1 uses `limit` + `offset` (envelope `{limit, offset, totalNumberOfItems, items}`; max 100 on catalog/playlists, up to 1000 on favourites, 300 cap on search/toptracks). Internal v2 uses `cursor`. OpenAPI uses `page[cursor]` (20/page).
- **Catalog:** `tracks/{id}`, `tracks/{id}/credits`, `tracks/{id}/mix`, `albums/{id}`, `albums/{id}/items` (includes `volumeNumber`), `albums/{id}/review`, `albums/{id}/credits`, `albums/{id}/items/credits`, `pages/album`, `artists/{id}`, `artists/{id}/bio`, `artists/{id}/toptracks`, `artists/{id}/videos`, `v2/artist/<MODULE>/view-all` (Albums, EPs & Singles, Compilations, Live, Appears On; fallback `v1/artists/{id}/albums` with `filter=ALBUMS|EPSANDSINGLES|COMPILATIONS`), `mixes/{id}/items`, `pages/mix`, `videos/{id}`.
- **OpenAPI lookups:** `tracks/{id}/relationships/lyrics?include=lyrics`, `artists/{id}` (`numberOfFollowers`), `artists/{id}/relationships/similarArtists`, `videos/{id}/relationships/suggestedVideos`, `userCollectionSaveForLaters`, and TIDAL Upload endpoints.
- **Favourites (v1):** `GET users/{id}/favorites/ids` (fast membership cache); `GET/POST/DELETE users/{id}/favorites/{tracks,albums,artists,videos}` (POST form `trackIds`/`albumIds`/`artistIds`/`videoIds`). Mixes use `v2/favorites/mixes/{add,remove}`.
- **Blocks (v1):** `GET/POST/DELETE users/{id}/blocks/{tracks,artists}` (POST form singular `trackId`/`artistId`).
- **Playlists & folders:**
  - Create/edit metadata via OpenAPI `POST /v2/playlists` and `PATCH /v2/playlists/{uuid}` (`name`, `description`, `accessType: PUBLIC|UNLISTED`). Delete via `DELETE /v1/playlists/{uuid}`.
  - Folders via `v2/my-collection/playlists/folders` (`create-folder`, `rename`, `move`, `remove`, `add-favorites`).
  - **Item edits (v1 ETag):** fetch `GET playlists/{uuid}/items`, then pass the `ETag` header back as `If-None-Match` on `POST`/`DELETE` item mutations (412 means stale ETag; re-fetch).
  - **Playlists containing videos:** v1 `playlists/{uuid}/items` returns HTTP 500 when a page includes videos; add/read/remove video items via OpenAPI `playlists/{uuid}/relationships/items`.
  - Recommendations: `GET playlists/{uuid}/recommendations/items`.
- **Search & Recent searches:** v2 web search/suggestions plus v1 fallbacks; search history on OpenAPI `searchSuggestions/{id}/relationships/history` / `DELETE searchHistoryEntries/{id}`.
- **Home & Explore:** `GET tidal.com/v2/home/feed/static` (plus editorial/uploads tabs, `timeOffset`, `x-tidal-client-version`), `v2/feed/activities`, and `v1/pages/*` for Explore/genres.

## 4. Playback and manifests

- **Audio (`GET /v1/tracks/{id}/playbackinfopostpaywall`):** params `audioquality=LOW|HIGH|LOSSLESS|HI_RES_LOSSLESS`, `playbackmode=STREAM`, `assetpresentation=FULL`. Always read `audioQuality`, `bitDepth`, `sampleRate`, and ReplayGain from the response (TIDAL silently downgrades if unavailable).
  - `application/vnd.tidal.bts`: base64 JSON `{mimeType, codecs, encryptionType, urls[]}` (progressive MP4/AAC or raw FLAC).
  - `application/dash+xml`: base64 static MPEG-DASH MPD (`SegmentTemplate` + `SegmentTimeline`; XML-unescape `&amp;`; concat init + numbered fMP4 segments).
  - `encryptionType != "NONE"`, `<ContentProtection>`, or `drmData` are refused (no DRM/Dolby Atmos decryption).
- **OpenAPI `trackManifests`:** `GET /v2/trackManifests/{id}?manifestType=MPEG_DASH&formats=...&uriScheme=DATA&usage=PLAYBACK&adaptive=false` used for 16-bit Lossless FLAC on device-code sessions (returns `drmData` on PKCE sessions, which Tidalfast refuses and falls back to `playbackinfopostpaywall`).
- **Videos (`GET /v1/videos/{id}/playbackinfopostpaywall?videoquality=HIGH`):** `application/vnd.tidal.emu` base64 JSON pointing to an unencrypted HLS master playlist (MPEG-TS H.264 + AAC). Encrypted HLS/DASH/fMP4 videos are refused.
- **ReplayGain and expiry:** official normalization applies `min(10^((gain + 4) / 20), 1)` (+4 dB preamp, peak-clamped). Stream URLs expire after ~1 hour; prefetch late and refresh on 403/410.

## 5. Images and animated covers

Base: `https://resources.tidal.com/images/<uuid with / for ->/<W>x<H>.jpg` (or `/origin.jpg`); animated album covers at `https://resources.tidal.com/videos/<uuid-slashed>/<W>x<H>.mp4` (sizes `80, 160, 320, 640, 750, 1280, origin`). Requesting an unsupported size returns 403.

| Kind | Valid sizes |
| --- | --- |
| Album cover | `80, 160, 320, 640, 1280, origin` (square) |
| Artist picture | `160, 320, 480, 750` (fallback `selectedAlbumCoverFallback`) |
| Playlist square / wide | Square `160, 320, 480, 640, 750, 1080`; wide `160x107, 480x320, 750x500, 1080x720` |
| Promo / Video thumb | Promo `550x400`; video `160x107, 480x320, 750x500, 1080x720` |
| Mix | Use ready-made URLs from `images`/`mixImages` verbatim |

## 6. Errors, rate limits, and sharing

- **401 handling:** refresh token only when `userMessage` starts with `"The token has expired."`. `subStatus 4005` ("Asset is not ready for playback") is an availability error, not expired auth.
- **Outage vs skip:** `429` (honour `Retry-After`), `5xx`, and transport errors pause playback and retry when online; hard `4xx` (`403` `4010`/`4032`/`4033`/`4035`, `404`, DRM) skip the track.
- **Availability:** grey out tracks where `!(allowStreaming && streamReady)`. Deduplicate equivalent recordings by `isrc`.
- **Sharing & parity (TIDAL 2.48):** share URLs `https://tidal.com/<type>/<id>` (`/u` for track/album/artist); embeds at `https://embed.tidal.com/<kind>/<id>`; collaborator invite creation API is unconfirmed; profiles (`/user/{id}`) have no follow endpoint (profiles with `artistId` link to the artist); spatial album badges note `"PLAYS AS STEREO"`.
