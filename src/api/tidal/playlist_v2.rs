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
    /// Counts the edits: a list whose read an edit overtook is not kept.
    edits: u64,
}

impl V2Playlists {
    fn lock(client: &TidalClient) -> std::sync::MutexGuard<'_, V2Playlists> {
        client
            .v2_playlists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn forget(&mut self, id: &str) {
        self.edits += 1;
        self.entries.remove(id);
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
        V2Playlists::lock(self).forget(id);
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
        let (cached, edits) = {
            let state = V2Playlists::lock(self);
            let cached = state
                .entries
                .get(id)
                .filter(|(at, _)| at.elapsed() < LIST_TTL)
                .map(|(_, entries)| entries.clone());
            (cached, state.edits)
        };
        let entries = match cached {
            Some(entries) => entries,
            None => {
                let entries = std::sync::Arc::new(self.read_playlist_v2(id).await?);
                let mut state = V2Playlists::lock(self);
                let now = Instant::now();
                state.insert_broken(id.to_string(), now);
                if state.edits == edits {
                    state.insert_entries(id.to_string(), now, entries.clone());
                }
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
        let mut sent = Ok(());
        for chunk in targets.chunks(super::REMOVE_CHUNK) {
            let body = json!({ "data": chunk });
            sent = self
                .send(Call::openapi(Method::DELETE, url.clone()).json_api(&body))
                .await
                .map(drop);
            if sent.is_err() {
                break;
            }
        }
        self.forget_v2_playlist(id);
        sent
    }

    /// An edit of a playlist only v2 reads was sent. Also after an error: some
    /// of it may be made, or all of it, when a gateway gave up waiting.
    fn forget_v2_playlist(&self, id: &str) {
        let mut state = V2Playlists::lock(self);
        state.insert_broken(id.to_string(), Instant::now());
        state.forget(id);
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
        let sent = self
            .send(Call::openapi(Method::PATCH, url).json_api(&body))
            .await
            .map(drop);
        self.forget_v2_playlist(id);
        sent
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

    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::Notify;

    /// A playlist that only v2 reads: `(track id, item id)` rows, and a
    /// DELETE that takes rows out by their item id.
    struct Server {
        rows: Mutex<Vec<(u32, String)>>,
        /// When set, the next read is answered with the rows as they were
        /// when it arrived, once `release` is called.
        hold_next: std::sync::atomic::AtomicBool,
        /// Whether an edit is made and answered as by a gateway that gave up.
        gives_up: std::sync::atomic::AtomicBool,
        arrived: Notify,
        release: Notify,
    }

    impl Server {
        fn ids(&self) -> Vec<u32> {
            self.rows.lock().unwrap().iter().map(|row| row.0).collect()
        }

        fn document(&self) -> String {
            let rows = self.rows.lock().unwrap();
            let data: Vec<Value> = rows
                .iter()
                .map(|(id, item)| json!({"id": id.to_string(), "type": "tracks", "meta": {"itemId": item}}))
                .collect();
            let included: Vec<Value> = rows
                .iter()
                .map(|(id, _)| json!({"id": id.to_string(), "type": "tracks", "attributes": {"title": format!("Song {id}"), "duration": "PT1M"}}))
                .collect();
            json!({ "data": data, "included": included }).to_string()
        }

        async fn answer(self: Arc<Self>, mut socket: tokio::net::TcpStream) {
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            let body = loop {
                let read = socket.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request).into_owned();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length || read == 0 {
                        break text[end + 4..].to_string();
                    }
                }
                if read == 0 {
                    break String::new();
                }
            };
            let answer = if request.starts_with(b"DELETE /playlists/p-1/items/") {
                let text = String::from_utf8_lossy(&request);
                let position = text["DELETE /playlists/p-1/items/".len()..]
                    .split(['?', ' '])
                    .next()
                    .and_then(|number| number.parse::<usize>().ok())
                    .unwrap();
                self.rows.lock().unwrap().remove(position);
                "{}".to_string()
            } else if request.starts_with(b"DELETE ") {
                let sent: Value = serde_json::from_str(&body).unwrap();
                let gone: Vec<&str> = sent["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|entry| entry["meta"]["itemId"].as_str())
                    .collect();
                self.rows
                    .lock()
                    .unwrap()
                    .retain(|row| !gone.contains(&row.1.as_str()));
                "{}".to_string()
            } else {
                let document = self.document();
                if self
                    .hold_next
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    self.arrived.notify_one();
                    self.release.notified().await;
                }
                document
            };
            let status = if request.starts_with(b"DELETE ")
                && self.gives_up.load(std::sync::atomic::Ordering::SeqCst)
            {
                "504 Gateway Timeout"
            } else {
                "200 OK"
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    }

    async fn playlist_server(ids: &[u32]) -> (Arc<Server>, Arc<TidalClient>) {
        let server = Arc::new(Server {
            rows: Mutex::new(ids.iter().map(|id| (*id, format!("item-{id}"))).collect()),
            hold_next: false.into(),
            gives_up: false.into(),
            arrived: Notify::new(),
            release: Notify::new(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let accepting = server.clone();
        tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                tokio::spawn(accepting.clone().answer(socket));
            }
        });
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let client = TidalClient::with_bases(http, Arc::default(), &base, &base, &base);
        let far = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let refresher = Arc::new(crate::auth::tidal::tests::FakeRefresher {
            calls: std::sync::atomic::AtomicUsize::new(0),
            fail: false,
        });
        client.set_tokens(Some(crate::auth::tidal::TidalTokens::new(
            crate::auth::tidal::tests::grant("tok", far),
            refresher,
            None,
        )));
        V2Playlists::lock(&client).insert_broken("p-1".into(), Instant::now());
        (server, Arc::new(client))
    }

    async fn uris(client: &TidalClient) -> Vec<String> {
        client
            .playlist_tracks("p-1", 0, 100)
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|track| track.uri)
            .collect()
    }

    #[tokio::test]
    async fn a_read_that_started_before_an_edit_is_not_kept() {
        let (server, client) = playlist_server(&[1, 2, 3]).await;
        server
            .hold_next
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let early = tokio::spawn({
            let client = client.clone();
            async move { uris(&client).await }
        });
        server.arrived.notified().await;
        client.remove_playlist_indices("p-1", &[1]).await.unwrap();
        server.release.notify_one();
        assert_eq!(early.await.unwrap().len(), 3);
        assert_eq!(uris(&client).await, ["tidal:track:1", "tidal:track:3"]);
    }

    /// A gateway that gave up answers with an error though the songs are gone:
    /// the list is read again, not shown from before.
    #[tokio::test]
    async fn an_edit_that_failed_drops_the_list_too() {
        let (server, client) = playlist_server(&[1, 2, 3]).await;
        assert_eq!(uris(&client).await.len(), 3);
        server
            .gives_up
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(
            client
                .remove_playlist_indices_via_v2("p-1", &[1])
                .await
                .is_err()
        );
        assert_eq!(uris(&client).await, ["tidal:track:1", "tidal:track:3"]);
    }

    #[tokio::test]
    async fn a_plugins_edit_drops_the_list_read_before_it() {
        let (_, client) = playlist_server(&[1, 2, 3]).await;
        assert_eq!(uris(&client).await.len(), 3);
        let (status, _, _) = client
            .v1_call(
                "DELETE",
                "playlists/p-1/items/1",
                &[],
                &[],
                Some("\"1\"".into()),
            )
            .await
            .unwrap();
        assert_eq!(status, 200);
        assert_eq!(uris(&client).await, ["tidal:track:1", "tidal:track:3"]);
        let body = json!({"data": [{"id": "3", "type": "tracks", "meta": {"itemId": "item-3"}}]});
        client
            .open_api_call(
                "DELETE",
                "playlists/p-1/relationships/items",
                Vec::new(),
                Some(body.to_string()),
            )
            .await
            .unwrap();
        assert_eq!(uris(&client).await, ["tidal:track:1"]);
    }

    #[tokio::test]
    async fn removing_songs_finds_them_in_the_list_as_it_is_now() {
        let (server, client) = playlist_server(&[1, 2, 3]).await;
        assert_eq!(uris(&client).await.len(), 3);
        // Another device puts a song in front of the list just read.
        server.rows.lock().unwrap().insert(0, (9, "item-9".into()));
        client
            .remove_playlist_items("p-1", &["tidal:track:2".to_string()], None)
            .await
            .unwrap();
        assert_eq!(server.ids(), [9, 1, 3]);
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
