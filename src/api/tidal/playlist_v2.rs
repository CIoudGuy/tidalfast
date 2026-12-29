//! Reading a playlist that holds a video.
//!
//! TIDAL's v1 `GET playlists/{uuid}/items` answers 500 whenever the page it
//! would return contains a video (live 2026-10-18; its own web player shows
//! "Server error" too). The openapi v2 relationship still lists songs and
//! videos, so a failed v1 read is repeated there and the answer is turned into
//! the v1 shape (`{ items: [{ item, type, created }], ... }`), which the rest
//! of the client, and the Luna plugins reading `playlists/{id}/items`, already
//! understand.
//!
//! ```text
//! GET /playlists/{id}/relationships/items?include=items,items.artists,
//!     items.albums,items.albums.coverArt,items.thumbnailArt[&page[cursor]=..]
//! ```
//!
//! The relationship pages by cursor, 20 entries at a time, so the whole list
//! is read once and kept for a short while: the app asks for it 100 entries
//! at a time and a cursor walk per page would repeat itself. Playlists
//! without a video never get here.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Value, json};

use super::jsonapi::{Document, artwork_uuid, duration_seconds, next_cursor, text_id};
use super::{ApiError, Call, Result, TidalClient};

/// How long a list read through v2 is reused.
const LIST_TTL: Duration = Duration::from_secs(30);
/// How long a playlist is read through v2 without trying v1 first.
const BROKEN_TTL: Duration = Duration::from_secs(600);
/// Maximum cached playlist item lists retained in memory.
const MAX_CACHED_LISTS: usize = 16;
/// Maximum broken-playlist markers retained in memory.
const MAX_BROKEN_ENTRIES: usize = 128;
/// Pages of 20 entries; a playlist is capped at 5000 entries by TIDAL.
const MAX_PAGES: usize = 300;
const INCLUDE: &str = "items,items.artists,items.albums,items.albums.coverArt,items.thumbnailArt";

#[derive(Default)]
pub(crate) struct V2Playlists {
    entries: HashMap<String, (Instant, std::sync::Arc<Vec<Value>>)>,
    broken: HashMap<String, Instant>,
}

impl V2Playlists {
    fn lock(client: &TidalClient) -> std::sync::MutexGuard<'_, V2Playlists> {
        client
            .v2_playlists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn insert_broken(&mut self, id: String, now: Instant) {
        self.broken
            .retain(|_, at| now.saturating_duration_since(*at) < BROKEN_TTL);
        if !self.broken.contains_key(&id) {
            while self.broken.len() >= MAX_BROKEN_ENTRIES {
                let Some(oldest) = self
                    .broken
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                self.broken.remove(&oldest);
            }
        }
        self.broken.insert(id, now);
    }

    fn insert_entries(&mut self, id: String, now: Instant, entries: std::sync::Arc<Vec<Value>>) {
        self.entries
            .retain(|_, (at, _)| now.saturating_duration_since(*at) < LIST_TTL);
        if !self.entries.contains_key(&id) {
            while self.entries.len() >= MAX_CACHED_LISTS {
                let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(id, (now, entries));
    }
}

impl TidalClient {
    /// The playlist's items were edited: forget what was read of it.
    pub(super) fn forget_playlist_read(&self, id: &str) {
        V2Playlists::lock(self).entries.remove(id);
    }

    /// Whether `id` failed in v1 recently, so v2 is asked directly.
    pub(super) fn playlist_is_v1_broken(&self, id: &str) -> bool {
        let mut state = V2Playlists::lock(self);
        match state.broken.get(id) {
            Some(at) if at.elapsed() < BROKEN_TTL => true,
            Some(_) => {
                state.broken.remove(id);
                false
            }
            None => false,
        }
    }

    /// A page of the playlist in the v1 shape, from the v2 relationship.
    pub(super) async fn playlist_items_via_v2(
        &self,
        id: &str,
        offset: u32,
        limit: u32,
    ) -> Result<String> {
        let cached = {
            let state = V2Playlists::lock(self);
            state
                .entries
                .get(id)
                .filter(|(at, _)| at.elapsed() < LIST_TTL)
                .map(|(_, entries)| entries.clone())
        };
        let entries = match cached {
            Some(entries) => entries,
            None => {
                let entries = std::sync::Arc::new(self.read_playlist_v2(id).await?);
                let mut state = V2Playlists::lock(self);
                let now = Instant::now();
                state.insert_broken(id.to_string(), now);
                state.insert_entries(id.to_string(), now, entries.clone());
                entries
            }
        };
        Ok(page_body(&entries, offset, limit))
    }

    async fn read_playlist_v2(&self, id: &str) -> Result<Vec<Value>> {
        let url = format!("{}/playlists/{id}/relationships/items", self.openapi_base);
        let mut entries = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut call = Call::openapi(Method::GET, url.clone()).query("include", INCLUDE);
            if let Some(cursor) = &cursor {
                call = call.query("page[cursor]", cursor);
            }
            let document: Value = self.get(call).await?;
            let mut page = entries_of(&document);
            let missing: Vec<(bool, String)> = page
                .iter()
                .filter(|entry| entry["item"]["title"].as_str().is_none_or(str::is_empty))
                .filter_map(|entry| {
                    Some((
                        entry["type"] == "video",
                        entry["item"]["id"].as_str()?.to_string(),
                    ))
                })
                .collect();
            if !missing.is_empty() {
                // The document left an entry without its attributes: the
                // catalogue has them.
                for (video, item) in missing {
                    let found = if video {
                        self.video_json(&item).await
                    } else {
                        self.track_json(&item).await
                    };
                    if let Ok(found) = found
                        && let Some(slot) = page
                            .iter_mut()
                            .find(|entry| entry["item"]["id"].as_str() == Some(item.as_str()))
                    {
                        slot["item"] = found;
                    }
                }
            }
            let empty = page.is_empty();
            entries.extend(page);
            cursor = next_cursor(&document);
            if cursor.is_none() || empty {
                return Ok(entries);
            }
        }
        Err(ApiError::Decode("the playlist is too long to read".into()))
    }

    async fn track_json(&self, id: &str) -> Result<Value> {
        self.get(Call::v1(Method::GET, self.v1(&format!("tracks/{id}"))))
            .await
    }

    async fn video_json(&self, id: &str) -> Result<Value> {
        self.get(Call::v1(Method::GET, self.v1(&format!("videos/{id}"))))
            .await
    }

    /// Removes playlist entries at `indices` through the openapi v2
    /// relationship (`DELETE /playlists/{id}/relationships/items`), using the
    /// `itemId`s returned by a v2 read.
    pub(super) async fn remove_playlist_indices_via_v2(
        &self,
        id: &str,
        indices: &[u32],
    ) -> Result<()> {
        if indices.is_empty() {
            return Ok(());
        }
        let entries = self.read_playlist_v2(id).await?;
        let mut targets: Vec<Value> = Vec::new();
        for &index in indices {
            let Some(entry) = entries.get(index as usize) else {
                continue;
            };
            let Some(item_id) = entry["itemId"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(resource_id) = text_id(&entry["item"]["id"]) else {
                continue;
            };
            let kind = match entry["type"].as_str() {
                Some("video") => "videos",
                _ => "tracks",
            };
            targets.push(json!({
                "id": resource_id,
                "type": kind,
                "meta": { "itemId": item_id },
            }));
        }
        if targets.is_empty() {
            return Err(ApiError::Decode(
                "TIDAL gave no item ids to remove from the playlist".into(),
            ));
        }
        let url = format!("{}/playlists/{id}/relationships/items", self.openapi_base);
        for chunk in targets.chunks(super::REMOVE_CHUNK) {
            let body = json!({ "data": chunk });
            self.send(Call::openapi(Method::DELETE, url.clone()).json_api(&body))
                .await?;
        }
        let mut state = V2Playlists::lock(self);
        state.insert_broken(id.to_string(), Instant::now());
        state.entries.remove(id);
        Ok(())
    }

    /// Moves the playlist entry at `range_start` to before `insert_before`
    /// through the openapi v2 relationship (`PATCH /playlists/{id}/relationships/items`),
    /// using the `itemId`s returned by a v2 read.
    pub(super) async fn reorder_playlist_via_v2(
        &self,
        id: &str,
        range_start: u32,
        insert_before: u32,
    ) -> Result<()> {
        let entries = self.read_playlist_v2(id).await?;
        let from = range_start as usize;
        let to = insert_before as usize;
        let Some(entry) = entries.get(from) else {
            return Err(ApiError::Decode(
                "playlist index out of range for reorder".into(),
            ));
        };
        if from == to || from + 1 == to {
            return Ok(());
        }
        let item_id = entry["itemId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::Decode("TIDAL gave no item id to reorder in the playlist".into())
            })?;
        let resource_id = text_id(&entry["item"]["id"]).ok_or_else(|| {
            ApiError::Decode("TIDAL gave no resource id to reorder in the playlist".into())
        })?;
        let kind = match entry["type"].as_str() {
            Some("video") => "videos",
            _ => "tracks",
        };
        let moved = json!({
            "id": resource_id,
            "type": kind,
            "meta": { "itemId": item_id },
        });
        let body = if to < entries.len() {
            let before_id = entries[to]["itemId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ApiError::Decode(
                        "TIDAL gave no target item id to reorder in the playlist".into(),
                    )
                })?;
            json!({
                "data": [moved],
                "meta": { "positionBefore": before_id },
            })
        } else {
            json!({ "data": [moved] })
        };
        let url = format!("{}/playlists/{id}/relationships/items", self.openapi_base);
        self.send(Call::openapi(Method::PATCH, url).json_api(&body))
            .await?;
        let mut state = V2Playlists::lock(self);
        state.insert_broken(id.to_string(), Instant::now());
        state.entries.remove(id);
        Ok(())
    }
}

/// `{ limit, offset, totalNumberOfItems, items }` for the slice asked for.
fn page_body(entries: &[Value], offset: u32, limit: u32) -> String {
    let start = (offset as usize).min(entries.len());
    let end = start.saturating_add(limit as usize).min(entries.len());
    json!({
        "limit": limit,
        "offset": offset,
        "totalNumberOfItems": entries.len(),
        "items": &entries[start..end],
    })
    .to_string()
}

/// The v1-shaped entries of a v2 document, in its order.
pub(crate) fn entries_of(document: &Value) -> Vec<Value> {
    let document = Document::new(document);
    let artists = |resource: &Value| -> Vec<Value> {
        document
            .related(resource, "artists")
            .into_iter()
            .map(|artist| {
                json!({
                    "id": text_id(&artist["id"]),
                    "name": artist["attributes"]["name"],
                    "type": "MAIN",
                })
            })
            .collect()
    };
    document
        .data()
        .into_iter()
        .filter_map(|link| {
            let kind = link["type"].as_str()?;
            let id = text_id(&link["id"])?;
            let resource = document.resource(link);
            let attributes = resource.map(|resource| &resource["attributes"]);
            let attribute = |name: &str| attributes.map_or(Value::Null, |a| a[name].clone());
            let duration = attributes
                .and_then(|a| a["duration"].as_str())
                .and_then(duration_seconds);
            let mut item = json!({
                "id": id,
                "title": attribute("title"),
                "version": attribute("version"),
                "duration": duration,
                "explicit": attribute("explicit"),
            });
            let created = link["meta"]["addedAt"].clone();
            let item_id = link["meta"]["itemId"].clone();
            let entry_type = match kind {
                "tracks" => {
                    if let Some(attributes) = attributes {
                        let tags = media_tags(attributes);
                        if !tags.is_empty() {
                            item["mediaMetadata"] = json!({ "tags": &tags });
                        }
                        if let Some(quality) = attributes["audioQuality"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .or_else(|| quality_from_tags(&tags))
                        {
                            item["audioQuality"] = Value::String(quality.to_string());
                        }
                        let streamable = attributes["availability"].as_array().map(|values| {
                            values.iter().any(|value| value.as_str() == Some("STREAM"))
                        });
                        if let Some(allow) = attributes["allowStreaming"].as_bool().or(streamable) {
                            item["allowStreaming"] = Value::Bool(allow);
                        }
                        if let Some(ready) = attributes["streamReady"].as_bool().or(streamable) {
                            item["streamReady"] = Value::Bool(ready);
                        }
                        if let Some(isrc) = attributes["isrc"].as_str().filter(|s| !s.is_empty()) {
                            item["isrc"] = Value::String(isrc.to_string());
                        }
                    }
                    if let Some(resource) = resource {
                        let artists = artists(resource);
                        item["artist"] = artists.first().cloned().unwrap_or(Value::Null);
                        item["artists"] = Value::Array(artists);
                        if let Some(album) = document.related(resource, "albums").first() {
                            let cover = document
                                .related(album, "coverArt")
                                .first()
                                .and_then(|art| artwork_uuid(art));
                            item["album"] = json!({
                                "id": text_id(&album["id"]),
                                "title": album["attributes"]["title"],
                                "cover": cover,
                            });
                        }
                    }
                    "track"
                }
                "videos" => {
                    if let Some(resource) = resource {
                        let artists = artists(resource);
                        item["artist"] = artists.first().cloned().unwrap_or(Value::Null);
                        item["artists"] = Value::Array(artists);
                        item["imageId"] = document
                            .related(resource, "thumbnailArt")
                            .first()
                            .and_then(|art| artwork_uuid(art))
                            .map_or(Value::Null, Value::String);
                        item["releaseDate"] = attribute("releaseDate");
                    }
                    "video"
                }
                _ => return None,
            };
            Some(json!({ "item": item, "type": entry_type, "created": created, "itemId": item_id }))
        })
        .collect()
}

fn media_tags(attributes: &Value) -> Vec<String> {
    let source = attributes["mediaTags"]
        .as_array()
        .or_else(|| attributes["mediaMetadata"]["tags"].as_array());
    source
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

fn quality_from_tags(tags: &[String]) -> Option<&'static str> {
    if tags
        .iter()
        .any(|tag| tag == "HIRES_LOSSLESS" || tag == "HI_RES_LOSSLESS")
    {
        Some("HI_RES_LOSSLESS")
    } else if tags.iter().any(|tag| tag == "LOSSLESS") {
        Some("LOSSLESS")
    } else if tags.iter().any(|tag| tag == "HIGH") {
        Some("HIGH")
    } else if tags.iter().any(|tag| tag == "LOW") {
        Some("LOW")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tidal::convert::{self, RawTrack};

    #[test]
    fn entries_of_preserves_quality_tags_availability_and_isrc() {
        let document = json!({
            "data": [
                {"id": "10", "type": "tracks", "meta": {"addedAt": "2026-10-18T09:00:00Z", "itemId": "a"}},
                {"id": "11", "type": "tracks", "meta": {"addedAt": "2026-10-18T09:01:00Z", "itemId": "b"}},
                {"id": "12", "type": "tracks", "meta": {"addedAt": "2026-10-18T09:02:00Z", "itemId": "c"}}
            ],
            "included": [
                {
                    "id": "10",
                    "type": "tracks",
                    "attributes": {
                        "title": "HiRes Song",
                        "duration": "PT3M10S",
                        "isrc": "USRC17607839",
                        "mediaTags": ["HIRES_LOSSLESS", "LOSSLESS"],
                        "availability": ["STREAM"]
                    }
                },
                {
                    "id": "11",
                    "type": "tracks",
                    "attributes": {
                        "title": "Unavailable Song",
                        "duration": "PT2M",
                        "mediaMetadata": {"tags": ["DOLBY_ATMOS"]},
                        "audioQuality": "LOSSLESS",
                        "availability": []
                    }
                },
                {
                    "id": "12",
                    "type": "tracks",
                    "attributes": {
                        "title": "Minimal Song",
                        "duration": "PT1M"
                    }
                }
            ]
        });

        let entries = entries_of(&document);
        assert_eq!(entries.len(), 3);

        let hires: RawTrack = serde_json::from_value(entries[0]["item"].clone()).unwrap();
        let hires = convert::track(hires);
        assert_eq!(hires.audio_quality.as_deref(), Some("HI_RES_LOSSLESS"));
        assert_eq!(hires.quality_tags, vec!["HIRES_LOSSLESS", "LOSSLESS"]);
        assert_eq!(hires.is_playable, Some(true));
        assert_eq!(hires.external_ids.isrc.as_deref(), Some("USRC17607839"));

        let unavail: RawTrack = serde_json::from_value(entries[1]["item"].clone()).unwrap();
        let unavail = convert::track(unavail);
        assert_eq!(unavail.audio_quality.as_deref(), Some("LOSSLESS"));
        assert_eq!(unavail.quality_tags, vec!["DOLBY_ATMOS"]);
        assert_eq!(unavail.is_playable, Some(false));

        let minimal: RawTrack = serde_json::from_value(entries[2]["item"].clone()).unwrap();
        let minimal = convert::track(minimal);
        assert_eq!(minimal.is_playable, None);
        assert!(minimal.quality_tags.is_empty());
        assert_eq!(minimal.audio_quality, None);
    }

    #[test]
    fn v2_playlists_cache_prunes_expired_entries_and_enforces_caps() {
        let mut cache = V2Playlists::default();
        let base = Instant::now();
        let empty = std::sync::Arc::new(Vec::new());

        // Insert more entries than MAX_CACHED_LISTS; oldest ones are evicted.
        for i in 0..(MAX_CACHED_LISTS + 5) {
            cache.insert_entries(
                format!("list-{i}"),
                base + Duration::from_millis(i as u64),
                empty.clone(),
            );
        }
        assert_eq!(cache.entries.len(), MAX_CACHED_LISTS);
        assert!(!cache.entries.contains_key("list-0"));
        assert!(
            cache
                .entries
                .contains_key(&format!("list-{}", MAX_CACHED_LISTS + 4))
        );

        // Expired entries are pruned on subsequent insert.
        let expired_now = base + LIST_TTL + Duration::from_secs(5);
        cache.insert_entries("fresh-list".into(), expired_now, empty);
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key("fresh-list"));

        // Broken markers obey MAX_BROKEN_ENTRIES and expire after BROKEN_TTL.
        for i in 0..(MAX_BROKEN_ENTRIES + 10) {
            cache.insert_broken(
                format!("broken-{i}"),
                base + Duration::from_millis(i as u64),
            );
        }
        assert_eq!(cache.broken.len(), MAX_BROKEN_ENTRIES);
        assert!(!cache.broken.contains_key("broken-0"));
        let after_broken_ttl = base + BROKEN_TTL + Duration::from_secs(5);
        cache.insert_broken("fresh-broken".into(), after_broken_ttl);
        assert_eq!(cache.broken.len(), 1);
        assert!(cache.broken.contains_key("fresh-broken"));
    }
}
