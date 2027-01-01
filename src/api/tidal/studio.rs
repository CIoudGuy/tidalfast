//! TIDAL 2.49.0 Studio, Profile, Insights, and Upload Folders JSON:API client.

use std::fmt::Write as _;

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::jsonapi::{Document, artwork_href, id_of, identifiers};
use super::{Call, Result, TidalClient};
use crate::api::ApiError;

pub const MAX_MEDIA_BYTES: usize = 8 * 1024 * 1024;
const FOLDER_INCLUDE: &str = "sharingSummary,subject.albums:artists,subject.albums:coverArt,subject.albums:usageRules,subject.folders:preview.subject.albums:coverArt";
const HOME_INCLUDE: &str = "modules.items.studioHomeInsightTiles:items,subject.artist,subject.artist.profileArt,subject.artist.bannerArt,subject.artist.logoArt";
const HOME_MUSIC_INCLUDE: &str = "modules.items.studioHomeMusicTiles:items.albums:coverArt";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StudioHome {
    pub artist_id: u64,
    pub display_name: String,
    pub handle: Option<String>,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub logo_url: Option<String>,
    pub followers: u64,
    pub following: u64,
    pub background_color: Option<String>,
    pub foreground_color: Option<String>,
    pub bio: String,
    pub external_links: SocialLinks,
    pub upload_album_count: u64,
    pub upload_preview_covers: Vec<String>,
    pub streams_28d: u64,
    pub streams_28d_series: Vec<InsightPoint>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SocialLinks {
    pub official_homepage: String,
    pub instagram: String,
    pub tiktok: String,
    pub facebook: String,
    pub twitter: String,
    pub snapchat: String,
}

impl SocialLinks {
    pub fn is_empty(&self) -> bool {
        [
            &self.official_homepage,
            &self.instagram,
            &self.tiktok,
            &self.facebook,
            &self.twitter,
            &self.snapchat,
        ]
        .iter()
        .all(|s| s.trim().is_empty())
    }

    pub fn from_external_links(links: &[Value]) -> Self {
        let mut out = Self::default();
        for link in links {
            let Some(href) = opt_str(&link["href"]) else {
                continue;
            };
            let h = href.trim();
            match link["meta"]["type"].as_str().unwrap_or_default() {
                "OFFICIAL_HOMEPAGE" => out.official_homepage = h.to_string(),
                "INSTAGRAM" => out.instagram = extract_handle(h, &["instagram.com/"]),
                "TIKTOK" => out.tiktok = extract_handle(h, &["tiktok.com/"]),
                "FACEBOOK" => out.facebook = extract_handle(h, &["facebook.com/"]),
                "TWITTER" => out.twitter = extract_handle(h, &["twitter.com/", "x.com/"]),
                "SNAPCHAT" => out.snapchat = extract_handle(h, &["snapchat.com/add/"]),
                _ => {}
            }
        }
        out
    }

    /// The types of the links `before` had that have been emptied since.
    pub fn emptied_since(&self, before: &Self) -> Vec<&'static str> {
        let filled = |links: &Self| {
            [
                (
                    "OFFICIAL_HOMEPAGE",
                    !links.official_homepage.trim().is_empty(),
                ),
                (
                    "INSTAGRAM",
                    !extract_handle(&links.instagram, &["instagram.com/"]).is_empty(),
                ),
                (
                    "TIKTOK",
                    !extract_handle(&links.tiktok, &["tiktok.com/"]).is_empty(),
                ),
                (
                    "FACEBOOK",
                    !extract_handle(&links.facebook, &["facebook.com/"]).is_empty(),
                ),
                (
                    "TWITTER",
                    !extract_handle(&links.twitter, &["twitter.com/", "x.com/"]).is_empty(),
                ),
                (
                    "SNAPCHAT",
                    !extract_handle(&links.snapchat, &["snapchat.com/add/"]).is_empty(),
                ),
            ]
        };
        filled(before)
            .into_iter()
            .zip(filled(self))
            .filter(|((_, had), (_, has))| *had && !*has)
            .map(|((kind, _), _)| kind)
            .collect()
    }

    pub fn to_external_links_json(&self) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(home) = normalize_homepage_url(&self.official_homepage) {
            out.push(json!({"href": home, "meta": {"type": "OFFICIAL_HOMEPAGE"}}));
        }
        let specs: [(&str, &str, &[&str], &str); 5] = [
            (
                "INSTAGRAM",
                "https://www.instagram.com/",
                &["instagram.com/"],
                &self.instagram,
            ),
            (
                "TIKTOK",
                "https://www.tiktok.com/@",
                &["tiktok.com/"],
                &self.tiktok,
            ),
            (
                "FACEBOOK",
                "https://www.facebook.com/",
                &["facebook.com/"],
                &self.facebook,
            ),
            (
                "TWITTER",
                "https://twitter.com/",
                &["twitter.com/", "x.com/"],
                &self.twitter,
            ),
            (
                "SNAPCHAT",
                "https://www.snapchat.com/add/",
                &["snapchat.com/add/"],
                &self.snapchat,
            ),
        ];
        for (kind, base, markers, raw) in specs {
            let handle = extract_handle(raw, markers);
            if !handle.is_empty() {
                out.push(json!({"href": format!("{base}{handle}"), "meta": {"type": kind}}));
            }
        }
        out
    }
}

fn extract_handle(raw: &str, host_markers: &[&str]) -> String {
    let trimmed = raw.trim();
    let tail = host_markers
        .iter()
        .find_map(|marker| trimmed.split_once(marker).map(|(_, rest)| rest))
        .unwrap_or(trimmed);
    tail.trim_matches('/').trim_start_matches('@').to_string()
}

pub(crate) fn normalize_homepage_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return url::Url::parse(trimmed)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
            .map(|u| u.as_str().trim_end_matches('/').to_string());
    }
    if let Some((prefix, _)) = trimmed.split_once(':') {
        let looks_like_scheme = !prefix.is_empty()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        let has_host_before_colon = prefix.contains('/') || prefix.contains('.');
        if looks_like_scheme && !has_host_before_colon {
            return None;
        }
    }
    let candidate = format!("https://{trimmed}");
    url::Url::parse(&candidate)
        .ok()
        .filter(|u| u.scheme() == "https" && u.has_host())
        .map(|u| u.as_str().trim_end_matches('/').to_string())
}

fn validate_path_segment<'a>(label: &str, value: &'a str) -> Result<&'a str> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains("..")
        || value.chars().any(|c| {
            matches!(c, '/' | '\\' | '?' | '#' | '%') || c.is_control() || c.is_whitespace()
        })
    {
        return Err(ApiError::Decode(format!("Invalid {label}")));
    }
    Ok(value)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfilePatch {
    pub name: Option<String>,
    pub handle: Option<String>,
    pub external_links: Option<SocialLinks>,
    /// Types of links emptied here, for TIDAL to remove.
    pub removed_links: Vec<&'static str>,
    pub background_color: Option<String>,
    pub foreground_color: Option<String>,
    pub bio: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileMediaKind {
    Avatar,
    Banner,
    Logo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InsightsRange {
    Days7,
    #[default]
    Days28,
    Months12,
}

impl InsightsRange {
    pub fn window_period(self) -> &'static str {
        match self {
            Self::Days7 => "P7D",
            Self::Days28 => "P28D",
            Self::Months12 => "P12M",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Days7 => "Last 7 days",
            Self::Days28 => "Last 28 days",
            Self::Months12 => "Last 12 months",
        }
    }

    pub fn pill_label(self) -> &'static str {
        match self {
            Self::Days7 => "7 days",
            Self::Days28 => "28 days",
            Self::Months12 => "12 months",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InsightPoint {
    pub date: String,
    pub plays: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InsightsReport {
    pub range: InsightsRange,
    pub start_date: String,
    pub end_date: String,
    pub total_streams: u64,
    pub listeners: u64,
    pub new_followers: u64,
    pub collection_adds: u64,
    pub series: Vec<InsightPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UploadFilter {
    #[default]
    All,
    Yours,
    SharedWithYou,
    Published,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadFolder {
    pub id: String,
    pub name: String,
    pub owner_name: String,
    pub item_count: u64,
    pub private: bool,
    pub preview_covers: Vec<String>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderListing {
    pub folder: Option<UploadFolder>,
    pub folders: Vec<UploadFolder>,
    pub album_ids: Vec<String>,
}

pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim();
    let raw = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
    let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
    let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
    Some((r, g, b))
}

pub fn contrast_ratio(bg_hex: &str, fg_hex: &str) -> Option<f32> {
    let lum = |(r, g, b): (u8, u8, u8)| {
        let lin = |ch: u8| {
            let c = f32::from(ch) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    };
    let (l1, l2) = (lum(parse_hex_rgb(bg_hex)?), lum(parse_hex_rgb(fg_hex)?));
    Some((l1.max(l2) + 0.05) / (l1.min(l2) + 0.05))
}

fn format_folder_date(date: jiff::civil::Date) -> String {
    const M: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mon = usize::try_from(date.month() - 1)
        .ok()
        .and_then(|i| M.get(i))
        .copied()
        .unwrap_or("Jan");
    format!("Folder {:04}-{mon}-{:02}", date.year(), date.day())
}

pub fn default_folder_name_today() -> String {
    format_folder_date(jiff::Zoned::now().date())
}

pub fn validate_media_bytes(
    kind: ProfileMediaKind,
    bytes: &[u8],
) -> std::result::Result<&'static str, String> {
    if bytes.is_empty() {
        return Err("Image file is empty.".into());
    }
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err("Image must be 8 MB or smaller.".into());
    }
    let is_png = bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    match (kind, is_png, is_jpeg) {
        (_, true, _) => Ok("image/png"),
        (ProfileMediaKind::Logo, false, _) => Err("Logo must be a PNG image.".into()),
        (_, false, true) => Ok("image/jpeg"),
        _ => Err("Image must be a JPEG or PNG file.".into()),
    }
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

fn wide_href(art: &Value, width: u64) -> Option<String> {
    let files = art["attributes"]["files"].as_array()?;
    let pick = files.iter().filter_map(|f| {
        let w = f["meta"]["width"].as_u64().unwrap_or(0);
        Some((w.abs_diff(width), f["href"].as_str()?))
    });
    pick.min_by_key(|(d, _)| *d).map(|(_, h)| h.to_string())
}

fn parse_artist(doc: &Document<'_>, artist: &Value) -> StudioHome {
    let a = &artist["attributes"];
    let art = |k, w, wide| {
        let first = doc.related(artist, k).into_iter().next()?;
        if wide {
            wide_href(first, w)
        } else {
            artwork_href(first, w)
        }
    };
    let bio = doc
        .related(artist, "biography")
        .first()
        .and_then(|e| opt_str(&e["attributes"]["text"]));
    let links = a["externalLinks"]
        .as_array()
        .map(Vec::as_slice)
        .map(SocialLinks::from_external_links);
    StudioHome {
        artist_id: id_of(artist).and_then(|id| id.parse().ok()).unwrap_or(0),
        display_name: opt_str(&a["name"]).unwrap_or_default(),
        handle: opt_str(&a["handle"]),
        avatar_url: art("profileArt", 640, false),
        banner_url: art("bannerArt", 1600, true),
        logo_url: art("logoArt", 800, true),
        followers: a["numberOfFollowers"].as_u64().unwrap_or(0),
        following: a["numberOfFollowing"].as_u64().unwrap_or(0),
        background_color: opt_str(&a["backgroundColor"]),
        foreground_color: opt_str(&a["foregroundColor"]),
        bio: bio.unwrap_or_default(),
        external_links: links.unwrap_or_default(),
        ..StudioHome::default()
    }
}

fn parse_insight(entry: &Value) -> Option<InsightsReport> {
    if entry["type"].as_str() != Some("artistStreamsStatistics") {
        return None;
    }
    let a = &entry["attributes"];
    let range = match a["windowPeriod"].as_str()? {
        "P7D" => InsightsRange::Days7,
        "P28D" => InsightsRange::Days28,
        "P12M" => InsightsRange::Months12,
        _ => return None,
    };
    let pts = a["series"]["points"].as_array().into_iter().flatten();
    let series = pts
        .filter_map(|p| {
            let date = p["date"].as_str()?.to_string();
            Some(InsightPoint {
                date,
                plays: p["plays"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    Some(InsightsReport {
        range,
        start_date: opt_str(&a["startDate"]).unwrap_or_default(),
        end_date: opt_str(&a["endDate"]).unwrap_or_default(),
        total_streams: a["plays"]["value"].as_u64().unwrap_or(0),
        listeners: a["listeners"]["value"].as_u64().unwrap_or(0),
        new_followers: a["newFollowers"]["value"].as_u64().unwrap_or(0),
        collection_adds: a["saves"]["value"].as_u64().unwrap_or(0),
        series,
    })
}

/// The Upload tile of Studio's page: how many albums, and the first four
/// covers in the tile's own order, which `included` does not follow.
fn parse_music_tile(root: &Value) -> (u64, Vec<String>) {
    let doc = Document::new(root);
    let included = root["included"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let Some(tile) = included
        .iter()
        .find(|e| e["type"].as_str() == Some("studioHomeMusicTiles"))
    else {
        return (0, Vec::new());
    };
    let albums: Vec<_> = doc
        .related(tile, "items")
        .into_iter()
        .filter(|e| e["type"].as_str() == Some("albums"))
        .collect();
    let count = tile["attributes"]["contentCounts"]["albums"]
        .as_u64()
        .unwrap_or(albums.len() as u64);
    let covers = albums
        .into_iter()
        .filter_map(|album| artwork_href(doc.related(album, "coverArt").first()?, 320))
        .take(4)
        .collect();
    (count, covers)
}

fn parse_insights_doc(root: &Value) -> Vec<InsightsReport> {
    let mut out: Vec<_> = Document::new(root)
        .data()
        .into_iter()
        .filter_map(parse_insight)
        .collect();
    out.sort_by_key(|r| r.range as u8);
    out
}

fn parse_folder(
    doc: &Document<'_>,
    entry: &Value,
    private_hint: Option<bool>,
) -> Option<UploadFolder> {
    let id = id_of(entry)?;
    let a = &entry["attributes"];
    let owner_name = doc
        .related(entry, "owners")
        .into_iter()
        .find_map(|o| {
            let oa = &o["attributes"];
            opt_str(&oa["name"])
                .or_else(|| opt_str(&oa["username"]))
                .or_else(|| {
                    doc.related(o, "artist")
                        .first()
                        .and_then(|v| opt_str(&v["attributes"]["name"]))
                })
        })
        .unwrap_or_default();
    let mut preview_covers = Vec::new();
    for p in doc.related(entry, "preview") {
        for s in doc.related(p, "subject") {
            if preview_covers.len() < 4
                && let Some(art) = doc.related(s, "coverArt").first()
                && let Some(url) = artwork_href(art, 320)
            {
                preview_covers.push(url);
            }
        }
    }
    let count = a["numberOfChildren"]
        .as_u64()
        .or_else(|| a["itemCount"].as_u64())
        .or_else(|| a["numberOfItems"].as_u64());
    let is_public = a["accessType"]
        .as_str()
        .is_some_and(|v| v.eq_ignore_ascii_case("PUBLIC"));
    Some(UploadFolder {
        id,
        name: opt_str(&a["name"]).unwrap_or_default(),
        owner_name,
        item_count: count.unwrap_or(0),
        private: private_hint.unwrap_or(!is_public),
        preview_covers,
        parent_id: identifiers(entry, "location")
            .first()
            .copied()
            .and_then(id_of),
    })
}

fn parse_folder_items_doc(root: &Value) -> FolderListing {
    let doc = Document::new(root);
    let mut listing = FolderListing::default();
    for item in doc.data() {
        let shared = doc
            .related(item, "sharingSummary")
            .first()
            .and_then(|s| s["attributes"]["isShared"].as_bool())
            .unwrap_or(false);
        for subj in identifiers(item, "subject") {
            match subj["type"].as_str() {
                Some("folders") => {
                    if let Some(res) = doc.resource(subj)
                        && let Some(folder) = parse_folder(&doc, res, Some(!shared))
                    {
                        listing.folders.push(folder);
                    }
                }
                Some("albums") => {
                    if let Some(id) = id_of(subj) {
                        listing.album_ids.push(id);
                    }
                }
                _ => {}
            }
        }
    }
    listing
}

fn merge_artist_profile(home: &mut StudioHome, profile: StudioHome) {
    if profile.artist_id != 0 {
        home.artist_id = profile.artist_id;
    }
    if !profile.display_name.is_empty() {
        home.display_name = profile.display_name;
    }
    if profile.handle.is_some() {
        home.handle = profile.handle;
    }
    if profile.avatar_url.is_some() {
        home.avatar_url = profile.avatar_url;
    }
    if profile.banner_url.is_some() {
        home.banner_url = profile.banner_url;
    }
    if profile.logo_url.is_some() {
        home.logo_url = profile.logo_url;
    }
    if profile.followers > 0 {
        home.followers = profile.followers;
    }
    if profile.following > 0 {
        home.following = profile.following;
    }
    if profile.background_color.is_some() {
        home.background_color = profile.background_color;
    }
    if profile.foreground_color.is_some() {
        home.foreground_color = profile.foreground_color;
    }
    if !profile.bio.is_empty() {
        home.bio = profile.bio;
    }
    if !profile.external_links.is_empty() {
        home.external_links = profile.external_links;
    }
}

impl TidalClient {
    async fn studio_write(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<String> {
        let mut call = Call::openapi(method, self.openapi(path));
        if let Some(body) = body {
            call = call.json_api(body);
        }
        Ok(self.send(call).await?.body)
    }

    fn studio_home_call(&self, subject: &str, include: &str) -> Call {
        Call::openapi(Method::GET, self.openapi("dynamicPages"))
            .query("filter[pageType]", "STUDIO_HOME")
            .query("filter[subject]", subject)
            .query("clientVersion", super::CLIENT_VERSION)
            .query("deviceType", "DESKTOP")
            .query("systemType", "DESKTOP")
            .query("locale", "en-US")
            .query("include", include)
    }

    pub async fn studio_home(&self, user_id: u64, artist_id: Option<u64>) -> Result<StudioHome> {
        let subject = format!("users:{user_id}");
        // The profile and the streams have requests of their own, made below,
        // so this one failing leaves them on the page.
        let (raw, failed) = match self
            .get::<Value>(self.studio_home_call(&subject, HOME_INCLUDE))
            .await
        {
            Ok(raw) => (raw, None),
            Err(error) => {
                log::warn!("Studio's home page did not load: {error}");
                (Value::Null, Some(error))
            }
        };
        let doc = Document::new(&raw);
        let inc = raw["included"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let mut home = inc
            .iter()
            .find(|e| e["type"].as_str() == Some("artists"))
            .map(|a| parse_artist(&doc, a))
            .unwrap_or_default();
        if let Some(stat) = inc
            .iter()
            .filter_map(parse_insight)
            .find(|r| r.range == InsightsRange::Days28)
        {
            home.streams_28d = stat.total_streams;
            home.streams_28d_series = stat.series;
        }
        let mcall = self
            .studio_home_call(&subject, HOME_MUSIC_INCLUDE)
            .query("includeLinkage", "subject");
        if let Ok(music) = self.get::<Value>(mcall).await {
            let (count, covers) = parse_music_tile(&music);
            home.upload_album_count = count;
            home.upload_preview_covers = covers;
        }
        if home.upload_album_count == 0
            && let Ok(page) = self.upload_albums(None).await
        {
            home.upload_album_count = page.items.len() as u64;
            home.upload_preview_covers = page
                .items
                .into_iter()
                .filter_map(|a| a.cover)
                .take(4)
                .collect();
        }
        let aid = if home.artist_id != 0 {
            Some(home.artist_id)
        } else if artist_id.is_some() {
            artist_id
        } else {
            self.upload_artist()
                .await
                .ok()
                .flatten()
                .and_then(|a| a.id.parse().ok())
        };
        if let Some(aid) = aid
            && aid != 0
        {
            home.artist_id = aid;
            match self.studio_profile(aid).await {
                Ok(profile) => merge_artist_profile(&mut home, profile),
                Err(error) => log::warn!("Studio's profile did not load: {error}"),
            }
            if home.streams_28d_series.is_empty() {
                match self.artist_insights(aid).await {
                    Ok(reports) => {
                        if let Some(r28) = reports
                            .into_iter()
                            .find(|r| r.range == InsightsRange::Days28)
                        {
                            home.streams_28d = r28.total_streams;
                            home.streams_28d_series = r28.series;
                        }
                    }
                    Err(error) => log::warn!("Studio's streams did not load: {error}"),
                }
            }
        } else if let Some(error) = failed {
            return Err(error);
        }
        Ok(home)
    }

    pub async fn studio_profile(&self, artist_id: u64) -> Result<StudioHome> {
        let call = Call::openapi(Method::GET, self.openapi(&format!("artists/{artist_id}")))
            .query("include", "profileArt,biography,bannerArt,logoArt");
        let root: Value = self.get(call).await?;
        let doc = Document::new(&root);
        Ok(doc
            .data()
            .first()
            .map(|e| parse_artist(&doc, e))
            .unwrap_or_default())
    }

    pub async fn patch_artist_profile(&self, artist_id: u64, patch: &ProfilePatch) -> Result<()> {
        let id = artist_id.to_string();
        if let Some(bio) = &patch.bio {
            let body = json!({"data": {"id": id, "type": "artistBiographies", "attributes": {"text": bio}}});
            self.studio_write(
                Method::PATCH,
                &format!("artistBiographies/{artist_id}"),
                Some(&body),
            )
            .await?;
        }
        let mut attrs = Map::new();
        if let Some(name) = &patch.name {
            attrs.insert("name".into(), json!(name));
        }
        if let Some(handle) = &patch.handle {
            attrs.insert("handle".into(), json!(handle));
        }
        if let Some(links) = &patch.external_links {
            // TIDAL changes the links it is sent by their type and keeps
            // the others: one without an address is removed.
            let mut sent = links.to_external_links_json();
            sent.extend(
                patch
                    .removed_links
                    .iter()
                    .map(|kind| json!({"meta": {"type": kind}})),
            );
            attrs.insert("externalLinks".into(), json!(sent));
        }
        if let Some(bg) = &patch.background_color {
            attrs.insert("backgroundColor".into(), json!(bg));
        }
        if let Some(fg) = &patch.foreground_color {
            attrs.insert("foregroundColor".into(), json!(fg));
        }
        if !attrs.is_empty() {
            let body = json!({"data": {"id": id, "type": "artists", "attributes": attrs}});
            self.studio_write(Method::PATCH, &format!("artists/{artist_id}"), Some(&body))
                .await?;
        }
        Ok(())
    }

    pub async fn set_artist_media(
        &self,
        artist_id: u64,
        kind: ProfileMediaKind,
        media: Option<(std::sync::Arc<[u8]>, String)>,
    ) -> Result<Option<String>> {
        let rel = match kind {
            ProfileMediaKind::Avatar => "profileArt",
            ProfileMediaKind::Banner => "bannerArt",
            ProfileMediaKind::Logo => "logoArt",
        };
        let path = format!("artists/{artist_id}/relationships/{rel}");
        let Some((bytes, _)) = media else {
            self.studio_write(Method::PATCH, &path, Some(&json!({"data": []})))
                .await?;
            return Ok(None);
        };
        let mime = validate_media_bytes(kind, &bytes).map_err(ApiError::Decode)?;
        use md5::Digest;
        let mut hash = String::with_capacity(32);
        for b in md5::Md5::digest(bytes.as_ref()) {
            let _ = write!(&mut hash, "{b:02x}");
        }
        let (artwork_id, link) = self.create_artwork(&hash, bytes.len() as u64).await?;
        self.put_upload(&link, bytes.to_vec(), mime).await?;
        let body = json!({"data": [{"id": artwork_id, "type": "artworks"}]});
        self.studio_write(Method::PATCH, &path, Some(&body)).await?;
        Ok(Some(artwork_id))
    }

    pub async fn report_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
        reason: &str,
        description: &str,
    ) -> Result<()> {
        let body = json!({"data": {
            "type": "userReports",
            "attributes": {"description": description, "reason": reason},
            "relationships": {"reportedResources": {"data": [{"id": entity_id, "type": entity_type}]}}
        }});
        self.studio_write(Method::POST, "userReports", Some(&body))
            .await?;
        Ok(())
    }

    pub async fn artist_insights(&self, artist_id: u64) -> Result<Vec<InsightsReport>> {
        let call = Call::openapi(Method::GET, self.openapi("artistStreamsStatistics"))
            .no_country()
            .query("filter[artist.id]", artist_id)
            .query("include", "topTracks.albums.coverArt,topTracks.artists");
        Ok(parse_insights_doc(&self.get::<Value>(call).await?))
    }

    pub async fn upload_folder_items(
        &self,
        filter: UploadFilter,
        parent_folder_id: Option<&str>,
    ) -> Result<FolderListing> {
        const MAX_FOLDER_ITEM_PAGES: usize = 25;
        let mut base_call = Call::openapi(Method::GET, self.openapi("folderItems"))
            .no_country()
            .query("include", FOLDER_INCLUDE);
        let folder = if let Some(pid) = parent_folder_id {
            let pid = validate_path_segment("folder id", pid)?;
            base_call = base_call.query("filter[parent.id]", pid);
            let fcall = Call::openapi(Method::GET, self.openapi(&format!("folders/{pid}")))
                .no_country()
                .query(
                    "include",
                    "location,owners.artist,preview.subject.albums:coverArt",
                )
                .query("includeLinkage", "owners");
            self.get::<Value>(fcall).await.ok().and_then(|v| {
                let doc = Document::new(&v);
                doc.data().first().and_then(|e| parse_folder(&doc, e, None))
            })
        } else {
            base_call = base_call.query("filter[parent.owners.id]", "me");
            if filter != UploadFilter::Published {
                base_call = base_call.query("filter[parent.isRoot]", "true");
            }
            base_call = match filter {
                UploadFilter::All => base_call,
                UploadFilter::Yours => base_call.query("filter[subject.owners.id]", "me"),
                UploadFilter::SharedWithYou => {
                    base_call.query("filter[subject.owners.id][ne]", "me")
                }
                UploadFilter::Published => base_call
                    .query("filter[subject.albums:published]", "true")
                    .query("filter[subject.owners.id]", "me"),
            };
            None
        };
        let mut listing = FolderListing {
            folder,
            folders: Vec::new(),
            album_ids: Vec::new(),
        };
        let mut seen_folders = std::collections::HashSet::new();
        let mut seen_albums = std::collections::HashSet::new();
        let mut cursor: Option<String> = None;
        for page_index in 0..MAX_FOLDER_ITEM_PAGES {
            let mut call = base_call.clone();
            if let Some(cursor) = &cursor {
                call = call.query("page[cursor]", cursor);
            }
            let raw = match self.get::<Value>(call).await {
                Ok(raw) => raw,
                Err(error) if page_index == 0 => return Err(error),
                Err(error) => {
                    log::debug!("TIDAL folderItems page {} failed: {error}", page_index + 1);
                    break;
                }
            };
            let page = parse_folder_items_doc(&raw);
            let page_empty = page.folders.is_empty() && page.album_ids.is_empty();
            for item in page.folders {
                if seen_folders.insert(item.id.clone()) {
                    listing.folders.push(item);
                }
            }
            for album_id in page.album_ids {
                if seen_albums.insert(album_id.clone()) {
                    listing.album_ids.push(album_id);
                }
            }
            let next = super::jsonapi::next_cursor(&raw);
            if next.is_none() || next.as_deref() == cursor.as_deref() || page_empty {
                break;
            }
            cursor = next;
        }
        Ok(listing)
    }

    pub async fn create_upload_folder(
        &self,
        name: &str,
        parent_folder_id: Option<&str>,
    ) -> Result<UploadFolder> {
        let mut data = json!({"type": "folders", "attributes": {"name": name}});
        if let Some(pid) = parent_folder_id {
            data["relationships"] = json!({"location": {"data": {"id": pid, "type": "folders"}}});
        }
        let raw = self
            .studio_write(Method::POST, "folders", Some(&json!({"data": data})))
            .await?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| ApiError::Decode(e.to_string()))?;
        let doc = Document::new(&val);
        let mut folder = doc
            .data()
            .first()
            .and_then(|e| parse_folder(&doc, e, Some(true)))
            .ok_or_else(|| ApiError::Decode("TIDAL answered without a folder id".into()))?;
        if folder.name.is_empty() {
            folder.name = name.to_string();
        }
        folder.parent_id = folder
            .parent_id
            .or_else(|| parent_folder_id.map(str::to_string));
        Ok(folder)
    }

    pub async fn rename_upload_folder(&self, folder_id: &str, name: &str) -> Result<()> {
        let folder_id = validate_path_segment("folder id", folder_id)?;
        let body =
            json!({"data": {"id": folder_id, "type": "folders", "attributes": {"name": name}}});
        self.studio_write(Method::PATCH, &format!("folders/{folder_id}"), Some(&body))
            .await?;
        Ok(())
    }

    pub async fn delete_upload_folder(&self, folder_id: &str) -> Result<()> {
        let folder_id = validate_path_segment("folder id", folder_id)?;
        self.studio_write(Method::DELETE, &format!("folders/{folder_id}"), None)
            .await?;
        Ok(())
    }

    pub async fn move_folder_item(
        &self,
        folder_item_id: &str,
        target_folder_id: &str,
    ) -> Result<()> {
        let folder_item_id = validate_path_segment("folder item id", folder_item_id)?;
        let target_folder_id = validate_path_segment("target folder id", target_folder_id)?;
        let body = json!({"data": {"id": target_folder_id, "type": "folders"}});
        let path = format!("folderItems/{folder_item_id}/relationships/parent");
        self.studio_write(Method::PATCH, &path, Some(&body)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn social_links_contrast_media_and_folder_date() {
        let links = SocialLinks {
            official_homepage: "https://example.com".into(),
            instagram: "@ig_user".into(),
            tiktok: "@tt_user".into(),
            facebook: "fb.user".into(),
            twitter: "@x_user".into(),
            snapchat: "sc_user".into(),
        };
        let parsed = SocialLinks::from_external_links(&links.to_external_links_json());
        assert_eq!(parsed.instagram, "ig_user");
        assert_eq!(parsed.tiktok, "tt_user");
        assert_eq!(parsed.twitter, "x_user");
        assert_eq!(parsed.snapchat, "sc_user");
        let x_parsed = SocialLinks::from_external_links(&[
            json!({"href": "https://x.com/handle_x/", "meta": {"type": "TWITTER"}}),
        ]);
        assert_eq!(x_parsed.twitter, "handle_x");
        assert!(SocialLinks::default().is_empty());
        assert!((contrast_ratio("#000000", "#FFFFFF").unwrap() - 21.0).abs() < 0.01);
        assert!(contrast_ratio("#584752", "#FFFFFF").unwrap() >= 3.0);
        assert_eq!(contrast_ratio("bad", "#FFFFFF"), None);
        assert_eq!(
            format_folder_date(jiff::civil::date(2026, 12, 26)),
            "Folder 2026-Dec-26"
        );
        assert!(default_folder_name_today().starts_with("Folder "));
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0];
        let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0];
        assert_eq!(
            validate_media_bytes(ProfileMediaKind::Avatar, &png),
            Ok("image/png")
        );
        assert_eq!(
            validate_media_bytes(ProfileMediaKind::Banner, &jpg),
            Ok("image/jpeg")
        );
        assert!(validate_media_bytes(ProfileMediaKind::Logo, &jpg).is_err());
        let oversized = vec![0x89u8; MAX_MEDIA_BYTES + 1];
        assert!(validate_media_bytes(ProfileMediaKind::Avatar, &oversized).is_err());
    }

    #[test]
    fn parses_insights_folders_and_artist_jsonapi() {
        let iv: Value = serde_json::from_str(r#"{"data":[{"id":"s1","type":"artistStreamsStatistics","attributes":{"windowPeriod":"P28D","startDate":"2026-11-28","endDate":"2026-12-25","plays":{"value":42},"listeners":{"status":"SUPPRESSED"},"newFollowers":{"value":3},"saves":{"value":7},"series":{"points":[{"date":"2026-12-25","plays":30}]}}}]}"#).unwrap();
        let ins = parse_insights_doc(&iv);
        assert_eq!(
            (ins.len(), ins[0].total_streams, ins[0].collection_adds),
            (1, 42, 7)
        );

        let fv: Value = serde_json::from_str(r#"{"data":[{"id":"fi1","type":"folderItems","relationships":{"subject":{"data":{"id":"f1","type":"folders"}}}},{"id":"fi2","type":"folderItems","relationships":{"subject":{"data":{"id":"a9","type":"albums"}}}}],"included":[{"id":"f1","type":"folders","attributes":{"name":"Folder 2026-Dec-26","numberOfChildren":2},"relationships":{"owners":{"data":[{"id":"u1","type":"users"}]}}},{"id":"u1","type":"users","attributes":{"username":"Cloud"}}]}"#).unwrap();
        let list = parse_folder_items_doc(&fv);
        assert_eq!(
            (
                list.folders.len(),
                list.folders[0].owner_name.as_str(),
                list.folders[0].item_count
            ),
            (1, "Cloud", 2)
        );
        assert_eq!(list.album_ids, vec!["a9"]);

        let av: Value = serde_json::from_str(r##"{"data":{"id":"59434693","type":"artists","attributes":{"name":"Cloud","handle":"cloud_music","numberOfFollowers":15,"backgroundColor":"#584752","foregroundColor":"#FFFFFF","externalLinks":[{"href":"https://twitter.com/cloud","meta":{"type":"TWITTER"}}]},"relationships":{"biography":{"data":{"id":"59434693","type":"artistBiographies"}},"profileArt":{"data":[{"id":"art1","type":"artworks"}]}}},"included":[{"id":"59434693","type":"artistBiographies","attributes":{"text":"Hello studio"}},{"id":"art1","type":"artworks","attributes":{"files":[{"href":"https://img/640.jpg","meta":{"width":640,"height":640}}]}}]}"##).unwrap();
        let doc = Document::new(&av);
        let p = parse_artist(&doc, doc.data()[0]);
        assert_eq!(
            (
                p.artist_id,
                p.bio.as_str(),
                p.external_links.twitter.as_str()
            ),
            (59434693, "Hello studio", "cloud")
        );
    }

    #[test]
    fn rejects_unsafe_path_segments_and_normalizes_homepage_urls() {
        assert_eq!(
            validate_path_segment("folder id", "550e8400-e29b-41d4-a716-446655440000").unwrap(),
            "550e8400-e29b-41d4-a716-446655440000"
        );
        for bad in [
            "",
            ".",
            "..",
            "../users",
            "a/b",
            "a\\b",
            "id?extra=1",
            "id#frag",
            "id%2f1",
            "id\nnext",
            "a b",
        ] {
            assert!(
                validate_path_segment("folder id", bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }

        assert_eq!(
            normalize_homepage_url("https://example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            normalize_homepage_url("http://example.com/bio").as_deref(),
            Some("http://example.com/bio")
        );
        assert_eq!(
            normalize_homepage_url("example.com/music").as_deref(),
            Some("https://example.com/music")
        );
        assert_eq!(
            normalize_homepage_url("example.com:8443/live").as_deref(),
            Some("https://example.com:8443/live")
        );
        for bad in [
            "",
            "   ",
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "data:text/html,<h1>x</h1>",
            "file:///etc/passwd",
            "vbscript:msgbox(1)",
            "//evil.com/path",
            "https://example.com/has space",
        ] {
            assert_eq!(
                normalize_homepage_url(bad),
                None,
                "expected rejection for {bad:?}"
            );
        }

        let bad_links = SocialLinks {
            official_homepage: "javascript:alert(1)".into(),
            ..SocialLinks::default()
        };
        assert!(bad_links.to_external_links_json().is_empty());

        let bare_links = SocialLinks {
            official_homepage: "artist.example.com".into(),
            ..SocialLinks::default()
        };
        let serialized = bare_links.to_external_links_json();
        assert_eq!(serialized.len(), 1);
        assert_eq!(serialized[0]["href"], "https://artist.example.com");
    }

    #[test]
    fn the_upload_tile_keeps_its_own_order_and_count() {
        let album = |id: &str| json!({"id": id, "type": "albums", "relationships": {"coverArt": {"data": [{"id": id, "type": "artworks"}]}}});
        let art = |id: &str| json!({"id": id, "type": "artworks", "attributes": {"files": [{"href": format!("https://img/{id}"), "meta": {"width": 320, "height": 320}}]}});
        let item = |id: &str| json!({"id": id, "type": "albums"});
        let root = json!({"data": [], "included": [
            album("old"), album("new"), art("old"), art("new"),
            {"id": "t", "type": "studioHomeMusicTiles", "attributes": {"contentCounts": {"albums": 10}},
             "relationships": {"items": {"data": [item("new"), item("old")]}}},
        ]});
        let (count, covers) = parse_music_tile(&root);
        assert_eq!(count, 10);
        assert_eq!(covers, ["https://img/new", "https://img/old"]);
        assert_eq!(parse_music_tile(&Value::Null), (0, Vec::new()));
    }

    #[test]
    fn studio_home_merges_artist_profile_counts_and_theme() {
        let mut home = StudioHome {
            artist_id: 59434693,
            display_name: "Cloud Guy".into(),
            avatar_url: Some("https://img/from-dynamic.jpg".into()),
            followers: 0,
            following: 0,
            upload_album_count: 8,
            upload_preview_covers: vec!["https://img/c1.jpg".into()],
            streams_28d: 42,
            streams_28d_series: vec![InsightPoint {
                date: "2026-12-25".into(),
                plays: 42,
            }],
            ..StudioHome::default()
        };
        let raw: Value = serde_json::from_str(r##"{"data":{"id":"59434693","type":"artists","attributes":{"name":"Cloud Guy","handle":"cloud_guy","numberOfFollowers":2,"numberOfFollowing":21,"backgroundColor":"#584752","foregroundColor":"#FFFFFF","externalLinks":[{"href":"https://instagram.com/cloud","meta":{"type":"INSTAGRAM"}}]}}}"##).unwrap();
        let doc = Document::new(&raw);
        let profile = parse_artist(&doc, doc.data()[0]);
        merge_artist_profile(&mut home, profile);

        assert_eq!(home.followers, 2);
        assert_eq!(home.following, 21);
        assert_eq!(home.handle.as_deref(), Some("cloud_guy"));
        assert_eq!(home.background_color.as_deref(), Some("#584752"));
        assert_eq!(home.foreground_color.as_deref(), Some("#FFFFFF"));
        assert_eq!(home.external_links.instagram, "cloud");
        assert_eq!(
            home.avatar_url.as_deref(),
            Some("https://img/from-dynamic.jpg")
        );
        assert_eq!(home.upload_album_count, 8);
        assert_eq!(home.streams_28d, 42);
        assert_eq!(home.streams_28d_series.len(), 1);
    }

    async fn mock_studio_server(
        replies: Vec<String>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            for body in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 16 * 1024];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.api+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        (base, seen)
    }

    fn mock_studio_client(base: &str) -> TidalClient {
        use crate::auth::tidal::TidalTokens;
        use crate::auth::tidal::tests::{FakeRefresher, grant};
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let client = TidalClient::with_bases(
            http,
            Arc::new(crate::api::NetActivity::default()),
            base,
            base,
            base,
        );
        let far = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let refresher = Arc::new(FakeRefresher {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        client.set_tokens(Some(TidalTokens::new(grant("tok", far), refresher, None)));
        client
    }

    #[tokio::test]
    async fn studio_endpoints_send_dec_2026_params_and_paginate_folder_items() {
        let page1 = r#"{"data":[{"id":"fi1","type":"folderItems","relationships":{"subject":{"data":{"id":"f1","type":"folders"}}}},{"id":"fi2","type":"folderItems","relationships":{"subject":{"data":{"id":"a1","type":"albums"}}}}],"included":[{"id":"f1","type":"folders","attributes":{"name":"First","numberOfChildren":1}}],"links":{"meta":{"nextCursor":"cur-2"}}}"#.to_string();
        let page2 = r#"{"data":[{"id":"fi3","type":"folderItems","relationships":{"subject":{"data":{"id":"f1","type":"folders"}}}},{"id":"fi4","type":"folderItems","relationships":{"subject":{"data":{"id":"a2","type":"albums"}}}}],"included":[{"id":"f1","type":"folders","attributes":{"name":"First","numberOfChildren":1}}],"links":{"self":"/folderItems"}}"#.to_string();
        let (base, seen) = mock_studio_server(vec![
            r#"{"data":[],"included":[]}"#.into(),
            r#"{"data":[],"included":[]}"#.into(),
            r#"{"data":[]}"#.into(),
            r#"{"data":[]}"#.into(),
            r#"{"data":[]}"#.into(),
            page1,
            page2,
        ])
        .await;
        let client = mock_studio_client(&base);

        let _ = client.studio_home(42, None).await.unwrap();
        let _ = client.artist_insights(77).await.unwrap();
        let listing = client
            .upload_folder_items(UploadFilter::All, None)
            .await
            .unwrap();
        assert_eq!(listing.folders.len(), 1);
        assert_eq!(listing.folders[0].id, "f1");
        assert_eq!(listing.album_ids, vec!["a1", "a2"]);

        let reqs = seen.lock().unwrap();
        let dynamic = reqs[0].to_ascii_lowercase();
        assert!(
            reqs[0].starts_with("GET /dynamicPages?")
                && reqs[0].contains("clientVersion=2026.12.15")
                && reqs[0].contains("locale=en-US"),
            "{}",
            reqs[0]
        );
        assert!(
            dynamic.contains("accept: application/vnd.api+json"),
            "{dynamic}"
        );
        assert!(!dynamic.contains("x-tidal-client-version"), "{dynamic}");

        let insights = reqs
            .iter()
            .find(|r| r.starts_with("GET /artistStreamsStatistics?"))
            .unwrap();
        assert!(
            !insights.contains("countryCode="),
            "artistStreamsStatistics must not send countryCode: {insights}"
        );

        let folder_reqs: Vec<&String> = reqs
            .iter()
            .filter(|r| r.starts_with("GET /folderItems?"))
            .collect();
        assert_eq!(folder_reqs.len(), 2, "{folder_reqs:?}");
        assert!(
            !folder_reqs[0].contains("countryCode="),
            "{}",
            folder_reqs[0]
        );
        assert!(
            !folder_reqs[1].contains("countryCode="),
            "{}",
            folder_reqs[1]
        );
        assert!(
            folder_reqs[1].contains("page%5Bcursor%5D=cur-2"),
            "{}",
            folder_reqs[1]
        );
    }

    /// TIDAL changes the links it is given by their type and keeps the rest:
    /// an emptied one goes without an address, as its web player sends it.
    #[tokio::test]
    async fn an_emptied_link_is_sent_without_an_address() {
        let (base, seen) = mock_studio_server(vec![r#"{}"#.into()]).await;
        let mut draft = crate::studio::ProfileEditDraft::from_home(&StudioHome {
            artist_id: 7,
            external_links: SocialLinks {
                official_homepage: "https://example.com".into(),
                instagram: "me".into(),
                tiktok: "me".into(),
                ..SocialLinks::default()
            },
            ..StudioHome::default()
        });
        draft.link.clear();
        draft.socials.instagram.clear();
        mock_studio_client(&base)
            .patch_artist_profile(7, &draft.build_patch())
            .await
            .unwrap();
        let request = seen.lock().unwrap()[0].clone();
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        let sent = body["data"]["attributes"]["externalLinks"]
            .as_array()
            .unwrap();
        for kind in ["OFFICIAL_HOMEPAGE", "INSTAGRAM"] {
            assert!(sent.contains(&json!({"meta": {"type": kind}})), "{sent:?}");
        }
        // One the profile never had is not sent at all.
        assert_eq!(sent.len(), 3, "{sent:?}");
    }
}
