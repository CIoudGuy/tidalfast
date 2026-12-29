//! Disk persistence, atomic CRUD, and `.tidalfast-theme.json` / `.css` file
//! import-export for custom and imported native themes.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::presets;
use super::schema::{ImportReport, NativeTheme};

const THEME_EXT: &str = ".tidalfast-theme.json";
const MAX_THEME_FILE_BYTES: u64 = 12 * 1024 * 1024;

pub type DialogOutcome<T> = Result<Option<T>, String>;
type PendingDialog<T> = Arc<Mutex<Option<DialogOutcome<T>>>>;

pub struct NativeThemeStore {
    dir: PathBuf,
    custom: Vec<NativeTheme>,
    revision: u64,
    pending_import: PendingDialog<NativeTheme>,
    pending_export: PendingDialog<PathBuf>,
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
                            .unwrap_or_else(|| format!("user:{}", sanitize_slug(fallback_stem)));
                        theme.builtin = false;
                        if theme.needs_recompile()
                            && let Some(url) = theme.source_url.as_deref()
                            && let Some(css) = crate::luna::themes::cached_applied_css(url)
                        {
                            let (recompiled, _) = super::importer::import_css(
                                theme.id.clone(),
                                theme.name.clone(),
                                theme.author.clone(),
                                theme.source_url.clone(),
                                &css,
                            );
                            theme = recompiled.sanitized();
                            if !dir.as_os_str().is_empty()
                                && let Ok(json) = theme.to_json_pretty()
                            {
                                let _ = write_atomic(
                                    &dir.join(format!("{}{THEME_EXT}", sanitize_slug(&theme.id))),
                                    json.as_bytes(),
                                );
                            }
                        }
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

    pub fn find_by_source_url(&self, url: &str) -> Option<&NativeTheme> {
        let target = crate::luna::themes::identity(url);
        if target.is_empty() {
            return None;
        }
        self.custom.iter().find(|t| {
            t.source_url
                .as_deref()
                .is_some_and(|u| crate::luna::themes::identity(u) == target)
        })
    }

    pub fn save(&mut self, mut theme: NativeTheme) -> Result<String, String> {
        theme.builtin = false;
        theme = theme.sanitized();
        theme.id = canonicalize_id(&theme.id).unwrap_or_else(|| self.unique_user_id(&theme.name));
        let id = theme.id.clone();
        if !self.dir.as_os_str().is_empty() {
            let path = self.file_path_for(&id);
            let json = theme.to_json_pretty()?;
            write_atomic(&path, json.as_bytes())?;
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

    pub fn delete(&mut self, id: &str) -> Result<bool, String> {
        if id.starts_with("builtin:") {
            return Err("Built-in themes cannot be deleted".into());
        }
        let target = canonicalize_id(id).unwrap_or_else(|| id.to_string());
        let before = self.custom.len();
        self.custom.retain(|t| t.id != target && t.id != id);
        if self.custom.len() == before {
            return Ok(false);
        }
        if !self.dir.as_os_str().is_empty() {
            let path = self.file_path_for(&target);
            let _ = std::fs::remove_file(path);
        }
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
        }
        self.custom.sort_by_key(|a| a.name.to_lowercase());
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    /// Recompiles any loaded `luna:` themes whose `importer_rev` lags behind
    /// `IMPORTER_REV` whenever cached applied CSS is available.
    pub fn recompile_stale_imports(&mut self) -> usize {
        let mut upgraded = 0usize;
        for idx in 0..self.custom.len() {
            if !self.custom[idx].needs_recompile() {
                continue;
            }
            let Some(url) = self.custom[idx].source_url.clone() else {
                continue;
            };
            let Some(css) = crate::luna::themes::cached_applied_css(&url) else {
                continue;
            };
            let old = &self.custom[idx];
            let (mut recompiled, _) = super::importer::import_css(
                old.id.clone(),
                old.name.clone(),
                old.author.clone(),
                old.source_url.clone(),
                &css,
            );
            recompiled.builtin = false;
            recompiled = recompiled.sanitized();
            if !self.dir.as_os_str().is_empty()
                && let Ok(json) = recompiled.to_json_pretty()
            {
                let path = self.file_path_for(&recompiled.id);
                let _ = write_atomic(&path, json.as_bytes());
            }
            self.custom[idx] = recompiled;
            upgraded += 1;
        }
        if upgraded > 0 {
            self.custom.sort_by_key(|a| a.name.to_lowercase());
            self.revision = self.revision.wrapping_add(1);
        }
        upgraded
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
                    .and_then(|u| self.find_by_source_url(u))
                    .map(|t| t.id.clone())
            })
            .unwrap_or_else(|| format!("luna:{}", sanitize_slug(&name)));
        let (theme, report) =
            super::importer::import_css(resolved_id, name, author, source_url, css);
        let saved_id = self.save(theme)?;
        let saved = self
            .find(&saved_id)
            .cloned()
            .ok_or_else(|| "Theme disappeared after saving".to_string())?;
        Ok((saved, report))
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
        if !self.custom.iter().any(|t| t.id == base) {
            return base;
        }
        for i in 2..1000u32 {
            let cand = format!("{base}-{i}");
            if !self.custom.iter().any(|t| t.id == cand) {
                return cand;
            }
        }
        format!("{base}-{}", self.revision)
    }

    fn file_path_for(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{}{THEME_EXT}", sanitize_slug(id)))
    }
}

fn read_bounded_string(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Could not inspect file: {e}"))?;
    if !meta.is_file() {
        return Err("Theme path is not a regular file".into());
    }
    if meta.len() > max_bytes {
        return Err("Theme file exceeds 12 MB limit".into());
    }
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open file: {e}"))?;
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

fn canonicalize_id(raw: &str) -> Option<String> {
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
        if out.len() >= 56 {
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
}
