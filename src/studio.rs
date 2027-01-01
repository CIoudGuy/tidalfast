//! Studio, own-profile editing, Insights, and Upload-folder domain state.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::api::ApiError;
use crate::api::tidal::studio::{
    FolderListing, InsightsRange, InsightsReport, MAX_MEDIA_BYTES, ProfileMediaKind, ProfilePatch,
    SocialLinks, StudioHome, UploadFilter, UploadFolder, contrast_ratio, normalize_homepage_url,
};
use crate::backend::ApiResult;
use crate::model::Loadable;

/// Maximum bio length enforced by TIDAL's profile editor.
pub const BIO_MAX_CHARS: usize = 5_000;

/// Default tinted background for the Studio profile card when the user has not
/// configured a custom color theme yet.
pub const DEFAULT_PROFILE_BG: &str = "#584752";
pub const DEFAULT_PROFILE_FG: &str = "#FFFFFF";

/// Minimum WCAG contrast ratio required between profile background and foreground.
pub const MIN_PROFILE_CONTRAST: f32 = 3.0;

/// Normalizes configured profile links into `(label, url)` pairs for display.
pub fn social_link_urls(links: &SocialLinks) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(url) = normalize_homepage_url(&links.official_homepage) {
        out.push(("Website", url));
    }
    for (label, v, prefix) in [
        ("Instagram", &links.instagram, "https://instagram.com/"),
        ("TikTok", &links.tiktok, "https://tiktok.com/@"),
        ("Facebook", &links.facebook, "https://facebook.com/"),
        ("X", &links.twitter, "https://x.com/"),
        ("Snapchat", &links.snapchat, "https://snapchat.com/add/"),
    ] {
        let t = v.trim();
        if t.is_empty() {
            continue;
        }
        let url = if t.starts_with("http://") || t.starts_with("https://") {
            t.to_string()
        } else {
            format!("{prefix}{}", t.trim_start_matches('@'))
        };
        out.push((label, url));
    }
    out
}

/// Active tab on the redesigned own Profile page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileTab {
    #[default]
    All,
    About,
}

/// Active sub-view inside `Dialog::EditProfile`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditProfileSubView {
    #[default]
    Main,
    ColorTheme,
    SocialMedia,
}

/// Which color channel is active in the Color theme editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorTarget {
    #[default]
    Background,
    Foreground,
}

/// Shared image bytes plus validated MIME type (`image/jpeg` or `image/png`).
pub type MediaBytes = (Arc<[u8]>, String);

/// Pending upload or removal for one profile media slot.
///
/// `None` means unchanged; `Some(None)` means remove; `Some(Some((bytes, mime)))`
/// means upload the chosen file.
pub type PendingMediaChange = Option<Option<MediaBytes>>;

/// Result delivered from the background `rfd` image picker thread.
pub struct PickedProfileMedia {
    pub kind: ProfileMediaKind,
    pub payload: Result<Option<MediaBytes>, String>,
}

fn read_bounded_media_file(path: &Path, kind: ProfileMediaKind) -> Result<MediaBytes, String> {
    use std::io::Read as _;

    let meta = std::fs::metadata(path).map_err(|err| format!("Could not read file: {err}"))?;
    if !meta.is_file() {
        return Err("Selected path is not a regular image file.".into());
    }
    if meta.len() > MAX_MEDIA_BYTES as u64 {
        return Err("Image must be 8 MB or smaller.".into());
    }
    let file = std::fs::File::open(path).map_err(|err| format!("Could not read file: {err}"))?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_MEDIA_BYTES));
    file.take(MAX_MEDIA_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Could not read file: {err}"))?;
    let mime = crate::api::tidal::studio::validate_media_bytes(kind, &bytes)?;
    Ok((Arc::from(bytes), mime.to_string()))
}

pub fn pick_profile_media_on_thread(
    ctx: egui::Context,
    slot: Arc<Mutex<Option<PickedProfileMedia>>>,
    kind: ProfileMediaKind,
) {
    let _ = std::thread::Builder::new()
        .name("studio-media-dialog".into())
        .spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(match kind {
                ProfileMediaKind::Avatar => "Choose Avatar",
                ProfileMediaKind::Banner => "Choose Banner",
                ProfileMediaKind::Logo => "Choose Logo (PNG)",
            });
            dialog = match kind {
                ProfileMediaKind::Logo => dialog.add_filter("PNG image", &["png"]),
                ProfileMediaKind::Avatar | ProfileMediaKind::Banner => {
                    dialog.add_filter("Image", &["jpg", "jpeg", "png"])
                }
            };
            let payload = match dialog.pick_file() {
                None => Ok(None),
                Some(path) => read_bounded_media_file(&path, kind).map(Some),
            };
            *slot.lock().unwrap_or_else(|lock| lock.into_inner()) =
                Some(PickedProfileMedia { kind, payload });
            ctx.request_repaint();
        });
}

/// Editable draft state for `Dialog::EditProfile`.
#[derive(Clone, Debug, Default)]
pub struct ProfileEditDraft {
    pub artist_id: u64,
    pub sub_view: EditProfileSubView,
    pub color_target: ColorTarget,
    pub name: String,
    pub orig_name: String,
    pub username: String,
    pub orig_username: String,
    pub link: String,
    pub orig_link: String,
    pub bio: String,
    pub orig_bio: String,
    pub socials: SocialLinks,
    pub orig_socials: SocialLinks,
    pub bg_color: String,
    pub orig_bg_color: String,
    pub fg_color: String,
    pub orig_fg_color: String,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub logo_url: Option<String>,
    pub preview_avatar_uri: Option<String>,
    pub preview_banner_uri: Option<String>,
    pub preview_logo_uri: Option<String>,
    pub pending_avatar: PendingMediaChange,
    pub pending_banner: PendingMediaChange,
    pub pending_logo: PendingMediaChange,
    pub saving: bool,
    pub pending_writes: u32,
    pub error: Option<String>,
}

impl ProfileEditDraft {
    pub fn from_home(home: &StudioHome) -> Self {
        let name = home.display_name.clone();
        let username = home.handle.clone().unwrap_or_default();
        let link = home.external_links.official_homepage.clone();
        let bio = home.bio.clone();
        let socials = home.external_links.clone();
        let bg_color = home
            .background_color
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_PROFILE_BG.to_string());
        let fg_color = home
            .foreground_color
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_PROFILE_FG.to_string());
        Self {
            artist_id: home.artist_id,
            sub_view: EditProfileSubView::Main,
            color_target: ColorTarget::Background,
            orig_name: name.clone(),
            name,
            orig_username: username.clone(),
            username,
            orig_link: link.clone(),
            link,
            orig_bio: bio.clone(),
            bio,
            orig_socials: socials.clone(),
            socials,
            orig_bg_color: bg_color.clone(),
            bg_color,
            orig_fg_color: fg_color.clone(),
            fg_color,
            avatar_url: home.avatar_url.clone(),
            banner_url: home.banner_url.clone(),
            logo_url: home.logo_url.clone(),
            ..Self::default()
        }
    }

    pub fn from_fallback(artist_id: u64, display_name: String, avatar_url: Option<String>) -> Self {
        Self {
            artist_id,
            orig_name: display_name.clone(),
            name: display_name,
            orig_bg_color: DEFAULT_PROFILE_BG.to_string(),
            bg_color: DEFAULT_PROFILE_BG.to_string(),
            orig_fg_color: DEFAULT_PROFILE_FG.to_string(),
            fg_color: DEFAULT_PROFILE_FG.to_string(),
            avatar_url,
            ..Self::default()
        }
    }

    pub fn valid_username(&self) -> bool {
        self.username
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }

    pub fn contrast(&self) -> Option<f32> {
        contrast_ratio(&self.bg_color, &self.fg_color)
    }

    pub fn has_valid_contrast(&self) -> bool {
        self.contrast()
            .is_none_or(|ratio| ratio >= MIN_PROFILE_CONTRAST)
    }

    pub fn bio_remaining(&self) -> usize {
        BIO_MAX_CHARS.saturating_sub(self.bio.chars().count())
    }

    pub fn is_color_dirty(&self) -> bool {
        !self.bg_color.eq_ignore_ascii_case(&self.orig_bg_color)
            || !self.fg_color.eq_ignore_ascii_case(&self.orig_fg_color)
    }

    pub fn is_socials_dirty(&self) -> bool {
        let mut merged = self.socials.clone();
        merged.official_homepage = self.link.trim().to_string();
        merged != self.orig_socials
    }

    pub fn has_pending_media(&self) -> bool {
        self.pending_avatar.is_some()
            || self.pending_banner.is_some()
            || self.pending_logo.is_some()
    }

    pub fn is_dirty(&self) -> bool {
        self.name.trim() != self.orig_name.trim()
            || self.username.trim() != self.orig_username.trim()
            || self.link.trim() != self.orig_link.trim()
            || self.bio != self.orig_bio
            || self.is_color_dirty()
            || self.is_socials_dirty()
            || self.has_pending_media()
    }

    pub fn has_patch_changes(&self) -> bool {
        self.name.trim() != self.orig_name.trim()
            || self.username.trim() != self.orig_username.trim()
            || self.link.trim() != self.orig_link.trim()
            || self.bio != self.orig_bio
            || self.is_color_dirty()
            || self.is_socials_dirty()
    }

    pub fn build_patch(&self) -> ProfilePatch {
        let mut patch = ProfilePatch::default();
        if self.name.trim() != self.orig_name.trim() && !self.name.trim().is_empty() {
            patch.name = Some(self.name.trim().to_string());
        }
        if self.username.trim() != self.orig_username.trim() {
            patch.handle = Some(self.username.trim().to_string());
        }
        if self.is_socials_dirty() {
            let mut socials = self.socials.clone();
            socials.official_homepage = self.link.trim().to_string();
            patch.removed_links = socials.emptied_since(&self.orig_socials);
            patch.external_links = Some(socials);
        }
        if self.is_color_dirty() {
            patch.background_color = Some(self.bg_color.to_ascii_uppercase());
            patch.foreground_color = Some(self.fg_color.to_ascii_uppercase());
        }
        if self.bio != self.orig_bio {
            patch.bio = Some(self.bio.clone());
        }
        patch
    }

    pub fn set_pending_media(
        &mut self,
        kind: ProfileMediaKind,
        change: Option<(Arc<[u8]>, String)>,
        preview_uri: Option<String>,
    ) -> Option<String> {
        match kind {
            ProfileMediaKind::Avatar => {
                if change.is_none() {
                    self.avatar_url = None;
                }
                let prev = std::mem::replace(&mut self.preview_avatar_uri, preview_uri);
                self.pending_avatar = Some(change);
                prev
            }
            ProfileMediaKind::Banner => {
                if change.is_none() {
                    self.banner_url = None;
                }
                let prev = std::mem::replace(&mut self.preview_banner_uri, preview_uri);
                self.pending_banner = Some(change);
                prev
            }
            ProfileMediaKind::Logo => {
                if change.is_none() {
                    self.logo_url = None;
                }
                let prev = std::mem::replace(&mut self.preview_logo_uri, preview_uri);
                self.pending_logo = Some(change);
                prev
            }
        }
    }

    pub fn preview_uris(&self) -> [Option<&str>; 3] {
        [
            self.preview_avatar_uri.as_deref(),
            self.preview_banner_uri.as_deref(),
            self.preview_logo_uri.as_deref(),
        ]
    }

    pub fn effective_media_url(&self, kind: ProfileMediaKind) -> Option<&str> {
        match kind {
            ProfileMediaKind::Avatar => self
                .preview_avatar_uri
                .as_deref()
                .or(self.avatar_url.as_deref()),
            ProfileMediaKind::Banner => self
                .preview_banner_uri
                .as_deref()
                .or(self.banner_url.as_deref()),
            ProfileMediaKind::Logo => self
                .preview_logo_uri
                .as_deref()
                .or(self.logo_url.as_deref()),
        }
    }
}

/// Draft state for `Dialog::ReportProfile`.
#[derive(Clone, Debug, Default)]
pub struct ReportDraft {
    pub entity_type: String,
    pub entity_id: String,
    pub entity_name: String,
    pub reason: String,
    pub description: String,
    pub submitting: bool,
    pub error: Option<String>,
}

/// Backend API requests for Studio, Edit Profile, Insights, and Upload folders.
#[derive(Clone, Debug)]
pub enum StudioRequest {
    LoadHome {
        user_id: u64,
        artist_id: Option<u64>,
    },
    LoadProfile {
        artist_id: u64,
    },
    PatchProfile {
        artist_id: u64,
        patch: ProfilePatch,
    },
    SetMedia {
        artist_id: u64,
        kind: ProfileMediaKind,
        media: Option<(Arc<[u8]>, String)>,
    },
    ReportEntity {
        entity_type: String,
        entity_id: String,
        reason: String,
        description: String,
    },
    LoadInsights {
        artist_id: u64,
    },
    LoadFolderItems {
        filter: UploadFilter,
        parent_folder_id: Option<String>,
    },
    CreateFolder {
        name: String,
        parent_folder_id: Option<String>,
    },
    RenameFolder {
        folder_id: String,
        name: String,
    },
    DeleteFolder {
        folder_id: String,
    },
    MoveFolderItem {
        folder_item_id: String,
        target_folder_id: String,
    },
}

/// Backend API responses for [`StudioRequest`].
#[derive(Debug)]
pub enum StudioResponse {
    Home(ApiResult<StudioHome>),
    Profile(ApiResult<StudioHome>),
    ProfilePatched(ApiResult<()>),
    MediaUpdated {
        kind: ProfileMediaKind,
        result: ApiResult<Option<String>>,
    },
    EntityReported(ApiResult<()>),
    Insights(ApiResult<Vec<InsightsReport>>),
    FolderItems {
        filter: UploadFilter,
        parent_folder_id: Option<String>,
        result: ApiResult<FolderListing>,
    },
    FolderCreated {
        parent_folder_id: Option<String>,
        result: ApiResult<UploadFolder>,
    },
    FolderRenamed {
        folder_id: String,
        name: String,
        result: ApiResult<()>,
    },
    FolderDeleted {
        folder_id: String,
        result: ApiResult<()>,
    },
    FolderItemMoved(ApiResult<()>),
}

impl StudioResponse {
    pub fn is_expired(&self) -> bool {
        fn expired<T>(result: &ApiResult<T>) -> bool {
            matches!(result, Err(ApiError::SignInExpired { .. }))
        }
        match self {
            Self::Home(r) | Self::Profile(r) => expired(r),
            Self::ProfilePatched(r)
            | Self::EntityReported(r)
            | Self::FolderRenamed { result: r, .. }
            | Self::FolderDeleted { result: r, .. }
            | Self::FolderItemMoved(r) => expired(r),
            Self::MediaUpdated { result, .. } => expired(result),
            Self::Insights(r) => expired(r),
            Self::FolderItems { result, .. } => expired(result),
            Self::FolderCreated { result, .. } => expired(result),
        }
    }

    pub fn failed(request: StudioRequest, error: ApiError) -> Self {
        match request {
            StudioRequest::LoadHome { .. } => Self::Home(Err(error)),
            StudioRequest::LoadProfile { .. } => Self::Profile(Err(error)),
            StudioRequest::PatchProfile { .. } => Self::ProfilePatched(Err(error)),
            StudioRequest::SetMedia { kind, .. } => Self::MediaUpdated {
                kind,
                result: Err(error),
            },
            StudioRequest::ReportEntity { .. } => Self::EntityReported(Err(error)),
            StudioRequest::LoadInsights { .. } => Self::Insights(Err(error)),
            StudioRequest::LoadFolderItems {
                filter,
                parent_folder_id,
            } => Self::FolderItems {
                filter,
                parent_folder_id,
                result: Err(error),
            },
            StudioRequest::CreateFolder {
                parent_folder_id, ..
            } => Self::FolderCreated {
                parent_folder_id,
                result: Err(error),
            },
            StudioRequest::RenameFolder { folder_id, name } => Self::FolderRenamed {
                folder_id,
                name,
                result: Err(error),
            },
            StudioRequest::DeleteFolder { folder_id } => Self::FolderDeleted {
                folder_id,
                result: Err(error),
            },
            StudioRequest::MoveFolderItem { .. } => Self::FolderItemMoved(Err(error)),
        }
    }
}

/// UI actions targeting Studio, Profile editing, Insights, and Upload recording.
#[derive(Clone, Debug)]
pub enum StudioAction {
    ReloadHome,
    ReloadInsights,
    SelectInsightsRange(InsightsRange),
    SetProfileTab(ProfileTab),
    OpenRecord,
    CreateRootFolder,
    PickProfileMedia(ProfileMediaKind),
    RemoveProfileMedia(ProfileMediaKind),
    SaveProfile,
    OpenReportProfile {
        entity_type: String,
        entity_id: String,
        entity_name: String,
    },
    SubmitReport,
}

/// Application state owned by Studio, Insights, Profile Edit, and Upload Folders.
#[derive(Default)]
pub struct StudioState {
    pub home: Loadable<StudioHome>,
    pub insights: Loadable<Vec<InsightsReport>>,
    pub insights_range: InsightsRange,
    pub profile_tab: ProfileTab,
    pub edit_draft: Option<ProfileEditDraft>,
    pub report_draft: Option<ReportDraft>,
    pub media_picking: Option<ProfileMediaKind>,
    pub media_picked: Arc<Mutex<Option<PickedProfileMedia>>>,
    pub preview_serial: u64,
    pub registered_preview_uris: Vec<String>,
    pub pending_recordings: Vec<PathBuf>,
    pub upload_filter: UploadFilter,
    pub root_listing: Loadable<FolderListing>,
    pub folder_listings: HashMap<String, Loadable<FolderListing>>,
    pub known_folders: HashMap<String, UploadFolder>,
    pub folder_toast: Option<String>,
    pub record: crate::ui::upload_record::RecordOverlayState,
}

impl StudioState {
    pub fn reset(&mut self) {
        self.record.close();
        for path in self.pending_recordings.drain(..) {
            let _ = std::fs::remove_file(path);
        }
        let preview_serial = self.preview_serial;
        let registered_preview_uris = std::mem::take(&mut self.registered_preview_uris);
        *self = Self::default();
        self.preview_serial = preview_serial;
        self.registered_preview_uris = registered_preview_uris;
    }

    pub fn insights_report(&self, range: InsightsRange) -> Option<&InsightsReport> {
        self.insights
            .get()?
            .iter()
            .find(|report| report.range == range)
    }

    pub fn next_preview_uri(&mut self, kind: ProfileMediaKind, ext: &str) -> String {
        self.preview_serial = self.preview_serial.wrapping_add(1);
        let tag = match kind {
            ProfileMediaKind::Avatar => "avatar",
            ProfileMediaKind::Banner => "banner",
            ProfileMediaKind::Logo => "logo",
        };
        format!("bytes://studio-{tag}-{}.{ext}", self.preview_serial)
    }

    pub fn folder_meta(&self, folder_id: &str) -> Option<&UploadFolder> {
        self.folder_listings
            .get(folder_id)
            .and_then(|l| l.get())
            .and_then(|listing| listing.folder.as_ref())
            .or_else(|| self.known_folders.get(folder_id))
    }
}

impl Drop for StudioState {
    fn drop(&mut self) {
        self.record.close();
        for path in self.pending_recordings.drain(..) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_edit_draft_validates_username_bio_and_dirty_patch() {
        let mut draft = ProfileEditDraft::from_fallback(42, "Cloud Guy".into(), None);
        assert!(!draft.is_dirty());
        assert!(draft.valid_username());
        assert_eq!(draft.bio_remaining(), BIO_MAX_CHARS);

        draft.username = "cloud_guy_99".into();
        assert!(draft.valid_username());
        assert!(draft.is_dirty());

        draft.username = "Invalid-Name!".into();
        assert!(!draft.valid_username());

        draft.username = "cloud_guy".into();
        draft.bio = "Making music".into();
        draft.link = "https://example.com".into();
        draft.socials.instagram = "cloudguy".into();
        let patch = draft.build_patch();
        assert_eq!(patch.handle.as_deref(), Some("cloud_guy"));
        assert_eq!(patch.bio.as_deref(), Some("Making music"));
        let links = patch.external_links.expect("external links patched");
        assert_eq!(links.official_homepage, "https://example.com");
        assert_eq!(links.instagram, "cloudguy");
    }

    #[test]
    fn bounded_media_reader_enforces_regular_file_and_size_cap() {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-studio-media-test-{}",
            crate::play_report::uuid_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // Directories are not regular files.
        assert!(read_bounded_media_file(&dir, ProfileMediaKind::Avatar).is_err());

        // Valid small PNG succeeds.
        let ok_path = dir.join("ok.png");
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0];
        std::fs::write(&ok_path, png).unwrap();
        let (bytes, mime) = read_bounded_media_file(&ok_path, ProfileMediaKind::Logo).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes.as_ref(), png.as_slice());

        // Files larger than MAX_MEDIA_BYTES are rejected before reading into RAM.
        let big_path = dir.join("big.png");
        let big = std::fs::File::create(&big_path).unwrap();
        big.set_len(MAX_MEDIA_BYTES as u64 + 1).unwrap();
        assert!(read_bounded_media_file(&big_path, ProfileMediaKind::Avatar).is_err());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn studio_state_reset_unlinks_tracked_recordings_and_preserves_preview_cleanup() {
        let rec = std::env::temp_dir().join(format!(
            "tidalfast-studio-reset-test-{}.wav",
            crate::play_report::uuid_v4()
        ));
        std::fs::write(&rec, b"RIFF").unwrap();
        let mut state = StudioState::default();
        state.pending_recordings.push(rec.clone());
        state
            .registered_preview_uris
            .push("bytes://studio-avatar-1.png".into());
        state.reset();
        assert!(!rec.exists());
        assert_eq!(
            state.registered_preview_uris,
            vec!["bytes://studio-avatar-1.png"]
        );
    }
}
