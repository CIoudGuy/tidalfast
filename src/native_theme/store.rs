//! Disk persistence, atomic CRUD, and `.tidalfast-theme.json` / `.css` file
//! import-export for custom and imported native themes.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::DRAFT_ID;
use super::presets;
use super::schema::{ImportReport, NativeTheme};

pub(crate) const THEME_EXT: &str = ".tidalfast-theme.json";
/// The folder, beside the themes, for those a newer importer replaced.
const REPLACED_DIR: &str = "before-update";
/// The longest part of an id after `user:` or `luna:`.
const MAX_SLUG: usize = 56;
const MAX_THEME_FILE_BYTES: u64 = 12 * 1024 * 1024;

pub type DialogOutcome<T> = Result<Option<T>, String>;
type PendingDialog<T> = Arc<Mutex<Option<DialogOutcome<T>>>>;
/// Themes as they were, each with what the importer makes of its CSS now.
type PendingRecompile = Arc<Mutex<Option<Vec<(NativeTheme, NativeTheme)>>>>;

pub struct NativeThemeStore {
    dir: PathBuf,
    custom: Vec<NativeTheme>,
    revision: u64,
    pending_import: PendingDialog<NativeTheme>,
    pending_export: PendingDialog<PathBuf>,
    pending_recompile: PendingRecompile,
    dialog_busy: bool,
}

impl Default for NativeThemeStore {
    fn default() -> Self {
        Self {
            dir: PathBuf::new(),
            custom: Vec::new(),
            revision: 1,
            pending_import: Arc::new(Mutex::new(None)),
            pending_export: Arc::new(Mutex::new(None)),
            pending_recompile: Arc::new(Mutex::new(None)),
            dialog_busy: false,
        }
    }
}

impl NativeThemeStore {
    pub fn load(dir: PathBuf) -> Self {
        let mut custom: Vec<NativeTheme> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_theme = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(THEME_EXT));
                if !is_theme {
                    continue;
                }
                match read_bounded_string(&path, MAX_THEME_FILE_BYTES)
                    .and_then(|raw| NativeTheme::from_local_json_str(&raw))
                {
                    Ok(mut theme) => {
                        let fallback_stem = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("custom")
                            .trim_end_matches(THEME_EXT);
                        theme.id = canonicalize_id(&theme.id)
                            .filter(|id| id != DRAFT_ID)
                            .unwrap_or_else(|| {
                                let slug = format!("user:{}", sanitize_slug(fallback_stem));
                                if slug == DRAFT_ID {
                                    "user:theme-studio-draft-recovered".into()
                                } else {
                                    slug
                                }
                            });
                        theme.builtin = false;
                        if !custom.iter().any(|t| t.id == theme.id) {
                            custom.push(theme);
                        }
                    }
                    Err(err) => log::warn!("Skipping invalid theme {}: {err}", path.display()),
                }
            }
        }
        custom.sort_by_key(|a| a.name.to_lowercase());
        Self {
            dir,
            custom,
            revision: 1,
            pending_import: Arc::new(Mutex::new(None)),
            pending_export: Arc::new(Mutex::new(None)),
            pending_recompile: Arc::new(Mutex::new(None)),
            dialog_busy: false,
        }
    }

    pub fn all_builtins() -> &'static [NativeTheme] {
        presets::all()
    }

    pub fn all_custom(&self) -> &[NativeTheme] {
        &self.custom
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn find(&self, id: &str) -> Option<&NativeTheme> {
        presets::by_id(id).or_else(|| self.custom.iter().find(|t| t.id == id))
    }

    /// The `luna:` theme compiled from `url`, else a saved copy of it (which
    /// keeps the address).
    pub fn find_by_source_url(&self, url: &str) -> Option<&NativeTheme> {
        let target = crate::luna::themes::identity(url);
        if target.is_empty() {
            return None;
        }
        let same = |t: &&NativeTheme| {
            t.source_url
                .as_deref()
                .is_some_and(|u| crate::luna::themes::identity(u) == target)
        };
        self.imported_by_source_url(url)
            .or_else(|| self.custom.iter().find(same))
    }

    /// The `luna:` theme compiled from `url`, never a saved copy of it.
    pub fn imported_by_source_url(&self, url: &str) -> Option<&NativeTheme> {
        let target = crate::luna::themes::identity(url);
        if target.is_empty() {
            return None;
        }
        self.custom.iter().find(|t| {
            t.id.starts_with("luna:")
                && t.source_url
                    .as_deref()
                    .is_some_and(|u| crate::luna::themes::identity(u) == target)
        })
    }

    /// The custom theme that saving under `id` would write over.
    pub fn stored_under(&self, id: &str) -> Option<&NativeTheme> {
        let id = canonicalize_id(id)?;
        self.custom.iter().find(|t| t.id == id)
    }

    pub fn save(&mut self, mut theme: NativeTheme) -> Result<String, String> {
        theme.builtin = false;
        theme = theme.sanitized();
        theme.id = canonicalize_id(&theme.id)
            .filter(|id| id != DRAFT_ID)
            .unwrap_or_else(|| self.unique_user_id(&theme.name));
        let id = theme.id.clone();
        if !self.dir.as_os_str().is_empty() {
            let path = self.file_path_for(&id);
            let json = theme.to_json_pretty()?;
            write_atomic(&path, json.as_bytes())?;
            self.drop_short_file(&id).unwrap_or_else(old_file_stays);
        }
        if let Some(existing) = self.custom.iter_mut().find(|t| t.id == id) {
            *existing = theme;
        } else {
            self.custom.push(theme);
        }
        self.custom.sort_by_key(|a| a.name.to_lowercase());
        self.revision = self.revision.wrapping_add(1);
        Ok(id)
    }

    /// Stores a theme that came from a file, and never in place of another
    /// one: the same theme is not stored twice, and a different one under its
    /// id gets a number (and "Copy" when the name is taken too).
    pub fn add_imported(&mut self, theme: NativeTheme) -> Result<String, String> {
        let mut theme = theme.sanitized();
        let content = content_of(&theme);
        if let Some(same) = self.custom.iter().find(|t| {
            content.is_some() && is_name_or_copy(&t.name, &theme.name) && content_of(t) == content
        }) {
            return Ok(same.id.clone());
        }
        let fallback = format!("user:{}", sanitize_slug(&theme.name));
        theme.id = canonicalize_id(&theme.id)
            .filter(|id| id != DRAFT_ID)
            .unwrap_or_else(|| {
                if fallback == DRAFT_ID {
                    self.numbered_id(&fallback)
                } else {
                    fallback
                }
            });
        if theme.id == DRAFT_ID || self.custom.iter().any(|t| t.id == theme.id) {
            // A copy of an imported theme is the user's own: a later update
            // or uninstall of that theme leaves it alone.
            let base = theme.id.replacen("luna:", "user:", 1);
            theme.id = self.numbered_id(&base);
            theme.name = self.untaken_name(&theme.name);
        }
        self.save(theme)
    }

    /// Stands in for the file dialog having read `theme`.
    #[cfg(test)]
    pub(crate) fn queue_import_for_test(&mut self, theme: NativeTheme) {
        self.dialog_busy = true;
        *self
            .pending_import
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Ok(Some(theme)));
    }

    pub fn delete(&mut self, id: &str) -> Result<bool, String> {
        if id.starts_with("builtin:") {
            return Err("Built-in themes cannot be deleted".into());
        }
        let target = canonicalize_id(id).unwrap_or_else(|| id.to_string());
        let is_it = |t: &NativeTheme| t.id == target || t.id == id;
        if !self.custom.iter().any(is_it) {
            return Ok(false);
        }
        // The files go first: with one of them left, the theme would be back
        // on the next start.
        if !self.dir.as_os_str().is_empty() {
            remove_theme_file(&self.file_path_for(&target))
                .and_then(|()| self.drop_short_file(&target))
                .map_err(|e| format!("Could not delete theme: {e}"))?;
        }
        self.custom.retain(|t| !is_it(t));
        self.revision = self.revision.wrapping_add(1);
        Ok(true)
    }

    pub fn rename(&mut self, id: &str, new_name: String) -> Result<(), String> {
        if id.starts_with("builtin:") {
            return Err("Built-in themes cannot be renamed".into());
        }
        let trimmed = new_name.trim().to_string();
        if trimmed.is_empty() {
            return Err("Theme name cannot be empty".into());
        }
        let target = canonicalize_id(id).unwrap_or_else(|| id.to_string());
        let Some(existing) = self
            .custom
            .iter_mut()
            .find(|t| t.id == target || t.id == id)
        else {
            return Err(format!("Theme {id:?} not found"));
        };
        existing.name = trimmed;
        let updated = existing.clone();
        if !self.dir.as_os_str().is_empty() {
            let path = self.file_path_for(&updated.id);
            let json = updated.to_json_pretty()?;
            write_atomic(&path, json.as_bytes())?;
            self.drop_short_file(&updated.id)
                .unwrap_or_else(old_file_stays);
        }
        self.custom.sort_by_key(|a| a.name.to_lowercase());
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    /// Compiles the `luna:` themes an older importer made again, on a thread
    /// of its own, from the CSS the plugin runtime saved in `luna_dir`: it is
    /// there with plugins off too. `poll_recompiled` stores them.
    pub fn start_recompile_stale(&mut self, ctx: egui::Context, luna_dir: PathBuf) {
        let mut stale = self.custom.clone();
        stale.retain(NativeTheme::needs_recompile);
        if stale.is_empty() {
            return;
        }
        let slot = Arc::clone(&self.pending_recompile);
        let _ = std::thread::Builder::new()
            .name("native-theme-recompile".into())
            .spawn(move || {
                let saved = crate::luna::themes::saved(&luna_dir);
                let done = stale
                    .into_iter()
                    .filter_map(|old| {
                        let url = old.source_url.as_deref()?;
                        let css = crate::luna::themes::installed_css(&saved, url)?;
                        let (new, _) = super::importer::import_css(
                            old.id.clone(),
                            old.name.clone(),
                            old.author.clone(),
                            old.source_url.clone(),
                            &css,
                        );
                        Some((old, new))
                    })
                    .collect();
                *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(done);
                ctx.request_repaint();
            });
    }

    /// Stores what `start_recompile_stale` compiled, for the themes that did
    /// not change meanwhile, and returns their ids.
    pub fn poll_recompiled(&mut self) -> Vec<String> {
        let done = self
            .pending_recompile
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let mut ids = Vec::new();
        for (old, new) in done.into_iter().flatten() {
            if self.custom.contains(&old) {
                keep_replaced(&self.dir, &old);
                match self.save(new) {
                    Ok(id) => ids.push(id),
                    Err(err) => log::warn!("Could not update theme {}: {err}", old.id),
                }
            }
        }
        ids
    }

    pub fn import_css(
        &mut self,
        id: Option<String>,
        name: String,
        author: Option<String>,
        source_url: Option<String>,
        css: &str,
    ) -> Result<(NativeTheme, ImportReport), String> {
        let resolved_id = id
            .filter(|s| !s.trim().is_empty() && !s.starts_with("builtin:"))
            .or_else(|| {
                source_url
                    .as_deref()
                    .and_then(|u| self.imported_by_source_url(u))
                    .map(|t| t.id.clone())
            })
            .unwrap_or_else(|| self.new_import_id(&name, source_url.as_deref()));
        let (theme, report) =
            super::importer::import_css(resolved_id, name, author, source_url, css);
        self.keep_edited(&theme.id)?;
        let saved_id = self.save(theme)?;
        let saved = self
            .find(&saved_id)
            .cloned()
            .ok_or_else(|| "Theme disappeared after saving".to_string())?;
        Ok((saved, report))
    }

    /// Saves the import `id` as the user changed it, if they did, as a theme
    /// of its own: it is about to be compiled from its CSS again.
    fn keep_edited(&mut self, id: &str) -> Result<(), String> {
        let edited = self.custom.iter().find(|t| t.id == id && t.hand_edited);
        let Some(mut copy) = edited.cloned() else {
            return Ok(());
        };
        copy.name = copy_name(&copy.name);
        copy.id = self.unique_user_id(&copy.name);
        copy.hand_edited = false;
        self.save(copy).map(|_| ())
    }

    pub fn start_import_file_dialog(&mut self, ctx: egui::Context) {
        if self.dialog_busy {
            return;
        }
        self.dialog_busy = true;
        let slot = Arc::clone(&self.pending_import);
        let _ = std::thread::Builder::new()
            .name("native-theme-import".into())
            .spawn(move || {
                let picked = rfd::FileDialog::new()
                    .set_title("Import Tidalfast Theme or CSS")
                    .add_filter("Theme files", &["json", "css"])
                    .pick_file();
                let res = match picked {
                    None => Ok(None),
                    Some(path) => read_theme_or_css_file(&path).map(Some),
                };
                *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
                ctx.request_repaint();
            });
    }

    pub fn start_export_file_dialog(&mut self, ctx: egui::Context, id: &str) -> Result<(), String> {
        if self.dialog_busy {
            return Ok(());
        }
        let theme = self
            .find(id)
            .cloned()
            .ok_or_else(|| format!("Theme {id:?} not found"))?;
        let json = theme.to_json_pretty()?;
        let default_name = format!("{}{THEME_EXT}", sanitize_slug(&theme.name));
        self.dialog_busy = true;
        let slot = Arc::clone(&self.pending_export);
        let _ = std::thread::Builder::new()
            .name("native-theme-export".into())
            .spawn(move || {
                let target = rfd::FileDialog::new()
                    .set_title("Export Tidalfast Theme")
                    .set_file_name(&default_name)
                    .add_filter("Tidalfast Theme", &["json"])
                    .save_file();
                let res = match target {
                    None => Ok(None),
                    Some(path) => write_atomic(&path, json.as_bytes()).map(|_| Some(path)),
                };
                *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
                ctx.request_repaint();
            });
        Ok(())
    }

    pub fn poll_dialogs(
        &mut self,
    ) -> (
        Option<DialogOutcome<NativeTheme>>,
        Option<DialogOutcome<PathBuf>>,
    ) {
        if !self.dialog_busy {
            return (None, None);
        }
        let imp = self
            .pending_import
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let exp = self
            .pending_export
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if imp.is_some() || exp.is_some() {
            self.dialog_busy = false;
        }
        (imp, exp)
    }

    fn unique_user_id(&self, name: &str) -> String {
        let base = format!("user:{}", sanitize_slug(name));
        if base != DRAFT_ID && !self.custom.iter().any(|t| t.id == base) {
            return base;
        }
        self.numbered_id(&base)
    }

    /// The first free `base-2`, `base-3`, ..., cut so the number fits.
    fn numbered_id(&self, base: &str) -> String {
        let (prefix, slug) = base.split_once(':').unwrap_or(("user", base));
        let numbered = |n: u64| {
            let suffix = format!("-{n}");
            let keep = slug.len().min(MAX_SLUG - suffix.len());
            format!("{prefix}:{}{suffix}", slug[..keep].trim_end_matches('-'))
        };
        (2..)
            .map(numbered)
            .find(|id| id != DRAFT_ID && !self.custom.iter().any(|t| t.id == *id))
            .unwrap_or_else(|| base.to_string())
    }

    /// The id for a theme compiled from CSS for the first time: its name,
    /// numbered when a theme from another address has that.
    fn new_import_id(&self, name: &str, source_url: Option<&str>) -> String {
        let base = format!("luna:{}", sanitize_slug(name));
        let Some(url) = source_url else {
            return base;
        };
        let target = crate::luna::themes::identity(url);
        let other = self.custom.iter().any(|t| {
            t.id == base
                && t.source_url
                    .as_deref()
                    .is_none_or(|u| crate::luna::themes::identity(u) != target)
        });
        if other { self.numbered_id(&base) } else { base }
    }

    /// `name`, or "name Copy", "name Copy 2", ... when a theme has it.
    fn untaken_name(&self, name: &str) -> String {
        let taken = |name: &str| self.custom.iter().any(|t| t.name == name);
        if !taken(name) {
            return name.to_string();
        }
        let copy = copy_name(name);
        if !taken(&copy) {
            return copy;
        }
        (2..)
            .map(|n: u64| format!("{copy} {n}"))
            .find(|name| !taken(name))
            .unwrap_or(copy)
    }

    fn file_path_for(&self, id: &str) -> PathBuf {
        theme_file(&self.dir, id)
    }

    /// Long ids were stored under a shortened file name. Removes that file
    /// when it holds this theme, so it cannot come back on the next start.
    fn drop_short_file(&self, id: &str) -> std::io::Result<()> {
        let short = self.dir.join(format!("{}{THEME_EXT}", sanitize_slug(id)));
        if short == self.file_path_for(id) || !short.is_file() {
            return Ok(());
        }
        // One that cannot be read may well be this theme's.
        let raw = read_bounded_string(&short, MAX_THEME_FILE_BYTES);
        let raw = raw.map_err(std::io::Error::other)?;
        let theirs = NativeTheme::from_local_json_str(&raw)
            .map_or(true, |t| canonicalize_id(&t.id).as_deref() != Some(id));
        if theirs {
            Ok(())
        } else {
            remove_theme_file(&short)
        }
    }
}

fn old_file_stays(e: std::io::Error) {
    log::warn!("Could not remove a theme's old file: {e}");
}

/// A virus scanner can hold a file for a moment, so a refusal is tried again
/// before it counts.
fn unless_held<T>(act: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 3;
    loop {
        tries -= 1;
        match act() {
            Err(e) if tries > 0 && e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// Removes a file that may be gone already.
fn remove_theme_file(path: &Path) -> std::io::Result<()> {
    match unless_held(|| std::fs::remove_file(path)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// The file of a theme. `id` is canonical: `user:` or `luna:` and a slug.
fn theme_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}{THEME_EXT}", id.replace(':', "-")))
}

/// Keeps `old` as it was: Theme Studio did not always mark the edits it saved
/// into an imported theme, and compiling it again drops them. The first one
/// kept stays, since later edits are marked.
fn keep_replaced(dir: &Path, old: &NativeTheme) {
    if dir.as_os_str().is_empty() {
        return;
    }
    let path = theme_file(&dir.join(REPLACED_DIR), &old.id);
    if path.exists() {
        return;
    }
    let kept = old
        .to_json_pretty()
        .and_then(|json| write_atomic(&path, json.as_bytes()));
    match kept {
        Ok(()) => log::info!("Kept theme {} as it was in {}", old.id, path.display()),
        Err(err) => log::warn!("Could not keep theme {} as it was: {err}", old.id),
    }
}

/// The name "Save as new" gives a copy.
fn copy_name(name: &str) -> String {
    if name.ends_with(" Copy") {
        name.to_string()
    } else {
        format!("{} Copy", name.trim())
    }
}

/// Whether a theme stored as `stored` can be an import named `name`.
fn is_name_or_copy(stored: &str, name: &str) -> bool {
    let copy = copy_name(name);
    stored == name
        || stored.strip_prefix(&copy).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix(' ')
                    .is_some_and(|n| n.parse::<u64>().is_ok())
        })
}

/// What a theme looks like and where it is from, without what names it, as
/// it reads back from its file.
fn content_of(theme: &NativeTheme) -> Option<NativeTheme> {
    let json = theme.to_json_pretty().ok()?;
    let mut theme = NativeTheme::from_local_json_str(&json).ok()?;
    theme.id = String::new();
    theme.name = String::new();
    theme.schema = 0;
    theme.importer_rev = 0;
    theme.hand_edited = false;
    theme.compat = Default::default();
    Some(theme)
}

fn read_bounded_string(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Could not inspect file: {e}"))?;
    if !meta.is_file() {
        return Err("Theme path is not a regular file".into());
    }
    if meta.len() > max_bytes {
        return Err("Theme file exceeds 12 MB limit".into());
    }
    let file = unless_held(|| std::fs::File::open(path))
        .map_err(|e| format!("Could not open file: {e}"))?;
    let fmeta = file
        .metadata()
        .map_err(|e| format!("Could not inspect file: {e}"))?;
    if !fmeta.is_file() {
        return Err("Theme path is not a regular file".into());
    }
    let mut buf = Vec::with_capacity(fmeta.len().min(max_bytes) as usize);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Could not read file: {e}"))?;
    if buf.len() as u64 > max_bytes {
        return Err("Theme file exceeds 12 MB limit".into());
    }
    String::from_utf8(buf).map_err(|_| "Theme file is not valid UTF-8".into())
}

fn read_theme_or_css_file(path: &Path) -> Result<NativeTheme, String> {
    let raw = read_bounded_string(path, MAX_THEME_FILE_BYTES)?;
    let is_css = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("css"));
    if is_css {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported Theme")
            .to_string();
        let id = format!("user:{}", sanitize_slug(&stem));
        let (theme, _) = super::importer::import_css(id, stem, None, None, &raw);
        Ok(theme)
    } else {
        NativeTheme::from_json_str(&raw)
    }
}

pub(crate) fn canonicalize_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("builtin:") {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("luna:") {
        Some(format!("luna:{}", sanitize_slug(rest)))
    } else if let Some(rest) = trimmed.strip_prefix("user:") {
        Some(format!("user:{}", sanitize_slug(rest)))
    } else {
        Some(format!("user:{}", sanitize_slug(trimmed)))
    }
}

pub(crate) fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= MAX_SLUG {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "custom".to_string()
    } else {
        trimmed.to_string()
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fastframe_file::write(path, bytes).map_err(|e| format!("Could not write theme: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::schema::{PaletteSpec, ThemeVariant};

    #[test]
    fn store_roundtrips_saves_deletes_and_protects_builtins() {
        let root = crate::paths::unique_test_dir("native-theme-store");
        let mut store = NativeThemeStore::load(root.clone());
        assert!(store.all_custom().is_empty());
        assert!(store.find(presets::DEFAULT_ID).is_some());
        assert!(store.delete(presets::DEFAULT_ID).is_err());

        let theme = NativeTheme {
            id: String::new(),
            name: "Midnight Teal!".into(),
            source_url: Some("https://example.com/themes/midnight.css".into()),
            dark: Some(ThemeVariant {
                palette: PaletteSpec {
                    window: Some(egui::Color32::from_rgb(10, 12, 16)),
                    accent: Some(egui::Color32::from_rgb(51, 255, 238)),
                    ..PaletteSpec::default()
                },
                ..ThemeVariant::default()
            }),
            ..NativeTheme::default()
        };
        let saved_id = store.save(theme).expect("save succeeds");
        assert_eq!(saved_id, "user:midnight-teal");
        assert!(
            store
                .find_by_source_url("https://example.com/themes/midnight.css")
                .is_some()
        );

        let reloaded = NativeThemeStore::load(root.clone());
        assert_eq!(reloaded.all_custom().len(), 1);
        assert_eq!(reloaded.find(&saved_id).unwrap().name, "Midnight Teal!");

        assert!(store.delete(&saved_id).unwrap());
        assert!(store.find(&saved_id).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn canonicalizes_user_and_luna_ids_and_rejects_directories() {
        let root = crate::paths::unique_test_dir("native-theme-store-canon");
        let mut store = NativeThemeStore::load(root.clone());

        let t1 = NativeTheme {
            id: "user:../../Evil_Path".into(),
            name: "Evil".into(),
            ..NativeTheme::default()
        };
        let id1 = store.save(t1).expect("save canonicalized user id");
        assert_eq!(id1, "user:evil-path");

        let t2 = NativeTheme {
            id: "luna:My_Theme!".into(),
            name: "Luna Theme".into(),
            ..NativeTheme::default()
        };
        let id2 = store.save(t2).expect("save canonicalized luna id");
        assert_eq!(id2, "luna:my-theme");

        assert!(read_bounded_string(&root, MAX_THEME_FILE_BYTES).is_err());

        let reloaded = NativeThemeStore::load(root.clone());
        assert!(reloaded.find("user:evil-path").is_some());
        assert!(reloaded.find("luna:my-theme").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_updates_custom_theme_persists_and_protects_builtins() {
        let root = crate::paths::unique_test_dir("native-theme-store-rename");
        let mut store = NativeThemeStore::load(root.clone());
        assert!(store.rename(presets::DEFAULT_ID, "Renamed".into()).is_err());

        let id = store
            .save(NativeTheme {
                id: "user:sample".into(),
                name: "Old Name".into(),
                ..NativeTheme::default()
            })
            .unwrap();
        assert!(store.rename(&id, "   ".into()).is_err());
        let rev_before = store.revision();
        store.rename(&id, "  Fresh Name  ".into()).unwrap();
        assert_eq!(store.find(&id).unwrap().name, "Fresh Name");
        assert!(store.revision() > rev_before);

        let reloaded = NativeThemeStore::load(root.clone());
        assert_eq!(reloaded.find(&id).unwrap().name, "Fresh Name");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_css_sets_importer_rev_and_stale_luna_theme_flags_recompile() {
        let root = crate::paths::unique_test_dir("native-theme-store-rev");
        let mut store = NativeThemeStore::load(root.clone());
        let (saved, _) = store
            .import_css(
                None,
                "RevCheck".into(),
                None,
                Some("https://example.com/rev.css".into()),
                ":root { --wave-color-solid-base-fill: #12121a; --wave-color-solid-accent-fill: #33ffee; }",
            )
            .unwrap();
        assert_eq!(
            saved.importer_rev,
            crate::native_theme::schema::IMPORTER_REV
        );
        assert!(!saved.needs_recompile());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn accented(id: &str, name: &str, accent: u8) -> NativeTheme {
        NativeTheme {
            id: id.into(),
            name: name.into(),
            dark: Some(ThemeVariant {
                palette: PaletteSpec {
                    accent: Some(egui::Color32::from_rgb(accent, 0x20, 0x30)),
                    ..PaletteSpec::default()
                },
                ..ThemeVariant::default()
            }),
            ..NativeTheme::default()
        }
    }

    fn accent_of(store: &NativeThemeStore, id: &str) -> Option<u8> {
        let theme = store.find(id)?;
        Some(theme.dark.as_ref()?.palette.accent?.r())
    }

    /// A theme changed in Customize and then reloaded from its address lost
    /// the changes without a word.
    #[test]
    fn importing_a_theme_again_keeps_the_edits_to_it_as_a_copy() {
        let root = crate::paths::unique_test_dir("native-theme-store-reimport");
        let mut store = NativeThemeStore::load(root.clone());
        let import = |store: &mut NativeThemeStore, accent: &str| {
            let css = format!(
                ":root {{ --wave-color-solid-base-fill: #12121a; --wave-color-solid-accent-fill: {accent}; }}"
            );
            let url = Some("https://example.com/ocean.css".into());
            store
                .import_css(None, "Ocean".into(), None, url, &css)
                .unwrap()
                .0
        };
        let mut edited = import(&mut store, "#e02030");
        import(&mut store, "#e12030");
        assert_eq!(store.all_custom().len(), 1, "nothing was edited yet");

        edited.dark.as_mut().unwrap().palette.accent = Some(egui::Color32::from_rgb(9, 8, 7));
        edited.hand_edited = true;
        store.save(edited).unwrap();
        let again = import(&mut store, "#e22030");
        assert_eq!(accent_of(&store, &again.id), Some(0xe2));
        assert!(!store.find(&again.id).unwrap().hand_edited);
        let copy = store
            .all_custom()
            .iter()
            .find(|t| t.id.starts_with("user:"))
            .expect("the edited look");
        assert_eq!(copy.name, "Ocean Copy");
        assert_eq!(accent_of(&store, &copy.id.clone()), Some(9));

        // Reloading what nobody edited since adds nothing more.
        import(&mut store, "#e32030");
        assert_eq!(store.all_custom().len(), 2);
        assert_eq!(NativeThemeStore::load(root.clone()).all_custom().len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn importing_a_theme_with_a_taken_id_keeps_both_and_never_piles_up() {
        let root = crate::paths::unique_test_dir("native-theme-store-import-twice");
        let mut store = NativeThemeStore::load(root.clone());
        let mine = accented("user:customtheme", "Custom Theme", 1);
        store.save(mine.clone()).unwrap();

        let theirs = accented("user:customtheme", "Custom Theme", 2);
        let second = store.add_imported(theirs.clone()).unwrap();
        assert_eq!(second, "user:customtheme-2");
        assert_eq!(accent_of(&store, "user:customtheme"), Some(1));
        assert_eq!(accent_of(&store, &second), Some(2));
        assert_eq!(store.find(&second).unwrap().name, "Custom Theme Copy");

        // The same files again, also after a restart, add nothing.
        let mut store = NativeThemeStore::load(root.clone());
        assert_eq!(store.add_imported(theirs.clone()).unwrap(), second);
        assert_eq!(store.add_imported(mine).unwrap(), "user:customtheme");
        assert_eq!(store.all_custom().len(), 2);

        let third = store
            .add_imported(accented("user:customtheme", "Custom Theme", 3))
            .unwrap();
        assert_eq!(third, "user:customtheme-3");
        assert_eq!(store.find(&third).unwrap().name, "Custom Theme Copy 2");
        assert_eq!(accent_of(&store, &second), Some(2));

        // Another name is told apart already.
        let fourth = store
            .add_imported(accented("user:customtheme", "Ocean", 4))
            .unwrap();
        assert_eq!(store.find(&fourth).unwrap().name, "Ocean");
        assert_eq!(accent_of(&store, "user:customtheme"), Some(1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_imported_theme_never_takes_the_id_of_an_unsaved_draft() {
        let mut store = NativeThemeStore::default();
        let id = store
            .add_imported(accented(crate::native_theme::DRAFT_ID, "Neon", 1))
            .unwrap();
        assert_eq!(id, "user:neon");
    }

    #[test]
    fn a_long_id_keeps_its_number_when_another_theme_has_it() {
        let mut store = NativeThemeStore::default();
        let id = format!("user:{}", "a".repeat(56));
        store.save(accented(&id, "Long", 1)).unwrap();
        let other = store.add_imported(accented(&id, "Long", 2)).unwrap();
        assert_ne!(other, id);
        assert_eq!(accent_of(&store, &id), Some(1));
        assert_eq!(canonicalize_id(&other).as_deref(), Some(other.as_str()));
    }

    #[test]
    fn a_fresh_css_import_leaves_a_saved_copy_alone() {
        let mut store = NativeThemeStore::default();
        let url = "https://example.com/copy.css";
        let mut copy = accented("user:mine", "Mine", 1);
        copy.source_url = Some(url.into());
        store.save(copy).unwrap();

        let css = ":root { --wave-color-solid-accent-fill: #c02030; }";
        let (saved, _) = store
            .import_css(None, "Stock".into(), None, Some(url.into()), css)
            .unwrap();
        assert_eq!(saved.id, "luna:stock");
        assert_eq!(accent_of(&store, "user:mine"), Some(1));
        assert_eq!(store.all_custom().len(), 2);
    }

    #[test]
    fn two_store_themes_with_one_name_are_both_kept() {
        let mut store = NativeThemeStore::default();
        let css = |c: &str| format!(":root {{ --wave-color-solid-accent-fill: {c}; }}");
        let import = |store: &mut NativeThemeStore, url: &str, color: &str| {
            store
                .import_css(None, "Dark".into(), None, Some(url.into()), &css(color))
                .unwrap()
                .0
                .id
        };
        let first = import(&mut store, "https://example.com/one.css", "#c02030");
        let kept = accent_of(&store, &first);
        let second = import(&mut store, "https://example.com/two.css", "#30a0f0");
        assert_ne!(first, second);
        assert_eq!(accent_of(&store, &first), kept);
        // Each is updated in place by its own address.
        assert_eq!(
            import(&mut store, "https://example.com/two.css", "#40c060"),
            second
        );
        assert_eq!(store.all_custom().len(), 2);
    }

    #[test]
    fn long_ids_get_their_own_files() {
        let root = crate::paths::unique_test_dir("native-theme-store-long");
        let mut store = NativeThemeStore::load(root.clone());
        let id = |tail: &str| format!("user:{}-{tail}", "a".repeat(53));
        let x = store.save(accented(&id("x"), "X", 1)).unwrap();
        let y = store.save(accented(&id("y"), "Y", 2)).unwrap();
        assert_ne!(x, y);

        let mut store = NativeThemeStore::load(root.clone());
        assert_eq!(accent_of(&store, &x), Some(1));
        assert_eq!(accent_of(&store, &y), Some(2));
        store.delete(&x).unwrap();
        let store = NativeThemeStore::load(root.clone());
        assert!(store.find(&x).is_none());
        assert_eq!(accent_of(&store, &y), Some(2));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Another program that has a theme's file open can keep it from going.
    #[cfg(windows)]
    #[test]
    fn a_theme_whose_file_cannot_be_removed_is_not_called_deleted() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let root = crate::paths::unique_test_dir("native-theme-store-held");
        let mut store = NativeThemeStore::load(root.clone());
        let id = store.save(accented("user:held", "Held", 1)).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(theme_file(&root, &id))
            .unwrap();
        assert!(store.delete(&id).is_err());
        assert!(store.find(&id).is_some());
        drop(held);
        assert_eq!(store.delete(&id), Ok(true));
        assert!(NativeThemeStore::load(root.clone()).find(&id).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn an_old_short_file_that_cannot_be_read_is_not_left_behind_unsaid() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = crate::paths::unique_test_dir("native-theme-store-short-held");
        let mut store = NativeThemeStore::load(root.clone());
        let id = store
            .save(accented(&format!("user:{}", "c".repeat(56)), "Old", 1))
            .unwrap();
        let short = root.join(format!("{}{THEME_EXT}", sanitize_slug(&id)));
        std::fs::copy(theme_file(&root, &id), &short).unwrap();
        let mut only_us = std::fs::OpenOptions::new();
        let held = only_us.read(true).share_mode(0).open(&short).unwrap();
        assert!(store.delete(&id).is_err());
        drop(held);
        assert_eq!(store.delete(&id), Ok(true));
        assert!(NativeThemeStore::load(root.clone()).find(&id).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_id_stored_under_its_old_short_file_name_is_moved_and_deleted() {
        let root = crate::paths::unique_test_dir("native-theme-store-long-old");
        std::fs::create_dir_all(&root).unwrap();
        let id = format!("user:{}", "b".repeat(56));
        let theme = accented(&id, "Old", 1);
        let old = root.join(format!("{}{THEME_EXT}", sanitize_slug(&id)));
        let files = || std::fs::read_dir(&root).unwrap().count();
        std::fs::write(&old, theme.to_json_pretty().unwrap()).unwrap();

        let mut store = NativeThemeStore::load(root.clone());
        store.save(accented(&id, "Old", 2)).unwrap();
        assert_eq!(files(), 1);
        assert_eq!(
            accent_of(&NativeThemeStore::load(root.clone()), &id),
            Some(2)
        );

        std::fs::remove_dir_all(&root).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old, theme.to_json_pretty().unwrap()).unwrap();
        let mut store = NativeThemeStore::load(root.clone());
        store.delete(&id).unwrap();
        assert_eq!(files(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn draft_id_can_never_be_persisted_to_disk_via_save_or_import() {
        let root = crate::paths::unique_test_dir("native-theme-store-no-draft");
        let mut store = NativeThemeStore::load(root.clone());

        for (id, name) in [
            (DRAFT_ID, "My Theme"),
            ("user:Theme Studio Draft", "My Theme"),
            ("theme-studio-draft", "My Theme"),
            ("", "Theme Studio Draft"),
            (DRAFT_ID, "Theme Studio Draft"),
        ] {
            let saved_id = store.save(accented(id, name, 10)).unwrap();
            assert_ne!(
                saved_id, DRAFT_ID,
                "save({id:?}, {name:?}) persisted DRAFT_ID"
            );
        }

        for (id, name, accent) in [
            ("", "Theme Studio Draft", 20),
            ("builtin:nord", "Theme Studio Draft", 30),
            (DRAFT_ID, "Theme Studio Draft", 40),
            ("user:Theme Studio Draft", "Theme Studio Draft", 50),
        ] {
            let imported_id = store.add_imported(accented(id, name, accent)).unwrap();
            assert_ne!(
                imported_id, DRAFT_ID,
                "add_imported({id:?}, {name:?}) persisted DRAFT_ID"
            );
        }

        assert!(
            !theme_file(&root, DRAFT_ID).exists(),
            "user-theme-studio-draft.tidalfast-theme.json must never exist on disk"
        );
        assert!(store.find(DRAFT_ID).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
