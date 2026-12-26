# TIDAL My Activity and Play Reporting

## 1. My Activity and local listening stats

Tidalfast combines TIDAL's monthly Top Artists with local listening history (`src/activity.rs`, `src/play_stats.rs`, `src/ui/activity.rs`, `src/ui/activity_local.rs`).

### TIDAL endpoints (`src/api/tidal/activity.rs`)

Authenticated with the normal user Bearer token (`countryCode` and `locale` query params):

- `GET https://api.tidal.com/v2/my-activity/timeline`: available monthly reports (`timeline: [{year, month, title}]`).
- `GET https://api.tidal.com/v2/my-activity/top-artists?year=<YYYY>&month=<1-12>`: ranked monthly `artists` (`nrOfStreams`, artist metadata), summary `activity` card (`totalNrOfDaysLeft`, collage images), and `metadata.timeline`.

Monthly reports are cached per account and refreshed once per day (or manually via Retry).

### Local listening log

- Stored in `<state>/listens.jsonl` (versioned JSON lines, capped at 200,000 entries); counts a play after >= 30 s or >= 50% listened.
- Supports **Today**, **7 Days**, **30 Days**, **This Month**, **This Year**, and **All Time** ranges, interactive activity and time charts, persisted account-isolated artwork cache (`<cache>/activity-art.json`), and **Import**, **Export** (JSON/CSV), and **Clear** tools.

## 2. Play reporting (`src/play_report/`)

When **Report plays to TIDAL** (`report_plays`, on by default) is enabled, Tidalfast posts `playback_session` (group `play_log`, version 2) events to `https://ec.tidal.com/api/event-batch` in AWS SQS `SendMessageBatch` form encoding (up to 10 events per batch, flushed every 30 s when queued and on quit).

- **Headers attribute:** JSON string containing `app-name: Tidalfast`, `app-version`, `os-name`, `client-id`, `consent-category: NECESSARY`, `requested-sent-timestamp`, and raw `authorization` token.
- **MessageBody:** `user` (`uid`, `cid`, `sid` from JWT claims), `client` (`desktop`, version, OS), and `payload` (`playbackSessionId`, `productType: TRACK`, `requestedProductId`, `actualProductId`, `actualAssetPresentation`, `actualAudioMode`, `actualQuality`, `sourceType`, `sourceId`, timestamps, positions, and `PLAYBACK_START`/`PLAYBACK_STOP` actions).
- **Queue and backoff:** persisted per account in `<state>/play-reports.json`; drops acked and `SenderFault=true` items, retries transient errors with exponential backoff (up to 14 days), and clears the queue when `report_plays` is disabled. Music video plays stay in local stats only.
