//! App-level Studio, Profile editing, Insights, and Upload-folder orchestration.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::api::tidal::studio::{ProfileMediaKind, UploadFilter, default_folder_name_today};
use crate::studio::{
    ProfileEditDraft, ReportDraft, StudioAction, StudioRequest, StudioResponse,
    pick_profile_media_on_thread,
};
use crate::ui::upload_record::RecordOverlayResult;
use crate::ui::uploads::UploadFolderAction;
use crate::uploads::{UploadAction, UploadDialog};

static STALE_RECORDINGS_PRUNED: AtomicBool = AtomicBool::new(false);

impl App {
    fn studio_user_id(&self) -> Option<u64> {
        self.user_id().and_then(|id| id.parse::<u64>().ok())
    }

    fn studio_artist_id(&self) -> Option<u64> {
        self.studio
            .home
            .get()
            .map(|home| home.artist_id)
            .filter(|&id| id > 0)
            .or_else(|| self.own_artist_id().and_then(|id| id.parse::<u64>().ok()))
    }

    pub fn ensure_studio(&mut self) {
        if !self.network_reachable || !self.is_connected() {
            return;
        }
        self.ensure_uploads();
        if self.studio.home.needs_load()
            && let Some(user_id) = self.studio_user_id()
        {
            self.studio.home = Loadable::Loading;
            self.backend
                .api(ApiRequest::Studio(StudioRequest::LoadHome {
                    user_id,
                    artist_id: self.studio_artist_id(),
                }));
        }
        if self.studio.root_listing.needs_load() {
            self.load_upload_folder_items(self.studio.upload_filter, None);
        }
    }

    pub fn ensure_insights(&mut self) {
        if !self.network_reachable || !self.is_connected() {
            return;
        }
        if let Some(artist_id) = self.studio_artist_id() {
            if self.studio.insights.needs_load() {
                self.studio.insights = Loadable::Loading;
                self.backend
                    .api(ApiRequest::Studio(StudioRequest::LoadInsights {
                        artist_id,
                    }));
            }
        } else {
            self.ensure_studio();
        }
    }

    pub fn ensure_upload_folders(&mut self, parent_folder_id: Option<&str>) {
        if !self.network_reachable || !self.is_connected() {
            return;
        }
        self.ensure_uploads();
        let needs = match parent_folder_id {
            None => self.studio.root_listing.needs_load(),
            Some(id) => self
                .studio
                .folder_listings
                .get(id)
                .is_none_or(Loadable::needs_load),
        };
        if needs {
            let filter = if parent_folder_id.is_some() {
                UploadFilter::All
            } else {
                self.studio.upload_filter
            };
            self.load_upload_folder_items(filter, parent_folder_id.map(str::to_string));
        }
    }

    pub(crate) fn load_upload_folder_items(
        &mut self,
        filter: UploadFilter,
        parent_folder_id: Option<String>,
    ) {
        if !self.network_reachable || !self.is_connected() {
            return;
        }
        match &parent_folder_id {
            None => self.studio.root_listing = Loadable::Loading,
            Some(id) => {
                self.studio
                    .folder_listings
                    .insert(id.clone(), Loadable::Loading);
            }
        }
        self.backend
            .api(ApiRequest::Studio(StudioRequest::LoadFolderItems {
                filter,
                parent_folder_id,
            }));
    }

    pub fn open_edit_profile(&mut self) {
        let draft = if let Some(home) = self.studio.home.get() {
            ProfileEditDraft::from_home(home)
        } else {
            let artist_id = self.studio_artist_id().unwrap_or(0);
            let avatar = self
                .user
                .as_ref()
                .and_then(|user| pick_image(&user.images, 320).map(str::to_string));
            ProfileEditDraft::from_fallback(artist_id, self.user_display_name(), avatar)
        };
        self.studio.edit_draft = Some(draft);
        self.dialog = Some(Dialog::EditProfile);
        if self.network_reachable && self.is_connected() {
            if let Some(artist_id) = self.studio_artist_id() {
                self.backend
                    .api(ApiRequest::Studio(StudioRequest::LoadProfile { artist_id }));
            } else if let Some(user_id) = self.studio_user_id() {
                self.backend
                    .api(ApiRequest::Studio(StudioRequest::LoadHome {
                        user_id,
                        artist_id: None,
                    }));
            }
        }
    }

    pub fn open_report_profile(
        &mut self,
        entity_type: String,
        entity_id: String,
        entity_name: String,
    ) {
        self.studio.report_draft = Some(ReportDraft {
            entity_type,
            entity_id,
            entity_name,
            reason: "INAPPROPRIATE_CONTENT".to_string(),
            description: String::new(),
            submitting: false,
            error: None,
        });
        self.dialog = Some(Dialog::ReportProfile);
    }

    pub(super) fn poll_studio(&mut self, ctx: &egui::Context) {
        if !cfg!(test) && !STALE_RECORDINGS_PRUNED.swap(true, Ordering::Relaxed) {
            std::thread::spawn(crate::studio_record::prune_stale_recordings);
        }
        self.cleanup_pending_recordings();
        let picked = self.studio.media_picking.is_some().then(|| {
            self.studio
                .media_picked
                .lock()
                .unwrap_or_else(|lock| lock.into_inner())
                .take()
        });
        if let Some(Some(picked)) = picked {
            self.studio.media_picking = None;
            match picked.payload {
                Ok(Some((bytes, mime))) => {
                    if self.studio.edit_draft.is_some() {
                        let ext = if mime == "image/png" { "png" } else { "jpg" };
                        let uri = self.studio.next_preview_uri(picked.kind, ext);
                        ctx.include_bytes(uri.clone(), std::sync::Arc::clone(&bytes));
                        self.studio.registered_preview_uris.push(uri.clone());
                        if let Some(draft) = self.studio.edit_draft.as_mut() {
                            draft.error = None;
                            if let Some(old_uri) =
                                draft.set_pending_media(picked.kind, Some((bytes, mime)), Some(uri))
                            {
                                ctx.forget_image(&old_uri);
                                self.studio
                                    .registered_preview_uris
                                    .retain(|u| *u != old_uri);
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    if let Some(draft) = self.studio.edit_draft.as_mut() {
                        draft.error = Some(err);
                    } else {
                        self.toast_error(err);
                    }
                }
            }
        }
        self.forget_unused_studio_previews(ctx);
    }

    fn forget_unused_studio_previews(&mut self, ctx: &egui::Context) {
        let dialog_open = matches!(self.dialog, Some(Dialog::EditProfile));
        if !dialog_open
            && self
                .studio
                .edit_draft
                .as_ref()
                .is_some_and(|draft| !draft.saving)
        {
            self.studio.edit_draft = None;
        }
        if self.studio.registered_preview_uris.is_empty() {
            return;
        }
        let active = self
            .studio
            .edit_draft
            .as_ref()
            .filter(|draft| dialog_open || draft.saving)
            .map(ProfileEditDraft::preview_uris)
            .unwrap_or([None, None, None]);
        self.studio.registered_preview_uris.retain(|uri| {
            let keep = active.iter().flatten().any(|a| *a == uri.as_str());
            if !keep {
                ctx.forget_image(uri);
            }
            keep
        });
    }

    fn recording_still_in_use(&self, path: &std::path::Path) -> bool {
        let in_actions = self.actions.iter().any(|action| match action {
            Action::Upload(
                UploadAction::Chosen(files)
                | UploadAction::AsSingle(files)
                | UploadAction::ChooseExisting(files)
                | UploadAction::AddTo { files, .. },
            ) => files.iter().any(|f| f == path),
            _ => false,
        });
        if in_actions {
            return true;
        }
        let in_dialog = match &self.dialog {
            Some(Dialog::Upload(upload_dialog)) => match upload_dialog.as_ref() {
                UploadDialog::Organize { files } | UploadDialog::AddToExisting { files, .. } => {
                    files.iter().any(|f| f == path)
                }
                _ => false,
            },
            Some(Dialog::UploadArtistOnboarding { pending_files, .. }) => {
                pending_files.iter().any(|f| f == path)
            }
            _ => false,
        };
        if in_dialog {
            return true;
        }
        self.uploads
            .files
            .iter()
            .any(|file| file.path == path && file.busy())
    }

    fn cleanup_pending_recordings(&mut self) {
        if self.studio.pending_recordings.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.studio.pending_recordings.len() {
            if self.recording_still_in_use(&self.studio.pending_recordings[i]) {
                i += 1;
            } else {
                let path = self.studio.pending_recordings.swap_remove(i);
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub(super) fn handle_studio_action(&mut self, action: StudioAction, ctx: &egui::Context) {
        match action {
            StudioAction::ReloadHome => {
                self.studio.home = Loadable::NotLoaded;
                self.ensure_studio();
            }
            StudioAction::ReloadInsights => {
                self.studio.insights = Loadable::NotLoaded;
                self.ensure_insights();
            }
            StudioAction::SelectInsightsRange(range) => {
                self.studio.insights_range = range;
                self.ensure_insights();
            }
            StudioAction::SetProfileTab(tab) => self.studio.profile_tab = tab,
            StudioAction::OpenRecord => self.studio.record.open(),
            StudioAction::CreateRootFolder => {
                let name = default_folder_name_today();
                self.backend
                    .api(ApiRequest::Studio(StudioRequest::CreateFolder {
                        name,
                        parent_folder_id: None,
                    }));
            }
            StudioAction::PickProfileMedia(kind) => {
                if self.studio.media_picking.is_some() {
                    return;
                }
                self.studio.media_picking = Some(kind);
                pick_profile_media_on_thread(
                    ctx.clone(),
                    std::sync::Arc::clone(&self.studio.media_picked),
                    kind,
                );
            }
            StudioAction::RemoveProfileMedia(kind) => {
                if let Some(draft) = self.studio.edit_draft.as_mut()
                    && let Some(old_uri) = draft.set_pending_media(kind, None, None)
                {
                    ctx.forget_image(&old_uri);
                    self.studio
                        .registered_preview_uris
                        .retain(|u| *u != old_uri);
                }
            }
            StudioAction::SaveProfile => self.save_profile_draft(),
            StudioAction::OpenReportProfile {
                entity_type,
                entity_id,
                entity_name,
            } => self.open_report_profile(entity_type, entity_id, entity_name),
            StudioAction::SubmitReport => self.submit_report_draft(),
        }
    }

    fn save_profile_draft(&mut self) {
        let fallback_artist_id = self.studio_artist_id();
        let Some(draft) = self.studio.edit_draft.as_mut() else {
            return;
        };
        if draft.saving || !draft.is_dirty() {
            return;
        }
        if !draft.valid_username() {
            draft.error = Some("Use only the letters a-z, numbers 0-9 and underscores.".into());
            return;
        }
        if !draft.has_valid_contrast() {
            draft.error = Some("Choose colors with higher contrast (at least 3:1).".into());
            return;
        }
        let artist_id = if draft.artist_id > 0 {
            draft.artist_id
        } else {
            match fallback_artist_id {
                Some(id) => id,
                None => {
                    draft.error = Some("No artist profile is linked to this account yet.".into());
                    return;
                }
            }
        };
        draft.artist_id = artist_id;
        draft.error = None;
        let mut requests = Vec::new();
        if draft.has_patch_changes() {
            requests.push(StudioRequest::PatchProfile {
                artist_id,
                patch: draft.build_patch(),
            });
        }
        // Kept until TIDAL takes it, so Save can send a failed one again.
        for (kind, pending) in [
            (ProfileMediaKind::Avatar, draft.pending_avatar.clone()),
            (ProfileMediaKind::Banner, draft.pending_banner.clone()),
            (ProfileMediaKind::Logo, draft.pending_logo.clone()),
        ] {
            if let Some(media) = pending {
                requests.push(StudioRequest::SetMedia {
                    artist_id,
                    kind,
                    media,
                });
            }
        }
        if requests.is_empty() {
            return;
        }
        draft.saving = true;
        draft.pending_writes = requests.len() as u32;
        for req in requests {
            self.backend.api(ApiRequest::Studio(req));
        }
    }

    fn submit_report_draft(&mut self) {
        let Some(draft) = self.studio.report_draft.as_mut() else {
            return;
        };
        if draft.submitting {
            return;
        }
        draft.submitting = true;
        draft.error = None;
        let req = StudioRequest::ReportEntity {
            entity_type: draft.entity_type.clone(),
            entity_id: draft.entity_id.clone(),
            reason: draft.reason.clone(),
            description: draft.description.trim().to_string(),
        };
        self.backend.api(ApiRequest::Studio(req));
    }

    pub fn handle_upload_folder_actions(&mut self, actions: Vec<UploadFolderAction>) {
        let current_folder = match self.page() {
            Page::UploadFolder(id) => Some(id.clone()),
            _ => None,
        };
        for action in actions {
            match action {
                UploadFolderAction::SetFilter(filter) => {
                    self.studio.upload_filter = filter;
                    self.load_upload_folder_items(filter, None);
                }
                UploadFolderAction::CreateFolder => {
                    let name = default_folder_name_today();
                    self.backend
                        .api(ApiRequest::Studio(StudioRequest::CreateFolder {
                            name,
                            parent_folder_id: current_folder.clone(),
                        }));
                }
                UploadFolderAction::OpenFolder(folder) => {
                    let id = folder.id.clone();
                    self.studio.known_folders.insert(id.clone(), folder);
                    self.actions.push(Action::Open(Page::UploadFolder(id)));
                }
                UploadFolderAction::BackToRoot => {
                    self.actions.push(Action::Open(Page::Uploads));
                }
                UploadFolderAction::RenameFolder(folder_id, name) => {
                    let trimmed = name.trim().to_string();
                    if !trimmed.is_empty() {
                        self.backend
                            .api(ApiRequest::Studio(StudioRequest::RenameFolder {
                                folder_id,
                                name: trimmed,
                            }));
                    }
                }
                UploadFolderAction::DeleteFolder(folder_id) => {
                    self.backend
                        .api(ApiRequest::Studio(StudioRequest::DeleteFolder {
                            folder_id,
                        }));
                }
                UploadFolderAction::OpenRecord => {
                    self.studio.record.open();
                }
                UploadFolderAction::DismissToast => {
                    self.studio.folder_toast = None;
                }
            }
        }
    }

    pub fn handle_record_overlay_result(&mut self, result: RecordOverlayResult) {
        if let RecordOverlayResult::Recorded(path) = result {
            self.studio.pending_recordings.push(path.clone());
            self.actions
                .push(Action::Upload(UploadAction::Chosen(vec![path])));
        }
    }

    pub(super) fn handle_studio_response(&mut self, response: StudioResponse) {
        // Edit profile's own read is of the artist alone.
        let artist_only = matches!(response, StudioResponse::Profile(_));
        match response {
            StudioResponse::Home(result) | StudioResponse::Profile(result) => match result {
                Ok(mut home) => {
                    let artist_id = home.artist_id;
                    if let Some(draft) = self.studio.edit_draft.as_mut()
                        && !draft.is_dirty()
                        && !draft.saving
                    {
                        let sub = draft.sub_view;
                        let target = draft.color_target;
                        let mut fresh = ProfileEditDraft::from_home(&home);
                        fresh.sub_view = sub;
                        fresh.color_target = target;
                        *draft = fresh;
                    }
                    if artist_only {
                        // The counts stay as the page read them; a page not
                        // read yet is left to its own read.
                        let Some(page) = self.studio.home.get() else {
                            return;
                        };
                        home.upload_album_count = page.upload_album_count;
                        home.upload_preview_covers = page.upload_preview_covers.clone();
                        home.streams_28d = page.streams_28d;
                        home.streams_28d_series = page.streams_28d_series.clone();
                    }
                    self.studio.home = Loadable::Loaded(home);
                    if matches!(self.page(), Page::Insights)
                        && self.studio.insights.needs_load()
                        && artist_id > 0
                    {
                        self.ensure_insights();
                    }
                }
                Err(error) => {
                    if self.studio.home.get().is_none() {
                        self.studio.home =
                            Loadable::Failed(friendly_api_error(self.locale, &error));
                    }
                }
            },
            StudioResponse::ProfilePatched(result) => {
                self.finish_profile_write(result.map(|_| None), None);
            }
            StudioResponse::MediaUpdated { kind, result } => {
                self.finish_profile_write(result, Some(kind));
            }
            StudioResponse::EntityReported(result) => match result {
                Ok(()) => {
                    self.studio.report_draft = None;
                    if matches!(self.dialog, Some(Dialog::ReportProfile)) {
                        self.dialog = None;
                    }
                    self.toast("Report submitted");
                }
                Err(error) => {
                    if let Some(draft) = self.studio.report_draft.as_mut() {
                        draft.submitting = false;
                        draft.error = Some(friendly_api_error(self.locale, &error));
                    }
                }
            },
            StudioResponse::Insights(result) => match result {
                Ok(reports) => self.studio.insights = Loadable::Loaded(reports),
                Err(error) => {
                    self.studio.insights =
                        Loadable::Failed(friendly_api_error(self.locale, &error));
                }
            },
            StudioResponse::FolderItems {
                filter,
                parent_folder_id,
                result,
            } => {
                let value = match result {
                    Ok(listing) => {
                        if let Some(folder) = &listing.folder {
                            self.studio
                                .known_folders
                                .insert(folder.id.clone(), folder.clone());
                        }
                        for folder in &listing.folders {
                            self.studio
                                .known_folders
                                .insert(folder.id.clone(), folder.clone());
                        }
                        Loadable::Loaded(listing)
                    }
                    Err(error) => Loadable::Failed(friendly_api_error(self.locale, &error)),
                };
                match parent_folder_id {
                    None if filter == self.studio.upload_filter => self.studio.root_listing = value,
                    None => {}
                    Some(id) => {
                        self.studio.folder_listings.insert(id, value);
                    }
                }
            }
            StudioResponse::FolderCreated {
                parent_folder_id,
                result,
            } => match result {
                Ok(folder) => {
                    self.studio
                        .known_folders
                        .insert(folder.id.clone(), folder.clone());
                    self.studio.folder_toast = Some("Folder created".to_string());
                    let filter = if parent_folder_id.is_some() {
                        UploadFilter::All
                    } else {
                        self.studio.upload_filter
                    };
                    self.load_upload_folder_items(filter, parent_folder_id);
                }
                Err(error) => self.toast_error(friendly_api_error(self.locale, &error)),
            },
            StudioResponse::FolderRenamed {
                folder_id,
                name,
                result,
            } => match result {
                Ok(()) => {
                    if let Some(folder) = self.studio.known_folders.get_mut(&folder_id) {
                        folder.name = name.clone();
                    }
                    if let Some(Loadable::Loaded(listing)) =
                        self.studio.folder_listings.get_mut(&folder_id)
                        && let Some(folder) = listing.folder.as_mut()
                    {
                        folder.name = name.clone();
                    }
                    // The pages of the folders around it list it too.
                    for listing in self.studio.folder_listings.values_mut() {
                        if let Loadable::Loaded(listing) = listing {
                            for folder in &mut listing.folders {
                                if folder.id == folder_id {
                                    folder.name = name.clone();
                                }
                            }
                        }
                    }
                    self.studio.folder_toast = Some("Folder renamed".to_string());
                    self.load_upload_folder_items(self.studio.upload_filter, None);
                }
                Err(error) => self.toast_error(friendly_api_error(self.locale, &error)),
            },
            StudioResponse::FolderDeleted { folder_id, result } => match result {
                Ok(()) => {
                    self.studio.known_folders.remove(&folder_id);
                    self.studio.folder_listings.remove(&folder_id);
                    for listing in self.studio.folder_listings.values_mut() {
                        if let Loadable::Loaded(listing) = listing {
                            listing.folders.retain(|folder| folder.id != folder_id);
                        }
                    }
                    if matches!(self.page(), Page::UploadFolder(open) if open == &folder_id) {
                        self.open(Page::Uploads);
                    }
                    self.studio.folder_toast = Some("Folder deleted".to_string());
                    self.load_upload_folder_items(self.studio.upload_filter, None);
                }
                Err(error) => self.toast_error(friendly_api_error(self.locale, &error)),
            },
            StudioResponse::FolderItemMoved(result) => match result {
                Ok(()) => {
                    self.studio.folder_toast = Some("Item moved".to_string());
                    self.load_upload_folder_items(self.studio.upload_filter, None);
                }
                Err(error) => self.toast_error(friendly_api_error(self.locale, &error)),
            },
        }
    }

    fn finish_profile_write(
        &mut self,
        result: crate::backend::ApiResult<Option<String>>,
        media_kind: Option<ProfileMediaKind>,
    ) {
        let mut completed_ok = false;
        if let Some(draft) = self.studio.edit_draft.as_mut() {
            draft.pending_writes = draft.pending_writes.saturating_sub(1);
            match result {
                Ok(new_url) => {
                    if let Some(kind) = media_kind {
                        match kind {
                            ProfileMediaKind::Avatar => draft.pending_avatar = None,
                            ProfileMediaKind::Banner => draft.pending_banner = None,
                            ProfileMediaKind::Logo => draft.pending_logo = None,
                        }
                        let resolved = new_url.filter(|u| u.starts_with("http"));
                        if resolved.is_some() {
                            match kind {
                                ProfileMediaKind::Avatar => draft.avatar_url = resolved,
                                ProfileMediaKind::Banner => draft.banner_url = resolved,
                                ProfileMediaKind::Logo => draft.logo_url = resolved,
                            }
                        }
                    }
                }
                Err(error) => {
                    draft.error = Some(friendly_api_error(self.locale, &error));
                }
            }
            if draft.pending_writes == 0 {
                draft.saving = false;
                completed_ok = draft.error.is_none();
            }
        }
        if completed_ok {
            self.studio.edit_draft = None;
            if matches!(self.dialog, Some(Dialog::EditProfile)) {
                self.dialog = None;
            }
            self.toast("Profile updated");
            self.studio.home = Loadable::NotLoaded;
            self.ensure_studio();
            if let Some(artist_id) = self.own_artist_id().map(str::to_string) {
                self.artist_pages.remove(&artist_id);
                if matches!(self.page(), Page::Artist(id) if id == &artist_id) {
                    self.ensure_loaded(Page::Artist(artist_id));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tidal::studio::{FolderListing, UploadFolder};
    use crate::app::AppOptions;
    use crate::model::Loadable;
    use crate::paths::AppDirs;
    use crate::settings::Settings;
    use fastframe_shell::Waker;

    fn app() -> App {
        let root = crate::paths::unique_test_dir("studio-folders");
        let mut app = App::new(
            &Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        );
        app.backend.set_offline(true);
        app
    }

    fn folder(id: &str, name: &str) -> UploadFolder {
        UploadFolder {
            id: id.into(),
            name: name.into(),
            ..UploadFolder::default()
        }
    }

    /// The page of a folder lists its own folders from what was read of it:
    /// renaming or deleting one of them shows there at once.
    #[test]
    fn a_folder_inside_a_folder_is_renamed_and_deleted_on_its_parents_page() {
        let mut app = app();
        app.studio.folder_listings.insert(
            "a".into(),
            Loadable::Loaded(FolderListing {
                folder: Some(folder("a", "A")),
                folders: vec![folder("b", "B"), folder("c", "C")],
                ..FolderListing::default()
            }),
        );
        let names = |app: &App| {
            app.studio.folder_listings["a"]
                .get()
                .unwrap()
                .folders
                .iter()
                .map(|folder| folder.name.clone())
                .collect::<Vec<_>>()
        };
        app.handle_studio_response(StudioResponse::FolderRenamed {
            folder_id: "b".into(),
            name: "New".into(),
            result: Ok(()),
        });
        assert_eq!(names(&app), ["New", "C"]);
        app.handle_studio_response(StudioResponse::FolderDeleted {
            folder_id: "b".into(),
            result: Ok(()),
        });
        assert_eq!(names(&app), ["C"]);
        app.backend.shutdown();
    }

    /// Edit profile reads the artist alone; the page keeps what only its
    /// own read knows.
    #[test]
    fn the_profile_read_for_editing_keeps_the_pages_counts() {
        let mut app = app();
        app.studio.home = Loadable::Loaded(crate::api::tidal::studio::StudioHome {
            artist_id: 7,
            display_name: "Old".into(),
            upload_album_count: 3,
            upload_preview_covers: vec!["c".into()],
            streams_28d: 10,
            ..Default::default()
        });
        app.handle_studio_response(StudioResponse::Profile(Ok(
            crate::api::tidal::studio::StudioHome {
                artist_id: 7,
                display_name: "New".into(),
                ..Default::default()
            },
        )));
        let home = app.studio.home.get().unwrap();
        assert_eq!(home.display_name, "New");
        assert_eq!(home.upload_album_count, 3);
        assert_eq!(home.upload_preview_covers, ["c"]);
        assert_eq!(home.streams_28d, 10);
        app.backend.shutdown();
    }

    /// A picture TIDAL did not take is still to be saved.
    #[test]
    fn a_picture_that_failed_to_save_is_still_pending() {
        let mut app = app();
        let mut draft =
            crate::studio::ProfileEditDraft::from_home(&crate::api::tidal::studio::StudioHome {
                artist_id: 7,
                ..Default::default()
            });
        draft.set_pending_media(
            ProfileMediaKind::Avatar,
            Some((std::sync::Arc::from(vec![1u8]), "png".into())),
            Some("bytes://a".into()),
        );
        app.studio.edit_draft = Some(draft);
        app.save_profile_draft();
        app.handle_studio_response(StudioResponse::MediaUpdated {
            kind: ProfileMediaKind::Avatar,
            result: Err(crate::api::ApiError::Network("down".into())),
        });
        let draft = app.studio.edit_draft.as_ref().unwrap();
        assert!(draft.has_pending_media(), "Save has nothing left to send");
        app.backend.shutdown();
    }
}
