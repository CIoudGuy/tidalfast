//! Local listening statistics.
//!
//! TIDAL's My Activity only gives monthly top artists with stream counts
//! (docs/_reference/tidal-activity.md, 1.2). Listening hours, top tracks,
//! albums, streaks and the hours of the day come from here: every listen
//! made in Tidalfast is appended to a compact JSON-lines file in the state
//! folder, one record per line, behind a version header. A torn last line
//! (a crash mid-write) is skipped when read. The file is bounded: past
//! [`MAX_RECORDS`] (plus some slack) the oldest records are dropped by an
//! atomic rewrite.
//!
//! A *stream* follows TIDAL's rule, [`crate::play_report::listen::is_stream`]:
//! at least 30 s heard, or half of a shorter track. Listening time counts
//! every listen, streams or not.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::play_report::listen::{Listen, is_stream};

const HEADER_KEY: &str = "tidalfast_listens";
const VERSION: u32 = 1;
/// The most listens kept.
pub const MAX_RECORDS: usize = 200_000;
/// Records past [`MAX_RECORDS`] before the file is compacted.
const SLACK: usize = 10_000;

/// Maximum size of a file accepted by [`ListenLog::import_from`] (64 MiB).
const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum recent listens included in [`StatsReport::recent`].
pub const MAX_RECENT: usize = 30;

/// Result of importing listening history via [`ListenLog::import_from`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    /// New listens merged into the local log.
    pub added: usize,
    /// Listens already present (skipped so plays are never double-counted).
    pub duplicates: usize,
    /// Malformed or incomplete lines ignored.
    pub skipped: usize,
    /// Total listens stored after the import.
    pub total: usize,
}

/// One listen, as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenRecord {
    /// When it started, Unix ms.
    #[serde(rename = "t")]
    pub start_ms: i64,
    /// Music heard, ms.
    #[serde(rename = "l")]
    pub listened_ms: u64,
    #[serde(rename = "d", default)]
    pub duration_ms: u32,
    /// Played to the end, rather than skipped or stopped.
    #[serde(rename = "c", default)]
    pub completed: bool,
    #[serde(rename = "tr")]
    pub track_id: String,
    #[serde(rename = "tn", default)]
    pub track_name: String,
    #[serde(rename = "al", default, skip_serializing_if = "String::is_empty")]
    pub album_id: String,
    #[serde(rename = "an", default, skip_serializing_if = "String::is_empty")]
    pub album_name: String,
    /// `(id, name)`; the id is empty when unknown.
    #[serde(rename = "ar", default)]
    pub artists: Vec<(String, String)>,
    #[serde(rename = "cx", default, skip_serializing_if = "Option::is_none")]
    pub context_uri: Option<String>,
    /// Small artwork URL when known, for local stats rows.
    #[serde(rename = "im", default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    /// Small artist portrait URLs aligned with `artists` when known, for local
    /// stats rows (omitted when all empty for full backward compatibility).
    #[serde(rename = "ai", default, skip_serializing_if = "Vec::is_empty")]
    pub artist_images: Vec<String>,
    /// `true` when this listen was a music video (`tidal:video:<id>`).
    #[serde(
        rename = "v",
        alias = "video",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub video: bool,
}

impl ListenRecord {
    pub fn from_listen(listen: &Listen) -> Self {
        let track = &listen.track;
        let artist_images: Vec<String> = track
            .artists
            .iter()
            .map(|artist| artist.picture.as_deref().unwrap_or_default().to_string())
            .collect();
        let artist_images = if artist_images.iter().any(|url| !url.is_empty()) {
            artist_images
        } else {
            Vec::new()
        };
        Self {
            start_ms: listen.start_ms(),
            listened_ms: listen.listened_ms,
            duration_ms: track.duration_ms,
            completed: listen.completed,
            track_id: crate::util::uri_id(&track.uri)
                .unwrap_or_default()
                .to_string(),
            track_name: track.title.clone(),
            album_id: track
                .album_uri
                .as_deref()
                .and_then(crate::util::uri_id)
                .unwrap_or_default()
                .to_string(),
            album_name: track.album.clone(),
            artists: track
                .artists
                .iter()
                .map(|artist| (artist.id.clone().unwrap_or_default(), artist.name.clone()))
                .collect(),
            context_uri: listen.context_uri.clone(),
            image: track
                .art_small_url
                .clone()
                .or_else(|| track.art_url.clone())
                .unwrap_or_default(),
            artist_images,
            video: track.is_video(),
        }
    }

    /// Full TIDAL URI for this listen (`tidal:video:<id>` or `tidal:track:<id>`),
    /// or empty when `track_id` is unknown.
    pub fn uri(&self) -> String {
        if self.track_id.is_empty() {
            String::new()
        } else if self.video {
            format!("tidal:video:{}", self.track_id)
        } else {
            format!("tidal:track:{}", self.track_id)
        }
    }

    pub fn is_stream(&self) -> bool {
        is_stream(self.listened_ms, self.duration_ms)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn file_stamp(path: &Path) -> std::io::Result<Option<FileStamp>> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(Some(FileStamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

struct CachedLog {
    stamp: Option<FileStamp>,
    records: Vec<ListenRecord>,
}

/// The listens file. Appends and reads are serialized by the caller (the
/// backend keeps it behind a mutex).
pub struct ListenLog {
    path: PathBuf,
    /// In-memory records validated by `(len, modified)` so switching stats
    /// ranges and reopening My Activity never re-parses `listens.jsonl`.
    cache: Option<CachedLog>,
}

fn ends_with_newline(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0u8];
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

fn header() -> String {
    format!("{{\"{HEADER_KEY}\":{VERSION}}}")
}

type DedupeKey = (i64, bool, String, String, u64);

fn dedupe_key(record: &ListenRecord) -> DedupeKey {
    (
        record.start_ms,
        record.video,
        record.track_id.clone(),
        record.track_name.clone(),
        record.listened_ms,
    )
}

fn is_valid_import_record(record: &ListenRecord) -> bool {
    record.start_ms > 0 && (!record.track_id.is_empty() || !record.track_name.is_empty())
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        let mut out = String::with_capacity(field.len() + 2);
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        field.to_string()
    }
}

fn format_jsonl(records: &[ListenRecord]) -> std::io::Result<String> {
    let mut text = header();
    text.push('\n');
    for record in records {
        text.push_str(&serde_json::to_string(record).map_err(std::io::Error::other)?);
        text.push('\n');
    }
    Ok(text)
}

fn format_csv(records: &[ListenRecord]) -> String {
    let mut out = String::from(
        "start_ms,played_at,listened_ms,duration_ms,completed,is_stream,track_id,track_name,album_id,album_name,artists,context_uri,media_kind\n",
    );
    for r in records {
        let played_at = jiff::Timestamp::from_millisecond(r.start_ms)
            .map(|ts| ts.to_string())
            .unwrap_or_default();
        let artists = r
            .artists
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let media_kind = if r.video { "video" } else { "track" };
        let row = [
            r.start_ms.to_string(),
            played_at,
            r.listened_ms.to_string(),
            r.duration_ms.to_string(),
            r.completed.to_string(),
            r.is_stream().to_string(),
            csv_escape(&r.track_id),
            csv_escape(&r.track_name),
            csv_escape(&r.album_id),
            csv_escape(&r.album_name),
            csv_escape(&artists),
            csv_escape(r.context_uri.as_deref().unwrap_or("")),
            media_kind.to_string(),
        ]
        .join(",");
        out.push_str(&row);
        out.push('\n');
    }
    out
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

fn parse_csv_rows(raw: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    if row.iter().any(|cell| !cell.trim().is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    if row.iter().any(|cell| !cell.trim().is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                other => field.push(other),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.iter().any(|cell| !cell.trim().is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn parse_csv_import(raw: &str) -> Option<(Vec<ListenRecord>, usize)> {
    let rows = parse_csv_rows(raw);
    let header_row = rows.first()?;
    let cols: HashMap<String, usize> = header_row
        .iter()
        .enumerate()
        .map(|(i, name)| (name.trim().to_ascii_lowercase(), i))
        .collect();
    let start_idx = *cols.get("start_ms")?;
    let listened_idx = *cols.get("listened_ms")?;
    let duration_idx = cols.get("duration_ms").copied();
    let completed_idx = cols.get("completed").copied();
    let track_id_idx = cols.get("track_id").copied();
    let track_name_idx = cols.get("track_name").copied();
    let album_id_idx = cols.get("album_id").copied();
    let album_name_idx = cols.get("album_name").copied();
    let artists_idx = cols.get("artists").copied();
    let context_idx = cols.get("context_uri").copied();
    let image_idx = cols.get("image").copied();
    let media_kind_idx = cols.get("media_kind").copied();
    let video_idx = cols.get("video").copied();
    if track_id_idx.is_none() && track_name_idx.is_none() {
        return None;
    }

    let mut records = Vec::with_capacity(rows.len().saturating_sub(1));
    let mut skipped = 0usize;
    for row in &rows[1..] {
        let cell = |idx: Option<usize>| -> &str {
            idx.and_then(|i| row.get(i))
                .map(String::as_str)
                .unwrap_or("")
        };
        let Ok(start_ms) = cell(Some(start_idx)).trim().parse::<i64>() else {
            skipped += 1;
            continue;
        };
        let Ok(listened_ms) = cell(Some(listened_idx)).trim().parse::<u64>() else {
            skipped += 1;
            continue;
        };
        let duration_ms = cell(duration_idx).trim().parse::<u32>().unwrap_or(0);
        let completed = cell(completed_idx).trim().eq_ignore_ascii_case("true");
        let track_id = cell(track_id_idx).trim().to_string();
        let track_name = cell(track_name_idx).trim().to_string();
        let album_id = cell(album_id_idx).trim().to_string();
        let album_name = cell(album_name_idx).trim().to_string();
        let artists: Vec<(String, String)> = cell(artists_idx)
            .split(';')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| (String::new(), name.to_string()))
            .collect();
        let context_uri = {
            let s = cell(context_idx).trim();
            (!s.is_empty()).then(|| s.to_string())
        };
        let image = cell(image_idx).trim().to_string();
        let video = cell(media_kind_idx).trim().eq_ignore_ascii_case("video")
            || cell(video_idx).trim().eq_ignore_ascii_case("true");
        let record = ListenRecord {
            start_ms,
            listened_ms,
            duration_ms,
            completed,
            track_id,
            track_name,
            album_id,
            album_name,
            artists,
            context_uri,
            image,
            artist_images: Vec::new(),
            video,
        };
        if is_valid_import_record(&record) {
            records.push(record);
        } else {
            skipped += 1;
        }
    }
    Some((records, skipped))
}

fn parse_import_text(raw: &str) -> std::io::Result<(Vec<ListenRecord>, usize)> {
    let raw = strip_bom(raw);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((Vec::new(), 0));
    }
    // Single JSON document: either an array of ListenRecord or an object envelope
    // `{"tidalfast_listens": 1, "records": [...]}`.
    if trimmed.starts_with('[') {
        let items: Vec<serde_json::Value> = serde_json::from_str(trimmed).map_err(|error| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid JSON listening history: {error}"),
            )
        })?;
        let mut records = Vec::with_capacity(items.len());
        let mut skipped = 0usize;
        for item in items {
            match serde_json::from_value::<ListenRecord>(item) {
                Ok(record) if is_valid_import_record(&record) => records.push(record),
                _ => skipped += 1,
            }
        }
        return Ok((records, skipped));
    }
    // Single-line or pretty-printed JSON envelope (`{"tidalfast_listens": 1, "records": [...]}`).
    if trimmed.starts_with('{')
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
        && value.get("records").is_some()
    {
        return parse_json_envelope(&value);
    }
    // Tidalfast CSV export (`start_ms,played_at,listened_ms,...`).
    if !trimmed.starts_with('{')
        && let Some(parsed) = parse_csv_import(raw)
    {
        return Ok(parsed);
    }

    let mut records = Vec::new();
    let mut skipped = 0usize;
    let mut saw_non_empty = false;
    for line in raw.lines() {
        let line = strip_bom(line).trim();
        if line.is_empty() {
            continue;
        }
        let first_line = !saw_non_empty;
        saw_non_empty = true;
        if first_line
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(line)
            && let Some(version) = value.get(HEADER_KEY)
        {
            if version.as_u64() != Some(u64::from(VERSION)) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("listens file version {version} is newer than this app"),
                ));
            }
            continue;
        }
        match serde_json::from_str::<ListenRecord>(line) {
            Ok(record) if is_valid_import_record(&record) => records.push(record),
            _ => skipped += 1,
        }
    }
    Ok((records, skipped))
}

fn parse_json_envelope(value: &serde_json::Value) -> std::io::Result<(Vec<ListenRecord>, usize)> {
    if let Some(version) = value.get(HEADER_KEY)
        && version.as_u64() != Some(u64::from(VERSION))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("listens file version {version} is newer than this app"),
        ));
    }
    let Some(items) = value.get("records").and_then(serde_json::Value::as_array) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "missing records array in listening history JSON",
        ));
    };
    let mut records = Vec::with_capacity(items.len());
    let mut skipped = 0usize;
    for item in items {
        match serde_json::from_value::<ListenRecord>(item.clone()) {
            Ok(record) if is_valid_import_record(&record) => records.push(record),
            _ => skipped += 1,
        }
    }
    Ok((records, skipped))
}

impl ListenLog {
    pub fn new(path: PathBuf) -> Self {
        Self { path, cache: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Adds one listen.
    pub fn append(&mut self, record: &ListenRecord) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Populate the cache before appending so count/compaction stay exact.
        let count = self.read_cached()?.len();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let mut text = String::new();
        if file.metadata()?.len() == 0 {
            text.push_str(&header());
            text.push('\n');
        } else if !ends_with_newline(&self.path)? {
            // Close a line torn by a crash, so this record stands alone.
            text.push('\n');
        }
        text.push_str(&serde_json::to_string(record).map_err(std::io::Error::other)?);
        text.push('\n');
        // One write: a crash leaves at most a torn last line.
        file.write_all(text.as_bytes())?;
        let stamp = file.metadata().ok().map(|meta| FileStamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        });
        if let Some(cached) = &mut self.cache {
            cached.records.push(record.clone());
            cached.stamp = stamp;
        }
        if count + 1 > MAX_RECORDS + SLACK {
            self.compact()?;
        }
        Ok(())
    }

    /// Cached slice of stored listens, oldest first; reloads automatically
    /// if the file changed on disk.
    pub fn read_cached(&mut self) -> std::io::Result<&[ListenRecord]> {
        let stamp = file_stamp(&self.path)?;
        let hit = self.cache.as_ref().is_some_and(|c| c.stamp == stamp);
        if hit {
            return Ok(&self.cache.as_ref().expect("checked hit").records);
        }
        let records = match stamp {
            None => Vec::new(),
            Some(_) => {
                let file = std::fs::File::open(&self.path)?;
                let mut records = Vec::new();
                let mut saw_non_empty = false;
                for line in std::io::BufReader::new(file).lines() {
                    let Ok(line) = line else { continue };
                    let line = strip_bom(&line).trim();
                    if line.is_empty() {
                        continue;
                    }
                    let first_line = !saw_non_empty;
                    saw_non_empty = true;
                    if first_line
                        && let Ok(value) = serde_json::from_str::<serde_json::Value>(line)
                        && let Some(version) = value.get(HEADER_KEY)
                    {
                        if version.as_u64() != Some(u64::from(VERSION)) {
                            return Err(std::io::Error::other(format!(
                                "listens file version {version} is newer than this app"
                            )));
                        }
                        continue;
                    }
                    if let Ok(record) = serde_json::from_str::<ListenRecord>(line) {
                        records.push(record);
                    }
                }
                records
            }
        };
        let post_stamp = file_stamp(&self.path)?;
        self.cache = Some(CachedLog {
            stamp: post_stamp,
            records,
        });
        Ok(&self.cache.as_ref().expect("just set").records)
    }

    /// Every stored listen, oldest first. A missing file is no listens; a
    /// file of a newer version is refused rather than misread.
    pub fn read(&mut self) -> std::io::Result<Vec<ListenRecord>> {
        self.read_cached().map(<[ListenRecord]>::to_vec)
    }

    /// Keeps the newest [`MAX_RECORDS`], rewriting the file atomically.
    pub fn compact(&mut self) -> std::io::Result<()> {
        let mut records = self.read()?;
        if records.len() > MAX_RECORDS {
            let excess = records.len() - MAX_RECORDS;
            records.drain(..excess);
        }
        let text = format_jsonl(&records)?;
        fastframe_file::write(&self.path, text)?;
        let stamp = file_stamp(&self.path)?;
        self.cache = Some(CachedLog { stamp, records });
        Ok(())
    }

    /// Exports all locally tracked listens atomically to `dest`.
    ///
    /// Writes RFC-4180 CSV when `dest` ends in `.csv`, a JSON envelope when it
    /// ends in `.json`, and native Tidalfast JSONL otherwise.
    pub fn export_to(&mut self, dest: &Path) -> std::io::Result<usize> {
        let records = self.read_cached()?.to_vec();
        let count = records.len();
        let ext = dest
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase);
        let text = match ext.as_deref() {
            Some("csv") => format_csv(&records),
            Some("json") => {
                let envelope = serde_json::json!({
                    HEADER_KEY: VERSION,
                    "records": records,
                });
                serde_json::to_string_pretty(&envelope).map_err(std::io::Error::other)?
            }
            _ => format_jsonl(&records)?,
        };
        fastframe_file::write(dest, text)?;
        Ok(count)
    }

    /// Imports listens from `src` (`.jsonl`, `.csv`, JSON array, or JSON
    /// envelope) and merges them into this log without double-counting existing
    /// plays.
    pub fn import_from(&mut self, src: &Path) -> std::io::Result<ImportSummary> {
        let meta = std::fs::metadata(src)?;
        if meta.len() > MAX_IMPORT_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "listening history file is larger than 64 MB",
            ));
        }
        let raw = std::fs::read_to_string(src)?;
        let (incoming, skipped) = parse_import_text(&raw)?;
        let mut merged = self.read()?;
        let mut seen: std::collections::HashSet<DedupeKey> =
            merged.iter().map(dedupe_key).collect();
        let existing_keys =
            (merged.len().saturating_add(incoming.len()) > MAX_RECORDS).then(|| seen.clone());
        let mut added = 0usize;
        let mut duplicates = 0usize;
        for record in incoming {
            let key = dedupe_key(&record);
            if seen.insert(key) {
                merged.push(record);
                added += 1;
            } else {
                duplicates += 1;
            }
        }
        if added > 0 {
            merged.sort_by(|a, b| {
                a.start_ms
                    .cmp(&b.start_ms)
                    .then_with(|| a.track_id.cmp(&b.track_id))
                    .then_with(|| a.listened_ms.cmp(&b.listened_ms))
            });
            if merged.len() > MAX_RECORDS {
                let excess = merged.len() - MAX_RECORDS;
                merged.drain(..excess);
                // Recompute how many newly imported records survived the cap.
                if let Some(existing_keys) = existing_keys {
                    added = merged
                        .iter()
                        .filter(|r| !existing_keys.contains(&dedupe_key(r)))
                        .count();
                }
            }
            if added == 0 {
                return Ok(ImportSummary {
                    added: 0,
                    duplicates,
                    skipped,
                    total: self.read_cached()?.len(),
                });
            }
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let text = format_jsonl(&merged)?;
            fastframe_file::write(&self.path, text)?;
            let stamp = file_stamp(&self.path)?;
            let total = merged.len();
            self.cache = Some(CachedLog {
                stamp,
                records: merged,
            });
            Ok(ImportSummary {
                added,
                duplicates,
                skipped,
                total,
            })
        } else {
            Ok(ImportSummary {
                added: 0,
                duplicates,
                skipped,
                total: merged.len(),
            })
        }
    }

    /// Removes all locally tracked listens from disk and clears the in-memory
    /// cache. Does not touch TIDAL's own server-side My Activity.
    pub fn clear(&mut self) -> std::io::Result<usize> {
        let removed = self.read_cached()?.len();
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.cache = Some(CachedLog {
            stamp: None,
            records: Vec::new(),
        });
        Ok(removed)
    }
}

// ---- queries -------------------------------------------------------------------

/// Which listens a query covers, in the computer's time zone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatsRange {
    #[default]
    AllTime,
    Today,
    /// Since Monday.
    ThisWeek,
    ThisMonth,
    ThisYear,
    /// The last `n` days, today included.
    LastDays(u32),
    /// Unix ms, end exclusive.
    Between {
        from_ms: i64,
        to_ms: i64,
    },
}

/// The size of the time buckets in a report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Granularity {
    #[default]
    Day,
    /// Weeks starting on Monday.
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsQuery {
    pub range: StatsRange,
    pub granularity: Granularity,
    /// How many entries each top list holds.
    pub top: usize,
}

impl Default for StatsQuery {
    fn default() -> Self {
        Self {
            range: StatsRange::AllTime,
            granularity: Granularity::Month,
            top: 50,
        }
    }
}

/// Listening time and streams over some stretch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub listened_ms: u64,
    pub streams: u64,
    /// Every listen, streams or not.
    pub listens: u64,
    /// Listens left before the end.
    pub skips: u64,
}

impl Totals {
    fn add(&mut self, record: &ListenRecord) {
        self.listened_ms += record.listened_ms;
        self.listens += 1;
        self.streams += u64::from(record.is_stream());
        self.skips += u64::from(!record.completed);
    }
}

/// One time bucket; `start` is its first day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodTotals {
    pub start: Date,
    pub totals: Totals,
}

/// A track, video, artist or album in a top list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopEntry {
    /// `tidal:track:<id>`, `tidal:video:<id>`, `tidal:artist:<id>`,
    /// `tidal:album:<id>`; empty when the id is unknown.
    pub uri: String,
    pub name: String,
    /// The artists, for tracks and albums.
    pub subtitle: String,
    /// Streams.
    pub plays: u64,
    pub listened_ms: u64,
    /// Artwork URL when known.
    pub image: String,
    /// Album URI for tracks when known.
    pub album_uri: String,
    /// Album name for tracks when known.
    pub album_name: String,
    /// `(id, name)` artists for tracks/videos when known.
    pub artists: Vec<(String, String)>,
    /// Track/video duration in ms when known.
    pub duration_ms: u32,
}

/// One listen of `StatsReport::recent`.
pub type RecentListen = ListenRecord;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatsReport {
    /// What the range resolved to, Unix ms; `None` for all time.
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub totals: Totals,
    /// Per [`StatsQuery::granularity`], oldest first, only buckets with
    /// listens.
    pub periods: Vec<PeriodTotals>,
    pub top_tracks_by_plays: Vec<TopEntry>,
    pub top_tracks_by_time: Vec<TopEntry>,
    pub top_artists_by_plays: Vec<TopEntry>,
    pub top_artists_by_time: Vec<TopEntry>,
    pub top_albums_by_plays: Vec<TopEntry>,
    pub top_albums_by_time: Vec<TopEntry>,
    /// By local hour of day, 0 to 23.
    pub hours: [Totals; 24],
    /// By weekday, Monday first.
    pub weekdays: [Totals; 7],
    /// Days with at least one stream in a row, ending today or yesterday.
    /// All time, whatever the range.
    pub current_streak_days: u32,
    pub longest_streak_days: u32,
    /// Distinct days with a stream in the range.
    pub active_days: u32,
    /// Distinct tracks, artists, and albums with at least one listen in range.
    pub unique_tracks: u32,
    pub unique_artists: u32,
    pub unique_albums: u32,
    /// Listens played to completion in the range.
    pub completed_listens: u64,
    /// Total records stored in the local log across all time (independent of
    /// the queried range).
    pub total_records: usize,
    /// Newest listens in the range (up to [`MAX_RECENT`]), newest first.
    pub recent: Vec<RecentListen>,
}

fn local(ms: i64, tz: &TimeZone) -> Option<jiff::Zoned> {
    Some(
        jiff::Timestamp::from_millisecond(ms)
            .ok()?
            .to_zoned(tz.clone()),
    )
}

fn start_of(date: Date, granularity: Granularity) -> Date {
    match granularity {
        Granularity::Day => date,
        Granularity::Week => {
            let back = i64::from(date.weekday().to_monday_zero_offset());
            date.checked_sub(jiff::Span::new().days(back))
                .unwrap_or(date)
        }
        Granularity::Month => date.first_of_month(),
        Granularity::Year => Date::new(date.year(), 1, 1).unwrap_or(date),
    }
}

fn day_start_ms(date: Date, tz: &TimeZone) -> Option<i64> {
    Some(date.to_zoned(tz.clone()).ok()?.timestamp().as_millisecond())
}

/// The range as Unix ms, end exclusive.
fn resolve(range: StatsRange, now_ms: i64, tz: &TimeZone) -> (Option<i64>, Option<i64>) {
    let Some(today) = local(now_ms, tz).map(|now| now.date()) else {
        return (None, None);
    };
    let since = |date: Date| (day_start_ms(date, tz), None);
    match range {
        StatsRange::AllTime => (None, None),
        StatsRange::Today => since(today),
        StatsRange::ThisWeek => since(start_of(today, Granularity::Week)),
        StatsRange::ThisMonth => since(start_of(today, Granularity::Month)),
        StatsRange::ThisYear => since(start_of(today, Granularity::Year)),
        StatsRange::LastDays(days) => since(
            today
                .checked_sub(jiff::Span::new().days(i64::from(days.max(1)) - 1))
                .unwrap_or(today),
        ),
        StatsRange::Between { from_ms, to_ms } => (Some(from_ms), Some(to_ms)),
    }
}

#[derive(Default)]
struct Tally {
    name: String,
    subtitle: String,
    plays: u64,
    listened_ms: u64,
    image: String,
    album_uri: String,
    album_name: String,
    artists: Vec<(String, String)>,
    duration_ms: u32,
}

fn tally<'a>(
    map: &'a mut HashMap<String, Tally>,
    key: String,
    name: &str,
    subtitle: &str,
    image: &str,
    album_uri: &str,
    record: &ListenRecord,
) -> &'a mut Tally {
    let entry = map.entry(key).or_default();
    if entry.name.is_empty() && !name.is_empty() {
        entry.name = name.to_string();
    }
    if entry.subtitle.is_empty() && !subtitle.is_empty() {
        entry.subtitle = subtitle.to_string();
    }
    if !image.is_empty() {
        entry.image = image.to_string();
    }
    if entry.album_uri.is_empty() && !album_uri.is_empty() {
        entry.album_uri = album_uri.to_string();
    }
    entry.plays += u64::from(record.is_stream());
    entry.listened_ms += record.listened_ms;
    entry
}

fn ranked(map: &HashMap<String, Tally>, top: usize, by_time: bool) -> Vec<TopEntry> {
    let has_streams = !by_time && map.values().any(|tally| tally.plays > 0);
    let mut entries: Vec<TopEntry> = map
        .iter()
        .filter(|(_, tally)| {
            if has_streams {
                tally.plays > 0
            } else {
                tally.listened_ms > 0 || tally.plays > 0
            }
        })
        .map(|(key, tally)| TopEntry {
            uri: key
                .strip_prefix('#')
                .map_or_else(|| key.clone(), |_| String::new()),
            name: tally.name.clone(),
            subtitle: tally.subtitle.clone(),
            plays: tally.plays,
            listened_ms: tally.listened_ms,
            image: tally.image.clone(),
            album_uri: tally.album_uri.clone(),
            album_name: tally.album_name.clone(),
            artists: tally.artists.clone(),
            duration_ms: tally.duration_ms,
        })
        .collect();
    entries.sort_by(|a, b| {
        let (first, second) = if by_time {
            ((a.listened_ms, a.plays), (b.listened_ms, b.plays))
        } else {
            ((a.plays, a.listened_ms), (b.plays, b.listened_ms))
        };
        second.cmp(&first).then_with(|| a.name.cmp(&b.name))
    });
    entries.truncate(top);
    entries
}

fn streaks(days: &[Date], today: Date) -> (u32, u32) {
    let mut longest = 0;
    let mut run = 0;
    let mut previous: Option<Date> = None;
    for &day in days {
        run = match previous {
            Some(before) if before.tomorrow().ok() == Some(day) => run + 1,
            _ => 1,
        };
        longest = longest.max(run);
        previous = Some(day);
    }
    let current = match previous {
        Some(last) if last == today || last.tomorrow().ok() == Some(today) => run,
        _ => 0,
    };
    (current, longest)
}

/// Builds a report from `records` as of `now_ms` in `tz`.
pub fn report(
    records: &[ListenRecord],
    query: &StatsQuery,
    now_ms: i64,
    tz: &TimeZone,
) -> StatsReport {
    let (from_ms, to_ms) = resolve(query.range, now_ms, tz);
    let mut report = StatsReport {
        from_ms,
        to_ms,
        total_records: records.len(),
        ..StatsReport::default()
    };
    let mut periods: std::collections::BTreeMap<Date, Totals> = Default::default();
    let mut tracks = HashMap::new();
    let mut artists = HashMap::new();
    let mut albums = HashMap::new();
    let mut stream_days = std::collections::BTreeSet::new();
    let mut range_days = std::collections::BTreeSet::new();
    let mut recent_buf: std::collections::VecDeque<&ListenRecord> =
        std::collections::VecDeque::with_capacity(MAX_RECENT + 1);
    for record in records {
        let Some(when) = local(record.start_ms, tz) else {
            continue;
        };
        if record.is_stream() {
            stream_days.insert(when.date());
        }
        let inside = from_ms.is_none_or(|from| record.start_ms >= from)
            && to_ms.is_none_or(|to| record.start_ms < to);
        if !inside {
            continue;
        }
        if record.is_stream() {
            range_days.insert(when.date());
        }
        if record.completed {
            report.completed_listens += 1;
        }
        report.totals.add(record);
        if recent_buf.len() == MAX_RECENT {
            recent_buf.pop_front();
        }
        recent_buf.push_back(record);
        periods
            .entry(start_of(when.date(), query.granularity))
            .or_default()
            .add(record);
        if let Ok(hour) = usize::try_from(when.hour()) {
            report.hours[hour.min(23)].add(record);
        }
        if let Ok(day) = usize::try_from(when.weekday().to_monday_zero_offset()) {
            report.weekdays[day.min(6)].add(record);
        }
        let artist_names = record
            .artists
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let album_uri = if record.album_id.is_empty() {
            String::new()
        } else {
            format!("tidal:album:{}", record.album_id)
        };
        let track_key = if record.track_id.is_empty() {
            format!("#{}", record.track_name)
        } else {
            record.uri()
        };
        let track_entry = tally(
            &mut tracks,
            track_key,
            &record.track_name,
            &artist_names,
            &record.image,
            &album_uri,
            record,
        );
        if track_entry.album_name.is_empty() && !record.album_name.is_empty() {
            track_entry.album_name = record.album_name.clone();
        }
        if track_entry.duration_ms == 0 && record.duration_ms > 0 {
            track_entry.duration_ms = record.duration_ms;
        }
        let has_artist_ids = |list: &[(String, String)]| list.iter().any(|(id, _)| !id.is_empty());
        if !record.artists.is_empty()
            && (track_entry.artists.is_empty()
                || (!has_artist_ids(&track_entry.artists) && has_artist_ids(&record.artists)))
        {
            track_entry.artists = record.artists.clone();
        }
        for (artist_index, (id, name)) in record.artists.iter().enumerate() {
            let key = if id.is_empty() {
                format!("#{name}")
            } else {
                format!("tidal:artist:{id}")
            };
            let artist_img = record
                .artist_images
                .get(artist_index)
                .map(String::as_str)
                .unwrap_or("");
            tally(&mut artists, key, name, "", artist_img, "", record);
        }
        if !record.album_id.is_empty() || !record.album_name.is_empty() {
            let primary_artist = record
                .artists
                .first()
                .map_or(artist_names.as_str(), |(_, name)| name.as_str());
            let key = if record.album_id.is_empty() {
                format!("#{}\u{1f}{primary_artist}", record.album_name)
            } else {
                album_uri.clone()
            };
            tally(
                &mut albums,
                key,
                &record.album_name,
                primary_artist,
                &record.image,
                "",
                record,
            );
        }
    }
    report.periods = periods
        .into_iter()
        .map(|(start, totals)| PeriodTotals { start, totals })
        .collect();
    report.unique_tracks = tracks.len() as u32;
    report.unique_artists = artists.len() as u32;
    report.unique_albums = albums.len() as u32;
    report.top_tracks_by_plays = ranked(&tracks, query.top, false);
    report.top_tracks_by_time = ranked(&tracks, query.top, true);
    report.top_artists_by_plays = ranked(&artists, query.top, false);
    report.top_artists_by_time = ranked(&artists, query.top, true);
    report.top_albums_by_plays = ranked(&albums, query.top, false);
    report.top_albums_by_time = ranked(&albums, query.top, true);
    report.recent = recent_buf.into_iter().rev().cloned().collect();
    let days: Vec<Date> = stream_days.into_iter().collect();
    if let Some(today) = local(now_ms, tz).map(|now| now.date()) {
        (report.current_streak_days, report.longest_streak_days) = streaks(&days, today);
    }
    report.active_days = range_days.len() as u32;
    report
}

/// Reads the log and reports, in the computer's time zone.
pub fn query(log: &mut ListenLog, query: &StatsQuery) -> std::io::Result<StatsReport> {
    let records = log.read_cached()?;
    let now_ms = jiff::Timestamp::now().as_millisecond();
    Ok(report(records, query, now_ms, &TimeZone::system()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60 * 1000;
    /// 2026-10-12 00:00 UTC, a Monday.
    const MONDAY: i64 = 1_791_763_200_000;

    fn record(start_ms: i64, track: &str, listened_s: u64, artist: (&str, &str)) -> ListenRecord {
        ListenRecord {
            start_ms,
            listened_ms: listened_s * 1000,
            duration_ms: 200_000,
            completed: listened_s >= 200,
            track_id: track.into(),
            track_name: format!("Song {track}"),
            album_id: "9".into(),
            album_name: "Album".into(),
            artists: vec![(artist.0.into(), artist.1.into())],
            context_uri: Some("tidal:album:9".into()),
            image: String::new(),
            artist_images: Vec::new(),
            video: false,
        }
    }

    #[test]
    fn monday_constant_is_a_monday() {
        let date = local(MONDAY, &TimeZone::UTC).unwrap().date();
        assert_eq!(date.to_string(), "2026-10-12");
        assert_eq!(date.weekday(), jiff::civil::Weekday::Monday);
    }

    #[test]
    fn totals_tops_buckets_and_hours() {
        let records = vec![
            record(MONDAY + 9 * 3_600_000, "1", 200, ("10", "A")),
            record(MONDAY + 9 * 3_600_000 + 300_000, "1", 200, ("10", "A")),
            record(MONDAY + DAY + 20 * 3_600_000, "2", 20, ("11", "B")),
            record(MONDAY + DAY + 21 * 3_600_000, "3", 150, ("11", "B")),
            record(MONDAY - 40 * DAY, "4", 60, ("12", "C")),
        ];
        let query = StatsQuery {
            range: StatsRange::ThisWeek,
            granularity: Granularity::Day,
            top: 10,
        };
        let now = MONDAY + DAY + 22 * 3_600_000;
        let report = report(&records, &query, now, &TimeZone::UTC);
        assert_eq!(report.from_ms, Some(MONDAY));
        assert_eq!(report.totals.listens, 4);
        assert_eq!(report.totals.streams, 3);
        assert_eq!(report.totals.skips, 2);
        assert_eq!(report.totals.listened_ms, 570_000);
        assert_eq!(report.periods.len(), 2);
        assert_eq!(report.periods[0].start.to_string(), "2026-10-12");
        assert_eq!(report.periods[1].totals.listened_ms, 170_000);
        assert_eq!(report.top_tracks_by_plays[0].uri, "tidal:track:1");
        assert_eq!(report.top_tracks_by_plays[0].plays, 2);
        assert_eq!(report.top_tracks_by_plays[0].subtitle, "A");
        assert_eq!(report.top_artists_by_time[0].uri, "tidal:artist:10");
        assert_eq!(report.top_artists_by_time[1].listened_ms, 170_000);
        assert_eq!(report.top_artists_by_plays[1].plays, 1);
        assert_eq!(report.top_albums_by_plays[0].uri, "tidal:album:9");
        assert_eq!(report.hours[9].streams, 2);
        assert_eq!(report.hours[20].streams, 0);
        assert_eq!(report.hours[20].listens, 1);
        assert_eq!(report.weekdays[0].listens, 2);
        assert_eq!(report.weekdays[1].listens, 2);
        assert_eq!(report.current_streak_days, 2);
        assert_eq!(report.longest_streak_days, 2);
        assert_eq!(report.active_days, 2);

        let all = super::report(
            &records,
            &StatsQuery {
                granularity: Granularity::Month,
                ..StatsQuery::default()
            },
            now,
            &TimeZone::UTC,
        );
        assert_eq!(all.totals.listens, 5);
        assert_eq!(all.periods.len(), 2);
        assert_eq!(all.periods[0].start.to_string(), "2026-09-01");
        let years = super::report(
            &records,
            &StatsQuery {
                granularity: Granularity::Year,
                ..StatsQuery::default()
            },
            now,
            &TimeZone::UTC,
        );
        assert_eq!(years.periods.len(), 1);
        let weeks = super::report(
            &records,
            &StatsQuery {
                granularity: Granularity::Week,
                ..StatsQuery::default()
            },
            now,
            &TimeZone::UTC,
        );
        assert_eq!(
            weeks.periods.last().unwrap().start.to_string(),
            "2026-10-12"
        );
    }

    #[test]
    fn streaks_need_consecutive_days_up_to_yesterday() {
        let day = |offset: i64| local(MONDAY + offset * DAY, &TimeZone::UTC).unwrap().date();
        let days = [day(0), day(1), day(2), day(5), day(6)];
        assert_eq!(streaks(&days, day(7)), (2, 3));
        assert_eq!(streaks(&days, day(6)), (2, 3));
        assert_eq!(streaks(&days, day(8)), (0, 3));
        assert_eq!(streaks(&[], day(0)), (0, 0));
    }

    #[test]
    fn the_log_appends_skips_torn_lines_and_compacts() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-listens-{}-{}",
            std::process::id(),
            crate::play_report::uuid_v4()
        ));
        let path = dir.join("listens.jsonl");
        let mut log = ListenLog::new(path.clone());
        assert!(log.read().unwrap().is_empty());
        log.append(&record(1, "1", 40, ("1", "A"))).unwrap();
        log.append(&record(2, "2", 40, ("1", "A"))).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("{\"tidalfast_listens\":1}\n"));
        assert_eq!(text.lines().count(), 3);
        // A crash mid-line.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"t\":3,\"l\"")
            .unwrap();
        let mut again = ListenLog::new(path.clone());
        assert_eq!(again.read().unwrap().len(), 2);
        again.append(&record(4, "4", 40, ("1", "A"))).unwrap();
        let records = again.read().unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[2].track_id, "4");
        again.compact().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 4);
        std::fs::write(&path, "{\"tidalfast_listens\":99}\n").unwrap();
        assert!(ListenLog::new(path.clone()).read().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_tracks_uniques_completed_recent_images_and_filters_zero_stream_skips() {
        let mut r1 = record(MONDAY + 3_600_000, "1", 200, ("10", "A"));
        r1.image = String::new();
        let mut r2 = record(MONDAY + 7_200_000, "1", 200, ("10", "A"));
        r2.image = "https://img/cover1.jpg".into();
        let r3 = record(MONDAY + 10_800_000, "2", 12, ("11", "B")); // 12s skip -> 0 streams
        let now = MONDAY + 14_400_000;
        let rep = report(
            &[r1, r2, r3],
            &StatsQuery {
                range: StatsRange::Today,
                granularity: Granularity::Day,
                top: 10,
            },
            now,
            &TimeZone::UTC,
        );
        assert_eq!(rep.unique_tracks, 2);
        assert_eq!(rep.unique_artists, 2);
        assert_eq!(rep.unique_albums, 1);
        assert_eq!(rep.completed_listens, 2);
        assert_eq!(rep.recent.len(), 3);
        assert_eq!(rep.recent[0].track_id, "2", "recent is newest first");
        assert_eq!(rep.recent[2].track_id, "1");
        assert_eq!(rep.top_tracks_by_plays.len(), 1, "0-stream skip excluded");
        assert_eq!(rep.top_tracks_by_plays[0].image, "https://img/cover1.jpg");
        assert_eq!(rep.top_tracks_by_plays[0].album_uri, "tidal:album:9");
        assert_eq!(
            rep.top_tracks_by_time.len(),
            2,
            "by-time keeps all listened tracks"
        );
        // Backwards compatibility: legacy JSON line without `im` or `ai` parses cleanly.
        let legacy: ListenRecord = serde_json::from_str(
            r#"{"t":1,"l":40000,"d":200000,"c":false,"tr":"5","tn":"Old","ar":[["1","A"]]}"#,
        )
        .unwrap();
        assert!(legacy.image.is_empty());
        assert!(legacy.artist_images.is_empty());
        // Empty `artist_images` is omitted on serialization, while non-empty `ai`
        // flows into top_artists_by_plays.
        let serialized_legacy = serde_json::to_string(&legacy).unwrap();
        assert!(!serialized_legacy.contains("\"ai\""));
        let mut with_artist_img = record(MONDAY + 3_600_000, "9", 200, ("99", "ArtistPic"));
        with_artist_img.artist_images = vec!["https://img/artist99.jpg".into()];
        let rep_ai = report(
            &[with_artist_img],
            &StatsQuery {
                range: StatsRange::Today,
                granularity: Granularity::Day,
                top: 10,
            },
            now,
            &TimeZone::UTC,
        );
        assert_eq!(
            rep_ai.top_artists_by_plays[0].image,
            "https://img/artist99.jpg"
        );
    }

    #[test]
    fn listen_log_cache_reuses_memory_and_reloads_on_external_change() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-listens-cache-{}-{}",
            std::process::id(),
            crate::play_report::uuid_v4()
        ));
        let path = dir.join("listens.jsonl");
        let mut log = ListenLog::new(path.clone());
        log.append(&record(MONDAY, "1", 60, ("1", "A"))).unwrap();
        assert_eq!(log.read_cached().unwrap().len(), 1);
        assert_eq!(log.read_cached().unwrap().len(), 1);
        // External write appends a second record: size changes, cache reloads.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            f,
            "{}",
            serde_json::to_string(&record(MONDAY + 60_000, "2", 60, ("2", "B"))).unwrap()
        )
        .unwrap();
        drop(f);
        assert_eq!(log.read_cached().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_import_deduplicates_supports_formats_and_clear_wipes_log() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-listens-io-{}-{}",
            std::process::id(),
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("listens-a.jsonl");
        let mut log_a = ListenLog::new(src_path);
        let mut r1 = record(MONDAY + 60_000, "1", 200, ("10", "Artist, \"One\""));
        r1.track_name = "Song, \"Alpha\"".into();
        let r2 = record(MONDAY + 360_000, "2", 120, ("11", "Beta"));
        log_a.append(&r1).unwrap();
        log_a.append(&r2).unwrap();

        // Export JSONL, JSON, and CSV.
        let jsonl_out = dir.join("backup.jsonl");
        let json_out = dir.join("backup.json");
        let csv_out = dir.join("backup.csv");
        assert_eq!(log_a.export_to(&jsonl_out).unwrap(), 2);
        assert_eq!(log_a.export_to(&json_out).unwrap(), 2);
        assert_eq!(log_a.export_to(&csv_out).unwrap(), 2);

        let csv = std::fs::read_to_string(&csv_out).unwrap();
        assert!(csv.starts_with("start_ms,played_at,listened_ms,"));
        assert!(
            csv.contains("\"Song, \"\"Alpha\"\"\""),
            "CSV must RFC-4180 quote commas and quotes: {csv}"
        );
        assert!(csv.contains("\"Artist, \"\"One\"\"\""));

        // Import into a second log that already has r1 plus a third record r3.
        let mut log_b = ListenLog::new(dir.join("listens-b.jsonl"));
        let r3 = record(MONDAY + 180_000, "3", 90, ("12", "Gamma"));
        log_b.append(&r1).unwrap();
        log_b.append(&r3).unwrap();

        let first = log_b.import_from(&jsonl_out).unwrap();
        assert_eq!(first.added, 1, "only r2 should be added");
        assert_eq!(first.duplicates, 1, "r1 must not be double-counted");
        assert_eq!(first.skipped, 0);
        assert_eq!(first.total, 3);
        // Stored in chronological order: r1 (60s), r3 (180s), r2 (360s).
        let ids: Vec<&str> = log_b
            .read_cached()
            .unwrap()
            .iter()
            .map(|r| r.track_id.as_str())
            .collect();
        assert_eq!(ids, ["1", "3", "2"]);

        // Re-importing the same JSON envelope is completely idempotent.
        let again = log_b.import_from(&json_out).unwrap();
        assert_eq!(again.added, 0);
        assert_eq!(again.duplicates, 2);
        assert_eq!(again.total, 3);

        // Malformed lines and invalid empty records are skipped cleanly, while valid lines merge.
        let messy = dir.join("messy.jsonl");
        let r4 = record(MONDAY + 600_000, "4", 150, ("13", "Delta"));
        std::fs::write(
            &messy,
            format!(
                "{{\"tidalfast_listens\":1}}\nnot valid json\n{{\"t\":0,\"l\":10,\"tr\":\"\"}}\n{}\n{}\n",
                serde_json::to_string(&r4).unwrap(),
                serde_json::to_string(&r4).unwrap(),
            ),
        )
        .unwrap();
        let messy_res = log_b.import_from(&messy).unwrap();
        assert_eq!(messy_res.added, 1);
        assert_eq!(messy_res.duplicates, 1);
        assert_eq!(messy_res.skipped, 2);
        assert_eq!(messy_res.total, 4);

        // Plain JSON array import also works.
        let arr_file = dir.join("array.json");
        let r5 = record(MONDAY + 700_000, "5", 200, ("14", "Epsilon"));
        std::fs::write(&arr_file, serde_json::to_string(&vec![&r5]).unwrap()).unwrap();
        let arr_res = log_b.import_from(&arr_file).unwrap();
        assert_eq!(arr_res.added, 1);
        assert_eq!(arr_res.total, 5);

        // Newer schema version is refused cleanly.
        let future = dir.join("future.jsonl");
        std::fs::write(&future, "{\"tidalfast_listens\":99}\n").unwrap();
        assert!(log_b.import_from(&future).is_err());

        // Clear removes file and resets cache.
        assert_eq!(log_b.clear().unwrap(), 5);
        assert!(log_b.read_cached().unwrap().is_empty());
        assert!(!log_b.path().exists());
        assert_eq!(log_b.clear().unwrap(), 0, "clearing empty log succeeds");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_handles_utf8_bom_crlf_csv_roundtrip_leading_blanks_and_binary_rejection() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-listens-edge-{}-{}",
            std::process::id(),
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut log = ListenLog::new(dir.join("listens.jsonl"));
        let mut r1 = record(MONDAY + 60_000, "1", 200, ("10", "Artist, \"One\""));
        r1.track_name = "Song, \"Alpha\"".into();
        let r2 = record(MONDAY + 120_000, "2", 180, ("11", "Beta"));

        // 1. UTF-8 BOM + CRLF JSON envelope import succeeds.
        let bom_json = dir.join("bom.json");
        let json_body = serde_json::to_string_pretty(&serde_json::json!({
            "tidalfast_listens": 1,
            "records": [&r1],
        }))
        .unwrap()
        .replace('\n', "\r\n");
        std::fs::write(&bom_json, format!("\u{feff}{json_body}")).unwrap();
        let res = log.import_from(&bom_json).unwrap();
        assert_eq!(res.added, 1);
        assert_eq!(res.skipped, 0);

        // 2. UTF-8 BOM + leading blank lines + CRLF JSONL succeeds (header not counted as skipped).
        let bom_jsonl = dir.join("bom.jsonl");
        let jsonl_body = format!(
            "\u{feff}\r\n\r\n{{\"tidalfast_listens\":1}}\r\n{}\r\n",
            serde_json::to_string(&r2).unwrap()
        );
        std::fs::write(&bom_jsonl, jsonl_body).unwrap();
        let res2 = log.import_from(&bom_jsonl).unwrap();
        assert_eq!(res2.added, 1);
        assert_eq!(res2.skipped, 0);
        assert_eq!(res2.total, 2);

        // 3. Leading blank line before a newer schema version header is still rejected.
        let future_blank = dir.join("future-blank.jsonl");
        std::fs::write(&future_blank, "\n\n{\"tidalfast_listens\":99}\n").unwrap();
        assert!(log.import_from(&future_blank).is_err());

        // 4. Exported CSV round-trips through Import with quotes/commas and deduplicates cleanly.
        let csv_out = dir.join("export.csv");
        assert_eq!(log.export_to(&csv_out).unwrap(), 2);
        // Add a UTF-8 BOM to the exported CSV (as Excel does) and import into a fresh log.
        let csv_bom = dir.join("export-bom.csv");
        let csv_text = std::fs::read_to_string(&csv_out).unwrap();
        std::fs::write(&csv_bom, format!("\u{feff}{csv_text}")).unwrap();

        let mut csv_log = ListenLog::new(dir.join("csv-target.jsonl"));
        let csv_res = csv_log.import_from(&csv_bom).unwrap();
        assert_eq!(csv_res.added, 2);
        assert_eq!(csv_res.skipped, 0);
        let imported = csv_log.read_cached().unwrap();
        assert_eq!(imported[0].track_name, "Song, \"Alpha\"");
        assert_eq!(imported[0].artists[0].1, "Artist, \"One\"");
        assert_eq!(imported[1].track_id, "2");
        // Re-importing the same CSV into the original log deduplicates 100%.
        let csv_dup = log.import_from(&csv_bom).unwrap();
        assert_eq!(csv_dup.added, 0);
        assert_eq!(csv_dup.duplicates, 2);

        // 5. Invalid UTF-8 binary file is rejected cleanly.
        let bin = dir.join("binary.jsonl");
        std::fs::write(&bin, [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
        assert!(log.import_from(&bin).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn video_listens_preserve_uri_kind_across_reports_and_io() {
        use crate::api::models::ArtistRef;
        use crate::play_report::listen::{Action, ActionType};
        use crate::tidal_engine::LocalTrack;

        let make_listen = |uri: &str, title: &str, ts: i64| Listen {
            session_id: "s1".into(),
            track: LocalTrack {
                uri: uri.into(),
                title: title.into(),
                artists: vec![ArtistRef {
                    id: Some("77".into()),
                    name: "Daft Punk".into(),
                    uri: Some("tidal:artist:77".into()),
                    picture: None,
                }],
                album: "Discovery".into(),
                album_uri: Some("tidal:album:99".into()),
                duration_ms: 210_000,
                art_small_url: Some("https://img/thumb.jpg".into()),
                ..Default::default()
            },
            context_uri: None,
            quality: None,
            actions: vec![Action {
                kind: ActionType::Start,
                position_ms: 0,
                timestamp_ms: ts,
            }],
            listened_ms: 120_000,
            completed: true,
        };

        let video_rec = ListenRecord::from_listen(&make_listen(
            "tidal:video:42",
            "Around the World (Video)",
            MONDAY + 60_000,
        ));
        let track_rec = ListenRecord::from_listen(&make_listen(
            "tidal:track:42",
            "Around the World",
            MONDAY + 120_000,
        ));
        assert!(video_rec.video);
        assert_eq!(video_rec.track_id, "42");
        assert_eq!(video_rec.uri(), "tidal:video:42");
        assert!(!track_rec.video);
        assert_eq!(track_rec.uri(), "tidal:track:42");

        // Compact JSONL omits `"v"` for tracks and writes `"v":true` for videos.
        let video_json = serde_json::to_string(&video_rec).unwrap();
        let track_json = serde_json::to_string(&track_rec).unwrap();
        assert!(video_json.contains("\"v\":true"), "{video_json}");
        assert!(!track_json.contains("\"v\""), "{track_json}");

        // Backwards compatibility: legacy lines without `v` default to track;
        // explicit `"video":true` alias is also accepted.
        let legacy: ListenRecord = serde_json::from_str(
            r#"{"t":1,"l":40000,"d":200000,"c":true,"tr":"42","tn":"Legacy"}"#,
        )
        .unwrap();
        assert!(!legacy.video);
        assert_eq!(legacy.uri(), "tidal:track:42");
        let aliased: ListenRecord = serde_json::from_str(
            r#"{"t":1,"l":40000,"d":200000,"c":true,"tr":"42","tn":"Clip","video":true}"#,
        )
        .unwrap();
        assert!(aliased.video);
        assert_eq!(aliased.uri(), "tidal:video:42");

        // Same numeric ID as track and video stay separate entries with proper URIs.
        let rep = report(
            &[video_rec.clone(), track_rec.clone()],
            &StatsQuery {
                range: StatsRange::Today,
                granularity: Granularity::Day,
                top: 10,
            },
            MONDAY + 300_000,
            &TimeZone::UTC,
        );
        assert_eq!(rep.unique_tracks, 2);
        let top_uris: Vec<&str> = rep
            .top_tracks_by_plays
            .iter()
            .map(|e| e.uri.as_str())
            .collect();
        assert!(top_uris.contains(&"tidal:video:42"), "{top_uris:?}");
        assert!(top_uris.contains(&"tidal:track:42"), "{top_uris:?}");
        let top_video = rep
            .top_tracks_by_plays
            .iter()
            .find(|e| e.uri == "tidal:video:42")
            .unwrap();
        assert_eq!(top_video.album_name, "Discovery");
        assert_eq!(top_video.duration_ms, 210_000);
        assert_eq!(top_video.artists, vec![("77".into(), "Daft Punk".into())]);
        assert_eq!(rep.recent.len(), 2);
        assert_eq!(rep.recent[0].uri(), "tidal:track:42");
        assert_eq!(rep.recent[1].uri(), "tidal:video:42");

        // JSONL, JSON envelope, and CSV export/import round-trip preserves video kind.
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-listens-video-{}-{}",
            std::process::id(),
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut src_log = ListenLog::new(dir.join("src.jsonl"));
        src_log.append(&video_rec).unwrap();
        src_log.append(&track_rec).unwrap();

        for (ext, path) in [
            ("jsonl", dir.join("out.jsonl")),
            ("json", dir.join("out.json")),
            ("csv", dir.join("out.csv")),
        ] {
            assert_eq!(src_log.export_to(&path).unwrap(), 2, "export {ext}");
            let mut dst = ListenLog::new(dir.join(format!("dst-{ext}.jsonl")));
            let summary = dst.import_from(&path).unwrap();
            assert_eq!(summary.added, 2, "import {ext}");
            let rows = dst.read_cached().unwrap();
            assert_eq!(rows[0].uri(), "tidal:video:42", "round-trip {ext}");
            assert_eq!(rows[1].uri(), "tidal:track:42", "round-trip {ext}");
            let dup = dst.import_from(&path).unwrap();
            assert_eq!(dup.added, 0, "dedupe {ext}");
            assert_eq!(dup.duplicates, 2, "dedupe {ext}");
        }

        // Legacy CSV without media_kind/video column still imports as track.
        let legacy_csv = dir.join("legacy.csv");
        std::fs::write(
            &legacy_csv,
            "start_ms,played_at,listened_ms,duration_ms,completed,is_stream,track_id,track_name,album_id,album_name,artists,context_uri\n\
             1791763260000,2026-10-12T00:01:00Z,120000,200000,true,true,55,Old Song,9,Album,Artist,\n",
        )
        .unwrap();
        let mut legacy_log = ListenLog::new(dir.join("legacy-dst.jsonl"));
        assert_eq!(legacy_log.import_from(&legacy_csv).unwrap().added, 1);
        let imported = legacy_log.read_cached().unwrap();
        assert!(!imported[0].video);
        assert_eq!(imported[0].uri(), "tidal:track:55");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
