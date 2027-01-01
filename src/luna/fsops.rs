//! `fs` for plugin `.native` code, confined to the plugin's data directory.
//!
//! Paths are resolved lexically against the plugin's directory; anything
//! that lands outside it (`..`, absolute paths elsewhere, symlinks out) is
//! refused with `EACCES`. The one exception is Discord IPC discovery: listing
//! the pipe namespace (Windows) or the runtime/temp directory (Unix) shows
//! only `discord-ipc-*` entries, and existence checks are allowed for paths
//! named `discord-ipc-*`. The other is a file or folder the user picked for
//! the plugin in a native file dialog ([`grant`]): that path, and for a
//! folder what is under it, can be read and written. The folders above a
//! pick can be checked (exists, `stat`, `access`, `mkdir -p` of a folder
//! that is there), as Node answers for the folder a save dialog chose, but
//! not listed, read or written. Picks are kept with the plugin's record
//! ([`picks_of`], [`restore_picks`]), so they hold across restarts.

use std::path::{Component, Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use super::RuntimeId;

/// Node's name for what went wrong.
fn code_of(e: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    // What the system says and Rust has no kind for, or a wider one.
    #[cfg(windows)]
    match e.raw_os_error() {
        Some(5) => return "EPERM",
        Some(32 | 33) => return "EBUSY",
        Some(4) => return "EMFILE",
        Some(123) => return "ENOENT",
        Some(206) => return "ENAMETOOLONG",
        _ => {}
    }
    #[cfg(unix)]
    match e.raw_os_error() {
        Some(libc::EPERM) => return "EPERM",
        Some(libc::EMFILE) => return "EMFILE",
        Some(libc::ENAMETOOLONG) => return "ENAMETOOLONG",
        Some(libc::ELOOP) => return "ELOOP",
        _ => {}
    }
    match e.kind() {
        NotFound => "ENOENT",
        PermissionDenied => "EACCES",
        AlreadyExists => "EEXIST",
        DirectoryNotEmpty => "ENOTEMPTY",
        NotADirectory => "ENOTDIR",
        IsADirectory => "EISDIR",
        InvalidInput => "EINVAL",
        CrossesDevices => "EXDEV",
        ResourceBusy => "EBUSY",
        StorageFull => "ENOSPC",
        ReadOnlyFilesystem => "EROFS",
        FileTooLarge => "EFBIG",
        _ => "EIO",
    }
}

pub(super) fn io_err(e: std::io::Error, op: &str, p: &str) -> String {
    format!("{}: {e}, {op} '{p}'", code_of(&e))
}

/// Lexically normalise (resolve `.` and `..` without touching the disk).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn temp_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    v.push(std::env::temp_dir());
    #[cfg(unix)]
    v.push(PathBuf::from("/tmp"));
    v
}

/// Where sandboxed Discord builds put their IPC sockets, under the
/// runtime directory: Flatpak Discord / PTB / Canary, Snap Discord / PTB /
/// Canary, Vesktop (both Flatpak layouts), Equibop, and Legcord.
const DISCORD_SANDBOX_DIRS: [&str; 11] = [
    "app/com.discordapp.Discord",
    "app/com.discordapp.DiscordCanary",
    "app/com.discordapp.DiscordPTB",
    "snap.discord",
    "snap.discord-canary",
    "snap.discord-ptb",
    "app/dev.vencord.Vesktop",
    ".flatpak/dev.vencord.Vesktop/xdg-run",
    "app/io.github.equicord.equibop",
    ".flatpak/io.github.equicord.equibop/xdg-run",
    "app/dev.kiosk.Legcord",
];

/// Where a Discord IPC socket may be (Unix): the runtime/temp directories
/// and the sandboxed builds' folders in them.
#[cfg(not(windows))]
pub(super) fn ipc_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for t in temp_dirs() {
        let t = normalize(&t);
        for sub in DISCORD_SANDBOX_DIRS {
            v.push(t.join(sub));
        }
        v.push(t);
    }
    v
}

fn is_pipe_namespace(p: &str) -> bool {
    let t = p.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    t == r"\\.\pipe" || t == r"\\?\pipe" || t == "//./pipe"
}

/// Resolve a plugin path inside `home`, or refuse.
fn resolve(home: &Path, p: &str) -> Result<PathBuf, String> {
    let denied =
        || format!("EACCES: permission denied, '{p}' is outside this plugin's data folder");
    let raw = Path::new(p);
    let joined = if raw.is_absolute() || p.starts_with('\\') || p.starts_with('/') {
        raw.to_path_buf()
    } else {
        home.join(raw)
    };
    let norm = normalize(&joined);
    let home_norm = normalize(home);
    let fold = cfg!(windows);
    if !path_starts_with_folded(&norm, &home_norm, fold) {
        return Err(denied());
    }
    // An NTFS alternate data stream (`file.txt:name`) is not in the
    // folder's file sizes, so the quota would never see it.
    #[cfg(windows)]
    if has_ntfs_ads(&norm) {
        return Err(format!(
            "EINVAL: invalid argument, '{p}' names a file stream"
        ));
    }
    // No symlink escapes (including dangling symlinks and broken junctions):
    // walk up to the deepest existing entry with `symlink_metadata` and fail
    // closed if canonicalisation fails or lands outside `home`.
    let mut probe = norm.clone();
    loop {
        match std::fs::symlink_metadata(&probe) {
            Ok(_) => {
                let canon_probe = std::fs::canonicalize(&probe).map_err(|_| denied())?;
                if let Ok(canon_home) = std::fs::canonicalize(home) {
                    if !path_starts_with_folded(&canon_probe, &canon_home, fold) {
                        return Err(denied());
                    }
                } else if path_eq_folded(&home_norm, &probe, fold)
                    || !path_starts_with_folded(&home_norm, &probe, fold)
                {
                    return Err(denied());
                }
                break;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                if !probe.pop() {
                    break;
                }
            }
            Err(_) => return Err(denied()),
        }
    }
    Ok(norm)
}

fn list_discord(dir: &Path) -> Vec<Value> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("discord-ipc-")
                .then(|| json!({ "name": name, "dir": false }))
        })
        .collect()
}

/// Whose a pick or an alias is: a plugin of one runtime (a plugin's name
/// is unique only within its runtime, see [`RuntimeId`]).
pub(super) type Owner = (RuntimeId, String);

fn owner(runtime: RuntimeId, plugin: &str) -> Owner {
    (runtime, plugin.to_string())
}

/// Files and folders users picked for each plugin in a file dialog, and
/// whether the pick is a folder (everything under it counts).
static GRANTS: std::sync::Mutex<Option<std::collections::HashMap<Owner, Vec<Pick>>>> =
    std::sync::Mutex::new(None);

/// A path the user picked and whether it is a folder.
type Pick = (PathBuf, bool);

/// The most picks kept for one plugin; the oldest go first.
const GRANTS_PER_PLUGIN: usize = 32;

/// Bumped whenever a pick is added, so the runtime knows to save them.
static GRANTS_VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A file or folder the user picked for a plugin, as kept with the plugin's
/// record in `plugins.json`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Picked {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

/// The user picked `path` for `runtime`'s `plugin` in a file dialog: from
/// now on its `fs` can reach exactly that (and, for a folder, what is in
/// it).
pub fn grant(runtime: RuntimeId, plugin: &str, path: &Path, folder: bool) {
    let path = normalize(path);
    let mut all = GRANTS.lock().unwrap_or_else(|e| e.into_inner());
    let list = all
        .get_or_insert_with(Default::default)
        .entry(owner(runtime, plugin))
        .or_default();
    list.retain(|(known, _)| *known != path);
    list.push((path, folder));
    if list.len() > GRANTS_PER_PLUGIN {
        list.remove(0);
    }
    GRANTS_VERSION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Changes with every [`grant`]: the runtime saves [`picks_of`] each plugin
/// when it moved.
pub fn picks_version() -> u64 {
    GRANTS_VERSION.load(std::sync::atomic::Ordering::Acquire)
}

/// What the user picked for `runtime`'s `plugin`, oldest first.
pub fn picks_of(runtime: RuntimeId, plugin: &str) -> Vec<Picked> {
    granted_to(runtime, plugin)
        .into_iter()
        .map(|(path, folder)| Picked { path, folder })
        .collect()
}

/// The picks saved for `plugin` by an earlier run, for `runtime`: they
/// replace what is known for it.
pub fn restore_picks(runtime: RuntimeId, plugin: &str, picks: &[Picked]) {
    let skip = picks.len().saturating_sub(GRANTS_PER_PLUGIN);
    let list: Vec<Pick> = picks[skip..]
        .iter()
        .filter(|p| p.path.is_absolute())
        .map(|p| (normalize(&p.path), p.folder))
        .collect();
    let mut all = GRANTS.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(Default::default);
    if list.is_empty() {
        all.remove(&owner(runtime, plugin));
    } else {
        all.insert(owner(runtime, plugin), list);
    }
}

/// `runtime`'s plugin was reset to its defaults: nothing the user picked
/// for it in a file dialog opens to it any more.
pub fn forget_picks(runtime: RuntimeId, plugin: &str) {
    super::fsfiles::forget(&owner(runtime, plugin));
    if let Some(all) = GRANTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.remove(&owner(runtime, plugin));
    }
}

fn granted_to(runtime: RuntimeId, plugin: &str) -> Vec<Pick> {
    GRANTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|all| all.get(&owner(runtime, plugin)))
        .cloned()
        .unwrap_or_default()
}

/// `p` as the plugin may write it, when a file dialog pick for `runtime`'s
/// `plugin` covers it (where a TIDAL download may go, see `audio.rs`).
pub fn granted_for(runtime: RuntimeId, plugin: &str, p: &str) -> Option<PathBuf> {
    granted_path(&granted_to(runtime, plugin), p)
}

/// Files the app saved for a plugin under another path than the one it
/// named (`MediaItem.download("/Music/1.flac")` written to the folder the
/// user chose, with the stream's real extension), by the named path: the
/// plugin's `fs` and the programs it runs reach the file by either name, as
/// they would in TidaLuna, where the file is where the plugin said.
static ALIASES: std::sync::Mutex<Option<std::collections::HashMap<Owner, Aliases>>> =
    std::sync::Mutex::new(None);

/// One plugin's aliases: (named path as matched, real path), oldest first.
type Aliases = Vec<(String, PathBuf)>;

/// The most aliases kept for one plugin; the oldest go first.
const ALIASES_PER_PLUGIN: usize = 256;

/// The form a named path is matched in: the same file however its
/// separators (and, on Windows, letters) are written.
pub(super) fn alias_key(p: &str) -> String {
    let k = p.trim().replace('\\', "/");
    if cfg!(windows) { k.to_lowercase() } else { k }
}

/// The app saved `real` for `runtime`'s `plugin`, which named it `asked`.
pub fn alias(runtime: RuntimeId, plugin: &str, asked: &str, real: &Path) {
    let key = alias_key(asked);
    if key.is_empty() || key == alias_key(&real.to_string_lossy()) {
        return;
    }
    let mut all = ALIASES.lock().unwrap_or_else(|e| e.into_inner());
    let list = all
        .get_or_insert_with(Default::default)
        .entry(owner(runtime, plugin))
        .or_default();
    list.retain(|(k, _)| *k != key);
    list.push((key, real.to_path_buf()));
    if list.len() > ALIASES_PER_PLUGIN {
        list.remove(0);
    }
}

/// The real path of a file the app saved for `runtime`'s `plugin` under the
/// path `p` it named, if it did.
pub fn unalias(runtime: RuntimeId, plugin: &str, p: &str) -> Option<PathBuf> {
    if plugin.is_empty() || p.is_empty() {
        return None;
    }
    let key = alias_key(p);
    ALIASES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(&owner(runtime, plugin))?
        .iter()
        .rev()
        .find(|(k, _)| *k == key)
        .map(|(_, real)| real.clone())
}

/// `p`, or the real path of the file the app saved under it.
fn real_path(runtime: RuntimeId, plugin: &str, p: &str) -> String {
    unalias(runtime, plugin, p).map_or_else(|| p.to_string(), |r| r.to_string_lossy().into_owned())
}

fn same_component(a: Component<'_>, b: Component<'_>, fold_case: bool) -> bool {
    if !fold_case {
        return a == b;
    }
    match (a, b) {
        (Component::Prefix(pa), Component::Prefix(pb)) => pa
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
        (Component::RootDir, Component::RootDir)
        | (Component::CurDir, Component::CurDir)
        | (Component::ParentDir, Component::ParentDir) => true,
        (Component::Normal(na), Component::Normal(nb)) => {
            na.to_string_lossy().to_lowercase() == nb.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

fn path_eq_folded(a: &Path, b: &Path, fold_case: bool) -> bool {
    let mut ca = a.components();
    let mut cb = b.components();
    loop {
        match (ca.next(), cb.next()) {
            (Some(x), Some(y)) if same_component(x, y, fold_case) => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn path_starts_with_folded(path: &Path, base: &Path, fold_case: bool) -> bool {
    let mut cp = path.components();
    for b in base.components() {
        let Some(p) = cp.next() else {
            return false;
        };
        if !same_component(p, b, fold_case) {
            return false;
        }
    }
    true
}

#[cfg(windows)]
fn has_ntfs_ads(p: &Path) -> bool {
    p.components()
        .any(|c| matches!(c, Component::Normal(seg) if seg.to_string_lossy().contains(':')))
}

fn matches_granted_pick(wanted: &Path, base: &Path, folder: bool) -> bool {
    let fold = cfg!(windows);
    let lexical_ok = path_eq_folded(wanted, base, fold)
        || (folder && path_starts_with_folded(wanted, base, fold));
    if !lexical_ok {
        return false;
    }
    // Walk up from `wanted` to the deepest existing entry (including dangling
    // symlinks and broken junctions, which `Path::exists()` would skip over).
    let mut probe = wanted.to_path_buf();
    loop {
        match std::fs::symlink_metadata(&probe) {
            Ok(_) => {
                let Ok(canon_probe) = std::fs::canonicalize(&probe) else {
                    return false;
                };
                if !folder {
                    return true;
                }
                if let Ok(canon_base) = std::fs::canonicalize(base) {
                    return path_starts_with_folded(&canon_probe, &canon_base, fold);
                }
                // `base` itself does not exist on disk yet: allow only when
                // `probe` walked strictly above `base` (nothing under `base` exists).
                return !path_eq_folded(base, &probe, fold)
                    && path_starts_with_folded(base, &probe, fold);
            }
            Err(_) => {
                if !probe.pop() {
                    return true;
                }
            }
        }
    }
}

/// The path a plugin named when a dialog pick covers it.
fn granted_path(granted: &[Pick], p: &str) -> Option<PathBuf> {
    let raw = Path::new(p);
    if granted.is_empty() || !raw.is_absolute() {
        return None;
    }
    let wanted = normalize(raw);
    // Reject NTFS alternate data streams (`file.txt:name`, `dir:stream`) just
    // like `resolve()` does for plugin home folders.
    #[cfg(windows)]
    if has_ntfs_ads(&wanted) {
        return None;
    }
    granted
        .iter()
        .any(|(path, folder)| matches_granted_pick(&wanted, path, *folder))
        .then_some(wanted)
}

/// `p` when it is a folder above something the user picked (the folder a
/// save dialog chose for the file, the drive a picked folder is on).
fn ancestor_of_pick(granted: &[Pick], p: &str) -> Option<PathBuf> {
    let raw = Path::new(p);
    if granted.is_empty() || !raw.is_absolute() {
        return None;
    }
    let wanted = normalize(raw);
    let fold = cfg!(windows);
    granted
        .iter()
        .any(|(path, _)| {
            !path_eq_folded(path, &wanted, fold) && path_starts_with_folded(path, &wanted, fold)
        })
        .then_some(wanted)
}

/// An operation on a folder above a pick: it may be checked, as a plugin
/// does before it writes the file the user chose in it, and nothing more.
/// Node's `mkdir -p` of a folder that is there does nothing; one that is
/// not there would make a folder the user did not pick, so it is refused.
fn ancestor_op(path: &Path, p: &str, op: &str, arg: &Value) -> Result<Value, String> {
    match op {
        "exists" => Ok(json!(path.exists())),
        "stat" => stat_json(path, p),
        "mkdir" if path.is_dir() => {
            if arg["recursive"].as_bool() == Some(true) {
                Ok(Value::Null)
            } else {
                Err(format!("EEXIST: file already exists, mkdir '{p}'"))
            }
        }
        _ => Err(format!(
            "EACCES: permission denied, '{p}' is outside this plugin's data folder"
        )),
    }
}

/// `fs.stat`'s answer for `path`.
fn stat_json(path: &Path, p: &str) -> Result<Value, String> {
    let m = std::fs::metadata(path).map_err(|e| io_err(e, "stat", p))?;
    let ms = |t: std::io::Result<std::time::SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as f64 * 1e3 + f64::from(d.subsec_nanos()) / 1e6)
    };
    let modified = ms(m.modified()).unwrap_or(0.0);
    Ok(json!({
        "size": m.len(),
        "file": m.is_file(),
        "dir": m.is_dir(),
        "mtimeMs": modified,
        "atimeMs": ms(m.accessed()).unwrap_or(modified),
        "birthtimeMs": ms(m.created()).unwrap_or(modified),
        "mode": mode_of(&m),
    }))
}

/// Its kind and who may do what with it, as `stat` packs them.
#[cfg(unix)]
fn mode_of(m: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;
    m.mode()
}

/// Its kind and, as Node makes them up on Windows, everybody's rights.
#[cfg(not(unix))]
fn mode_of(m: &std::fs::Metadata) -> u32 {
    let kind = if m.is_dir() { 0o40000 } else { 0o100_000 };
    kind | if m.permissions().readonly() {
        0o444
    } else {
        0o666
    }
}

/// A write to a path the user picked.
fn write_granted(
    path: &Path,
    p: &str,
    data: &[u8],
    append: bool,
    in_folder: bool,
) -> Result<(), String> {
    use std::io::Write;
    if data.len() as u64 > PLUGIN_QUOTA {
        return Err(format!("ENOSPC: no space left on device, write '{p}'"));
    }
    if append {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| io_err(e, "open", p))?;
        f.write_all(data).map_err(|e| io_err(e, "write", p))?;
    } else if !in_folder {
        // Single-file grant (`folder: false`): write the granted path directly
        // so we never create or clobber a sibling `.tmp` outside the grant.
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .map_err(|e| io_err(e, "open", p))?;
        f.write_all(data).map_err(|e| io_err(e, "write", p))?;
        let _ = f.sync_all();
    } else {
        super::storage::write_atomic_unique(path, data).map_err(|e| io_err(e, "open", p))?;
    }
    Ok(())
}

/// A write in the plugin's data folder `home`, within `quota`.
fn write_within(
    home: &Path,
    path: &Path,
    p: &str,
    data: &[u8],
    append: bool,
    quota: u64,
) -> Result<(), String> {
    let len = data.len() as u64;
    if append {
        reserve(home, len, quota, p)?;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| io_err(e, "open", p))?;
        f.write_all(data).map_err(|e| io_err(e, "write", p))?;
    } else {
        let old = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        reserve(home, len.saturating_sub(old), quota, p)?;
        super::storage::write_atomic(path, data).map_err(|e| io_err(e, "open", p))?;
        if old > len {
            forget_usage(home);
        }
    }
    Ok(())
}

/// Maximum bytes returned by one [`read_range`] call (4 MiB).
pub const MAX_READ_RANGE: usize = 4 << 20;

/// Where a path a plugin named is.
pub(super) enum Place {
    /// In its data folder.
    Home(PathBuf),
    /// What the user picked for it in a file dialog, or in it.
    Picked(PathBuf),
}

impl Place {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Home(path) | Self::Picked(path) => path,
        }
    }
}

/// What one plugin's `fs` reaches: its data folder, up to a quota, and what
/// the user picked for it.
pub(super) struct Reach<'a> {
    pub(super) owner: Owner,
    pub(super) home: &'a Path,
    pub(super) quota: u64,
    granted: Vec<Pick>,
}

impl<'a> Reach<'a> {
    fn of(runtime: RuntimeId, plugin: &str, home: &'a Path) -> Self {
        Self {
            owner: owner(runtime, plugin),
            home,
            quota: PLUGIN_QUOTA,
            granted: granted_to(runtime, plugin),
        }
    }

    /// Where `p` is, or a refusal. The data folder exists after it.
    pub(super) fn place(&self, p: &str) -> Result<Place, String> {
        if let Some(path) = granted_path(&self.granted, p) {
            return Ok(Place::Picked(path));
        }
        std::fs::create_dir_all(self.home)
            .map_err(|e| io_err(e, "mkdir", &self.home.to_string_lossy()))?;
        resolve(self.home, p).map(Place::Home)
    }

    /// Whether `path` is the data folder itself.
    pub(super) fn is_home(&self, path: &Path) -> bool {
        path_eq_folded(path, &normalize(self.home), cfg!(windows))
    }

    /// Whether `path` is covered by a granted folder pick (`folder: true`),
    /// allowing safe sibling temp files inside that folder.
    fn in_granted_folder(&self, path: &Path) -> bool {
        self.granted
            .iter()
            .any(|(base, folder)| *folder && matches_granted_pick(path, base, true))
    }
}

/// [`Reach::place`] of `p`, or of the file the app saved under that name.
fn resolve_readable(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    p: &str,
) -> Result<PathBuf, String> {
    let place = Reach::of(runtime, plugin, home).place(&real_path(runtime, plugin, p))?;
    Ok(place.path().to_path_buf())
}

/// The operations whose bytes go beside their description: `read` (all, or
/// `length` bytes from `offset` on), `write` and `writeAt`.
pub fn bytes_op(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    arg: &Value,
    data: Option<Vec<u8>>,
) -> Result<Option<Vec<u8>>, String> {
    let p = arg["path"].as_str().unwrap_or_default();
    let offset = arg["offset"].as_u64();
    let data = data.unwrap_or_default();
    match arg["op"].as_str().unwrap_or_default() {
        "read" => match (offset, arg["length"].as_u64()) {
            (None, None) => read_bytes(runtime, plugin, home, p),
            (offset, length) => {
                let length =
                    length.map_or(MAX_READ_RANGE, |n| n.min(MAX_READ_RANGE as u64) as usize);
                read_range(runtime, plugin, home, p, offset.unwrap_or(0), length)
            }
        }
        .map(Some),
        "write" => {
            let append = arg["append"].as_bool() == Some(true);
            write_bytes(runtime, plugin, home, p, &data, append).map(|()| None)
        }
        "writeAt" => {
            let reach = Reach::of(runtime, plugin, home);
            let place = reach.place(&real_path(runtime, plugin, p))?;
            super::fsfiles::write_at(&reach, &place, p, offset.unwrap_or(0), &data).map(|()| None)
        }
        op => Err(format!("EINVAL: fs {op} has no bytes")),
    }
}

/// `fs.readFile` for `runtime`'s `plugin` with the bytes as they are (no
/// base64), from its data folder `home` or a path the user picked for it.
pub fn read_bytes(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    p: &str,
) -> Result<Vec<u8>, String> {
    let path = resolve_readable(runtime, plugin, home, p)?;
    std::fs::read(&path).map_err(|e| io_err(e, "open", p))
}

/// Read up to `length` bytes (capped at [`MAX_READ_RANGE`]) starting at
/// `offset` from a file inside the plugin's sandbox or user-picked paths.
pub fn read_range(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    p: &str,
    offset: u64,
    length: usize,
) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = resolve_readable(runtime, plugin, home, p)?;
    let mut file = std::fs::File::open(&path).map_err(|e| io_err(e, "open", p))?;
    let want = length.min(MAX_READ_RANGE);
    if want == 0 {
        return Ok(Vec::new());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| io_err(e, "read", p))?;
    let mut buf = vec![0u8; want];
    let mut got = 0;
    while got < want {
        let n = file
            .read(&mut buf[got..])
            .map_err(|e| io_err(e, "read", p))?;
        if n == 0 {
            break;
        }
        got += n;
    }
    buf.truncate(got);
    Ok(buf)
}

/// `fs.writeFile`/`appendFile` for `runtime`'s `plugin` with the bytes as
/// they are (no base64: a 100 MB model as base64 would not fit the
/// plugins' memory).
pub fn write_bytes(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    p: &str,
    data: &[u8],
    append: bool,
) -> Result<(), String> {
    let reach = Reach::of(runtime, plugin, home);
    let place = reach.place(&real_path(runtime, plugin, p))?;
    write_to(&reach, &place, p, data, append)
}

/// A file's new contents, or more of them, at `place`.
fn write_to(
    reach: &Reach,
    place: &Place,
    p: &str,
    data: &[u8],
    append: bool,
) -> Result<(), String> {
    super::fsfiles::making(reach, place, |path| match place {
        Place::Picked(_) => write_granted(path, p, data, append, reach.in_granted_folder(path)),
        Place::Home(_) => write_within(reach.home, path, p, data, append, reach.quota),
    })
}

/// The most a plugin may keep in its data folder.
pub const PLUGIN_QUOTA: u64 = 256 << 20;

/// How long a data folder's measured size is trusted before it is measured
/// again (programs a plugin starts may write there too).
const USAGE_FRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// Each data folder's size, as last measured and kept up to date by writes.
static USAGE: std::sync::Mutex<
    Option<std::collections::HashMap<PathBuf, (u64, std::time::Instant)>>,
> = std::sync::Mutex::new(None);

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(_) => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                Err(_) => {}
            }
        }
    }
    total
}

/// Reserve `grow` more bytes in `home` (a write replacing `old` bytes with
/// `grow + old`), or refuse when that passes `quota`.
pub(super) fn reserve(home: &Path, grow: u64, quota: u64, p: &str) -> Result<(), String> {
    let mut usage = USAGE.lock().unwrap_or_else(|e| e.into_inner());
    let map = usage.get_or_insert_with(Default::default);
    let now = std::time::Instant::now();
    let used = match map.get(home) {
        Some((n, at)) if now.duration_since(*at) < USAGE_FRESH => *n,
        _ => dir_size(home),
    };
    if grow > 0 && used.saturating_add(grow) > quota {
        map.insert(home.to_path_buf(), (used, now));
        return Err(format!(
            "ENOSPC: no space left on device, write '{p}' (a plugin may keep {} MB in its data folder)",
            quota >> 20
        ));
    }
    let at = map.get(home).map_or(now, |(_, at)| *at);
    let at = if now.duration_since(at) < USAGE_FRESH {
        at
    } else {
        now
    };
    map.insert(home.to_path_buf(), (used.saturating_add(grow), at));
    Ok(())
}

/// The folder's size is unknown after a removal or rename: measure again.
pub(super) fn forget_usage(home: &Path) {
    if let Some(map) = USAGE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.remove(home);
    }
}

/// `runtime`'s plugin was removed along with its data folder `home`: the
/// size kept for the folder and the file dialog picks kept for the plugin
/// go too.
pub fn forget_plugin(runtime: RuntimeId, plugin: &str, home: &Path) {
    forget_usage(home);
    let owner = owner(runtime, plugin);
    super::fsfiles::forget(&owner);
    if let Some(all) = GRANTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.remove(&owner);
    }
    if let Some(all) = ALIASES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.remove(&owner);
    }
}

/// `runtime` stopped: what it kept of its plugins' picks and aliases goes
/// (the picks are saved with the plugins' records, and the next runtime
/// restores them from there).
pub fn stop_runtime(runtime: RuntimeId) {
    super::fsfiles::forget_runtime(runtime);
    if let Some(all) = GRANTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.retain(|(r, _), _| *r != runtime);
    }
    if let Some(all) = ALIASES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.retain(|(r, _), _| *r != runtime);
    }
}

/// Run one fs operation in the sandbox `home`, with no dialog picks.
#[cfg(test)]
pub fn fs_op(home: &Path, arg: &Value) -> Result<Value, String> {
    fs_op_within(&Reach::of(RuntimeId::unique(), "", home), arg)
}

/// [`fs_op`] for `runtime`'s plugin: its data folder, and what the user
/// picked for it in a file dialog.
pub fn fs_op_for(
    runtime: RuntimeId,
    plugin: &str,
    home: &Path,
    arg: &Value,
) -> Result<Value, String> {
    let mut arg = arg.clone();
    for k in ["path", "to"] {
        if let Some(real) = arg[k].as_str().and_then(|p| unalias(runtime, plugin, p)) {
            arg[k] = json!(real.to_string_lossy());
        }
    }
    fs_op_within(&Reach::of(runtime, plugin, home), &arg)
}

fn fs_op_within(reach: &Reach, arg: &Value) -> Result<Value, String> {
    let home = reach.home;
    let op = arg["op"].as_str().unwrap_or_default();
    if op == "home" {
        std::fs::create_dir_all(home).map_err(|e| io_err(e, "mkdir", &home.to_string_lossy()))?;
        return Ok(json!(home.to_string_lossy()));
    }
    let p = arg["path"].as_str().unwrap_or_default();

    // Discord IPC discovery, outside the sandbox but read-only and filtered.
    if op == "readdir" && is_pipe_namespace(p) {
        return Ok(Value::Array(list_discord(Path::new(r"\\.\pipe\"))));
    }
    if op == "readdir"
        && temp_dirs().iter().any(|t| {
            let wanted = normalize(Path::new(p));
            normalize(t) == wanted
                || DISCORD_SANDBOX_DIRS
                    .iter()
                    .any(|sub| normalize(&t.join(sub)) == wanted)
        })
    {
        return Ok(Value::Array(list_discord(Path::new(p))));
    }
    // Only where Discord's endpoints are: an existence check of a network
    // path (`\\host\share\discord-ipc-0`) would make Windows sign in there.
    if op == "exists" && super::net::is_discord_ipc_path(p) {
        return Ok(json!(Path::new(p).exists()));
    }
    if op == "realpath"
        && temp_dirs()
            .iter()
            .any(|t| normalize(t) == normalize(Path::new(p)))
    {
        return Ok(json!(
            std::fs::canonicalize(p)
                .map(|c| c.to_string_lossy().into_owned())
                .unwrap_or_else(|_| p.to_string())
        ));
    }

    let place = match reach.place(p) {
        Ok(place) => place,
        Err(refused) => {
            return match ancestor_of_pick(&reach.granted, p) {
                Some(path) => ancestor_op(&path, p, op, arg),
                None => Err(refused),
            };
        }
    };
    let path = place.path();
    match op {
        "exists" => Ok(json!(path.exists())),
        "read" => std::fs::read(path)
            .map(|b| json!(B64.encode(b)))
            .map_err(|e| io_err(e, "open", p)),
        "write" => {
            let data = B64
                .decode(arg["data"].as_str().unwrap_or_default())
                .map_err(|e| format!("EINVAL: {e}"))?;
            let append = arg["append"].as_bool() == Some(true);
            write_to(reach, &place, p, &data, append)?;
            Ok(Value::Null)
        }
        "readdir" => {
            let mut v = Vec::new();
            for e in std::fs::read_dir(path).map_err(|e| io_err(e, "scandir", p))? {
                let e = e.map_err(|e| io_err(e, "scandir", p))?;
                v.push(json!({ "name": e.file_name().to_string_lossy(), "dir": e.file_type().map(|t| t.is_dir()).unwrap_or(false) }));
            }
            Ok(Value::Array(v))
        }
        "stat" => stat_json(path, p),
        "realpath" => {
            if !path.exists() {
                return Err(format!("ENOENT: no such file or directory, realpath '{p}'"));
            }
            Ok(json!(path.to_string_lossy()))
        }
        _ => super::fsfiles::op(reach, &place, p, op, arg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L2: a plugin's data folder has a quota: writes, appends and copies
    /// past it fail with ENOSPC; replacing or removing files makes room.
    #[test]
    fn the_data_folder_has_a_quota() {
        let home = std::env::temp_dir().join(format!("tidalfast-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let quota = 1000;
        let reach = Reach {
            quota,
            ..Reach::of(RuntimeId::unique(), "", &home)
        };
        let op = |a: Value| fs_op_within(&reach, &a);
        let data = |n: usize| B64.encode(vec![b'x'; n]);
        op(json!({ "op": "write", "path": "a", "data": data(600) })).unwrap();
        let e = op(json!({ "op": "write", "path": "b", "data": data(600) })).unwrap_err();
        assert!(e.starts_with("ENOSPC"), "{e}");
        let e = op(json!({ "op": "write", "path": "a", "data": data(500), "append": true }))
            .unwrap_err();
        assert!(e.starts_with("ENOSPC"), "{e}");
        let e = op(json!({ "op": "copy", "path": "a", "to": "c" })).unwrap_err();
        assert!(e.starts_with("ENOSPC"), "{e}");
        // Rewriting the same file in place fits.
        op(json!({ "op": "write", "path": "a", "data": data(900) })).unwrap();
        op(json!({ "op": "remove", "path": "a" })).unwrap();
        op(json!({ "op": "write", "path": "b", "data": data(900) })).unwrap();
        assert!(!home.join("b.tmp").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn refuses_paths_outside_the_sandbox() {
        let dir = std::env::temp_dir().join(format!("luna-fs-{}", std::process::id()));
        let home = dir.join("plugin");
        assert!(
            fs_op(
                &home,
                &json!({ "op": "write", "path": "a.txt", "data": B64.encode("hi") })
            )
            .is_ok()
        );
        assert_eq!(
            fs_op(&home, &json!({ "op": "read", "path": "a.txt" })).unwrap(),
            json!(B64.encode("hi"))
        );
        let err = fs_op(&home, &json!({ "op": "read", "path": "../escape.txt" })).unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        let outside = dir.join("other.txt");
        let err = fs_op(
            &home,
            &json!({ "op": "write", "path": outside.to_string_lossy(), "data": "" }),
        )
        .unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        let err = fs_op(&home, &json!({ "op": "read", "path": "missing" })).unwrap_err();
        assert!(err.starts_with("ENOENT"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `existsSync` of a network path named like a Discord pipe is refused
    /// as outside the data folder, never probed (probing a UNC path makes
    /// Windows sign in to that host).
    #[test]
    fn network_paths_are_not_probed() {
        let home = std::env::temp_dir().join(format!("luna-fs-unc-{}", std::process::id()));
        for p in [
            r"\\evil.example\share\discord-ipc-0",
            "//evil.example/pipe/discord-ipc-0",
            r"\\evil.example\pipe\discord-ipc-0",
        ] {
            let r = fs_op(&home, &json!({ "op": "exists", "path": p }));
            assert!(
                r.as_ref().is_err_and(|e| e.starts_with("EACCES")),
                "{p}: {r:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Flatpak Discord's sockets sit in its own folder under the runtime
    /// directory; plugins may list the Discord sockets there and nothing else.
    #[cfg(unix)]
    #[test]
    fn lists_discord_sockets_in_sandboxed_discord_folders() {
        let flatpak = std::env::temp_dir().join("app/com.discordapp.Discord");
        std::fs::create_dir_all(&flatpak).unwrap();
        let socket = flatpak.join(format!("discord-ipc-{}", 90 + std::process::id() % 9));
        let other = flatpak.join(format!("tidalfast-test-{}", std::process::id()));
        std::fs::write(&socket, "").unwrap();
        std::fs::write(&other, "").unwrap();
        let home = std::env::temp_dir().join(format!("luna-fs-ipc-{}", std::process::id()));
        let listed = fs_op(
            &home,
            &json!({ "op": "readdir", "path": flatpak.to_string_lossy() }),
        );
        let _ = std::fs::remove_file(&socket);
        let _ = std::fs::remove_file(&other);
        let names: Vec<String> = listed
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap().to_string())
            .collect();
        let socket_name = socket.file_name().unwrap().to_string_lossy().into_owned();
        assert!(names.contains(&socket_name), "{names:?}");
        assert!(names.iter().all(|name| name.starts_with("discord-ipc-")));
    }

    /// A file the app saved for a plugin elsewhere than the path it named
    /// (a song in the folder the user chose) is that path for the plugin's
    /// `fs` and for the programs it runs; for other plugins it is not.
    #[test]
    fn a_saved_file_is_reached_by_the_path_the_plugin_named() {
        let base = std::env::temp_dir().join(format!("luna-fs-alias-{}", std::process::id()));
        let (home, chosen) = (base.join("home"), base.join("chosen"));
        std::fs::create_dir_all(&chosen).unwrap();
        let real = chosen.join("7.wav");
        std::fs::write(&real, b"song").unwrap();
        let (plugin, asked) = ("aliased", "/Plugin/Cache/7.flac");
        let rt = RuntimeId::unique();
        grant(rt, plugin, &chosen, true);
        alias(rt, plugin, asked, &real);
        assert_eq!(read_bytes(rt, plugin, &home, asked).unwrap(), b"song");
        let other_spelling = r"\Plugin\Cache\7.flac";
        let exists = |p: &str, rt: RuntimeId, who: &str| {
            fs_op_for(rt, who, &home, &json!({ "op": "exists", "path": p }))
        };
        assert_eq!(exists(other_spelling, rt, plugin), Ok(json!(true)));
        for (rt, who) in [(rt, "another"), (RuntimeId::unique(), plugin)] {
            let r = exists(asked, rt, who);
            assert!(r.is_err() || r == Ok(json!(false)), "{r:?}");
        }
        let (program, mut args) = if cfg!(windows) {
            ("cmd", vec!["/d".to_string(), "/c".into(), "type".into()])
        } else {
            ("cat", Vec::new())
        };
        args.push(asked.into());
        let req = super::super::child::Request {
            runtime: rt,
            plugin: plugin.into(),
            file: program.into(),
            args,
            ..Default::default()
        };
        let p = super::super::child::prepare(&req, &home).unwrap();
        assert_eq!(
            p.spec.args.last().unwrap(),
            &real.to_string_lossy().into_owned()
        );
        let stat = fs_op_for(rt, plugin, &home, &json!({ "op": "stat", "path": asked })).unwrap();
        assert_eq!(stat["size"], json!(4));
        forget_plugin(rt, plugin, &home);
        assert_eq!(unalias(rt, plugin, asked), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn read_range_reads_slices_respects_sandbox_cap_and_grants() {
        let base = std::env::temp_dir().join(format!("luna-fs-range-{}", std::process::id()));
        let (home, chosen) = (base.join("home"), base.join("chosen"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&chosen).unwrap();
        let data: Vec<u8> = (0u8..=99).collect();
        std::fs::write(home.join("clip.bin"), &data).unwrap();
        let picked = chosen.join("song.flac");
        std::fs::write(&picked, b"fLaC0123456789").unwrap();

        let rt = RuntimeId::unique();
        let plugin = "range-test";

        // Sandboxed reads inside plugin home return exact slice and empty past EOF.
        assert_eq!(
            read_range(rt, plugin, &home, "clip.bin", 10, 5).unwrap(),
            vec![10, 11, 12, 13, 14]
        );
        assert_eq!(
            read_range(rt, plugin, &home, "clip.bin", 97, 20).unwrap(),
            vec![97, 98, 99]
        );
        assert!(
            read_range(rt, plugin, &home, "clip.bin", 200, 16)
                .unwrap()
                .is_empty()
        );
        assert!(
            read_range(rt, plugin, &home, "clip.bin", 0, 0)
                .unwrap()
                .is_empty()
        );

        // Requests larger than MAX_READ_RANGE are capped rather than failing or allocating unboundedly.
        assert_eq!(
            read_range(rt, plugin, &home, "clip.bin", 0, MAX_READ_RANGE + 1024)
                .unwrap()
                .len(),
            data.len()
        );

        // Traversal and ungranted paths outside home are refused.
        let err = read_range(rt, plugin, &home, "../chosen/song.flac", 0, 4).unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        let err = read_range(rt, plugin, &home, &picked.to_string_lossy(), 0, 4).unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");

        // Granting the folder allows ranged reads on picked files.
        grant(rt, plugin, &chosen, true);
        assert_eq!(
            read_range(rt, plugin, &home, &picked.to_string_lossy(), 4, 6).unwrap(),
            b"012345"
        );
        forget_plugin(rt, plugin, &home);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn granted_path_blocks_symlink_escape_from_picked_folder() {
        let base = std::env::temp_dir().join(format!("luna-fs-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let chosen = base.join("chosen");
        let outside = base.join("outside");
        std::fs::create_dir_all(&chosen).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let secret = outside.join("secret.txt");
        std::fs::write(&secret, b"top-secret").unwrap();
        let link = chosen.join("escape");

        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside, &link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&outside, &link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(&outside)
                .output()
                .is_ok_and(|o| o.status.success());

        assert!(linked, "failed to create test symlink/junction");
        let picks = vec![(normalize(&chosen), true)];
        // Existing file reached through symlink outside the picked folder is refused.
        let escaped_existing = link.join("secret.txt");
        assert_eq!(
            granted_path(&picks, &escaped_existing.to_string_lossy()),
            None
        );
        // Non-existent file under symlink pointing outside the picked folder is refused.
        let escaped_new = link.join("new.txt");
        assert_eq!(granted_path(&picks, &escaped_new.to_string_lossy()), None);
        // Normal file directly inside the picked folder is still allowed.
        let inside = chosen.join("ok.txt");
        assert_eq!(
            granted_path(&picks, &inside.to_string_lossy()),
            Some(normalize(&inside))
        );

        #[cfg(windows)]
        let _ = std::fs::remove_dir(&link);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn granted_path_case_folded_prefix_and_windows_ads_checks() {
        // Component-wise case-folded prefix check works across platforms when enabled
        // and never falsely matches a sibling directory sharing a string prefix.
        assert!(path_starts_with_folded(
            Path::new("/Users/Alice/Music/Track.flac"),
            Path::new("/users/alice/music"),
            true
        ));
        assert!(!path_starts_with_folded(
            Path::new("/Users/Alice/Music2/Track.flac"),
            Path::new("/users/alice/music"),
            true
        ));
        assert!(path_eq_folded(
            Path::new("/Users/Alice/Song.flac"),
            Path::new("/users/alice/song.flac"),
            true
        ));

        #[cfg(windows)]
        {
            let base = std::env::temp_dir().join(format!("luna-fs-win-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let chosen = base.join("PickedFolder");
            std::fs::create_dir_all(&chosen).unwrap();
            let picks = vec![(normalize(&chosen), true)];

            // Differently-cased subpath on Windows is accepted.
            let sub_upper = chosen
                .join("SubDir")
                .join("Song.flac")
                .to_string_lossy()
                .to_uppercase();
            assert!(
                granted_path(&picks, &sub_upper).is_some(),
                "expected case-folded match for {sub_upper}"
            );

            // NTFS alternate data streams under a picked folder are rejected.
            let ads_file = format!("{}:hidden", chosen.join("song.flac").to_string_lossy());
            let ads_dir = format!("{}:stream", chosen.to_string_lossy());
            assert_eq!(granted_path(&picks, &ads_file), None);
            assert_eq!(granted_path(&picks, &ads_dir), None);

            let _ = std::fs::remove_dir_all(&base);
        }
    }

    #[test]
    fn discord_sandbox_dirs_cover_modern_flatpak_and_snap_clients() {
        for expected in [
            "app/com.discordapp.Discord",
            "app/com.discordapp.DiscordCanary",
            "app/com.discordapp.DiscordPTB",
            "snap.discord",
            "snap.discord-canary",
            "snap.discord-ptb",
            "app/dev.vencord.Vesktop",
            ".flatpak/dev.vencord.Vesktop/xdg-run",
            "app/io.github.equicord.equibop",
            ".flatpak/io.github.equicord.equibop/xdg-run",
            "app/dev.kiosk.Legcord",
        ] {
            assert!(
                DISCORD_SANDBOX_DIRS.contains(&expected),
                "missing Discord IPC sandbox dir {expected}"
            );
        }
        // `readdir` allows read-only Discord IPC discovery under each sandbox subdir.
        let home = std::env::temp_dir().join(format!("luna-fs-ipc-{}", std::process::id()));
        for sub in [
            "app/dev.vencord.Vesktop",
            "app/com.discordapp.DiscordPTB",
            "snap.discord-ptb",
            "app/io.github.equicord.equibop",
            ".flatpak/io.github.equicord.equibop/xdg-run",
            "app/dev.kiosk.Legcord",
        ] {
            let candidate = std::env::temp_dir().join(sub);
            let res = fs_op(
                &home,
                &json!({ "op": "readdir", "path": candidate.to_string_lossy() }),
            );
            assert!(
                res.is_ok(),
                "expected Discord IPC readdir allowed for {sub}: {res:?}"
            );
        }
        #[cfg(not(windows))]
        {
            let dirs = ipc_dirs();
            let tmp = normalize(&std::env::temp_dir());
            for sub in DISCORD_SANDBOX_DIRS {
                assert!(
                    dirs.contains(&tmp.join(sub)),
                    "ipc_dirs missing {}",
                    tmp.join(sub).display()
                );
            }
        }
    }

    #[test]
    fn resolve_rejects_dangling_symlink_escape_from_home() {
        let base = std::env::temp_dir().join(format!("luna-fs-dangling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let outside = base.join("outside_target");
        std::fs::create_dir_all(&home).unwrap();
        let link = home.join("escape");

        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside, &link).is_ok();
        #[cfg(windows)]
        let linked = {
            std::fs::create_dir_all(&outside).unwrap();
            let ok = std::os::windows::fs::symlink_dir(&outside, &link).is_ok()
                || std::process::Command::new("cmd")
                    .args(["/d", "/c", "mklink", "/J"])
                    .arg(&link)
                    .arg(&outside)
                    .output()
                    .is_ok_and(|o| o.status.success());
            let _ = std::fs::remove_dir(&outside);
            ok
        };
        assert!(linked, "failed to create dangling symlink/junction");

        // Both the dangling link itself and paths beneath it must fail closed with EACCES.
        let err = resolve(&home, "escape").unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        let err = resolve(&home, "escape/created.txt").unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        let err = fs_op(
            &home,
            &json!({ "op": "write", "path": "escape", "data": B64.encode("pwn"), "append": true }),
        )
        .unwrap_err();
        assert!(err.starts_with("EACCES"), "{err}");
        assert!(!outside.exists(), "must not create target outside home");

        #[cfg(windows)]
        let _ = std::fs::remove_dir(&link);
        #[cfg(unix)]
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn single_file_grant_does_not_create_or_clobber_tmp_sibling() {
        let base = std::env::temp_dir().join(format!("luna-fs-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let outside = base.join("outside");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let target = outside.join("export.json");
        let sibling_tmp = outside.join("export.json.tmp");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&sibling_tmp, b"keep-sibling").unwrap();

        let rt = RuntimeId::unique();
        grant(rt, "exporter", &target, false);
        write_bytes(
            rt,
            "exporter",
            &home,
            &target.to_string_lossy(),
            b"updated",
            false,
        )
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"updated");
        assert_eq!(std::fs::read(&sibling_tmp).unwrap(), b"keep-sibling");

        forget_plugin(rt, "exporter", &home);
        let _ = std::fs::remove_dir_all(&base);
    }
}
