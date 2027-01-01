//! What plugins' `fs` does to files as they stand: writing at a position,
//! lengths, times and modes, and making, moving, copying and removing in the
//! plugin's data folder and in what the user picked for it
//! ([`super::fsops`]).
//!
//! Where the user picked a folder, a plugin may write files, so it may move
//! or copy one there too. What it may take away again (remove, move) is only
//! what it made there itself since it started: the user's own files stay.

use std::collections::{HashMap, HashSet};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::RuntimeId;
use super::fsops::{Owner, PLUGIN_QUOTA, Place, Reach, forget_usage, io_err, reserve};

/// What each plugin made in the places the user picked for it.
static MADE: Mutex<Option<HashMap<Owner, HashSet<String>>>> = Mutex::new(None);

/// The most things remembered for one plugin; what it makes after that
/// stays for good.
const MADE_PER_PLUGIN: usize = 20_000;

fn with_made<T>(owner: &Owner, f: impl FnOnce(&mut HashSet<String>) -> T) -> T {
    let mut all = MADE.lock().unwrap_or_else(|e| e.into_inner());
    f(all
        .get_or_insert_with(Default::default)
        .entry(owner.clone())
        .or_default())
}

/// The form a path is remembered in. Only Windows reads `\` as `/` and
/// ignores letter case; no space is trimmed, or a new file beside one of the
/// user's would count as that one.
fn key(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.into_owned()
    }
}

fn is_made(owner: &Owner, path: &Path) -> bool {
    with_made(owner, |made| made.contains(&key(path)))
}

/// `path` is new and the plugin's own work.
fn mark(owner: &Owner, path: &Path) {
    with_made(owner, |made| {
        if made.len() < MADE_PER_PLUGIN {
            made.insert(key(path));
        }
    });
}

/// `path` and all in it are gone from where they were.
fn unmark(owner: &Owner, path: &Path) {
    let (path, below) = (key(path), format!("{}/", key(path)));
    with_made(owner, |made| {
        made.retain(|k| *k != path && !k.starts_with(&below));
    });
}

/// Nothing is remembered of what the plugin made.
pub(super) fn forget(owner: &Owner) {
    if let Some(all) = MADE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.remove(owner);
    }
}

/// Nothing is remembered of what `runtime`'s plugins made.
pub(super) fn forget_runtime(runtime: RuntimeId) {
    if let Some(all) = MADE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.retain(|(r, _), _| *r != runtime);
    }
}

/// Whether something has this name, a link to nowhere included.
fn there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Runs `write`, which may make the file at `place`, and remembers it when
/// it did.
pub(super) fn making<T>(
    reach: &Reach,
    place: &Place,
    write: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let new = matches!(place, Place::Picked(path) if !there(path));
    let done = write(place.path())?;
    if new {
        mark(&reach.owner, place.path());
    }
    Ok(done)
}

/// Everything in the folder `dir`, however deep.
fn all_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                open.push(e.path());
            }
            found.push(e.path());
        }
    }
    found
}

fn not_its_own(op: &str, p: &str) -> String {
    format!("EACCES: permission denied, {op} '{p}' (a plugin may take away only what it made here)")
}

fn too_much(p: &str) -> String {
    format!("ENOSPC: no space left on device, write '{p}'")
}

/// Room for `grow` more bytes at `place`.
fn room(reach: &Reach, place: &Place, grow: u64, p: &str) -> Result<(), String> {
    match place {
        Place::Home(_) => reserve(reach.home, grow, reach.quota, p),
        Place::Picked(_) if grow > PLUGIN_QUOTA => Err(too_much(p)),
        Place::Picked(_) => Ok(()),
    }
}

/// One operation on `place`, which the plugin named `p`.
pub(super) fn op(
    reach: &Reach,
    place: &Place,
    p: &str,
    op: &str,
    arg: &Value,
) -> Result<Value, String> {
    let recursive = arg["recursive"].as_bool() == Some(true);
    match op {
        "mkdir" => mkdir(reach, place, p, recursive),
        "remove" => remove(reach, place, p, recursive).map(|()| Value::Null),
        "rename" | "copy" => {
            let to_raw = arg["to"].as_str().unwrap_or_default();
            let to = reach.place(to_raw)?;
            if op == "copy" {
                copy(reach, place, p, &to)
            } else {
                rename(reach, place, p, &to)
            }
            .map(|()| Value::Null)
        }
        "truncate" => {
            truncate(reach, place, p, arg["size"].as_u64().unwrap_or(0)).map(|()| Value::Null)
        }
        "utimes" => utimes(
            place.path(),
            arg["atime"].as_f64().unwrap_or(0.0),
            arg["mtime"].as_f64().unwrap_or(0.0),
        )
        .map(|()| Value::Null)
        .map_err(|e| io_err(e, "utime", p)),
        "chmod" => {
            let path = place.path();
            std::fs::metadata(path).map_err(|e| io_err(e, "chmod", p))?;
            if matches!(place, Place::Picked(_)) && !is_made(&reach.owner, path) {
                return Err(not_its_own("chmod", p));
            }
            set_mode(path, arg["mode"].as_u64().unwrap_or(0) as u32)
                .map(|()| Value::Null)
                .map_err(|e| io_err(e, "chmod", p))
        }
        other => Err(format!("EINVAL: unsupported fs operation {other}")),
    }
}

/// Answers the first folder it made, when it was asked to make those above
/// too.
fn mkdir(reach: &Reach, place: &Place, p: &str, recursive: bool) -> Result<Value, String> {
    let path = place.path();
    let new: Vec<&Path> = path.ancestors().take_while(|a| !there(a)).collect();
    if recursive {
        std::fs::create_dir_all(path)
    } else {
        std::fs::create_dir(path)
    }
    .map_err(|e| io_err(e, "mkdir", p))?;
    if matches!(place, Place::Picked(_)) {
        for dir in &new {
            mark(&reach.owner, dir);
        }
    }
    Ok(match new.last() {
        Some(first) if recursive => json!(first.to_string_lossy()),
        _ => Value::Null,
    })
}

fn remove(reach: &Reach, place: &Place, p: &str, recursive: bool) -> Result<(), String> {
    let path = place.path();
    let folder = path.is_dir();
    match place {
        Place::Home(_) if reach.is_home(path) => {
            return Err(format!("EPERM: operation not permitted, rm '{p}'"));
        }
        Place::Picked(_) if there(path) => {
            if !is_made(&reach.owner, path) {
                return Err(not_its_own("rm", p));
            }
            // What somebody else put in a folder it made stays as well.
            if folder && recursive && all_in(path).iter().any(|f| !is_made(&reach.owner, f)) {
                return Err(format!("ENOTEMPTY: directory not empty, rm '{p}'"));
            }
        }
        _ => {}
    }
    let gone = match (folder, recursive) {
        (true, true) => std::fs::remove_dir_all(path),
        (true, false) => std::fs::remove_dir(path),
        (false, _) => std::fs::remove_file(path),
    };
    match place {
        Place::Home(_) => forget_usage(reach.home),
        Place::Picked(_) if gone.is_ok() => unmark(&reach.owner, path),
        Place::Picked(_) => {}
    }
    gone.map_err(|e| io_err(e, "rm", p))
}

fn size_of(path: &Path) -> u64 {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    if path.is_dir() {
        all_in(path)
            .iter()
            .filter(|p| p.is_file())
            .map(|p| len(p))
            .sum()
    } else {
        len(path)
    }
}

fn rename(reach: &Reach, from: &Place, p: &str, to: &Place) -> Result<(), String> {
    let (a, b) = (from.path(), to.path());
    // What the plugin made of what moves, by its place in it.
    let own: Vec<PathBuf> = match from {
        Place::Home(_) if reach.is_home(a) => {
            return Err(format!("EPERM: operation not permitted, rename '{p}'"));
        }
        Place::Home(_) if matches!(to, Place::Picked(_)) => all_in(a),
        Place::Home(_) => Vec::new(),
        Place::Picked(_) => {
            if there(a) && !is_made(&reach.owner, a) {
                return Err(not_its_own("rename", p));
            }
            let own = all_in(a);
            if own.iter().any(|f| !is_made(&reach.owner, f)) {
                return Err(not_its_own("rename", p));
            }
            own
        }
    };
    if matches!(to, Place::Picked(_)) && there(b) && !is_made(&reach.owner, b) {
        return Err(not_its_own("rename", p));
    }
    if let (Place::Picked(_), Place::Home(_)) = (from, to) {
        reserve(reach.home, size_of(a), reach.quota, p)?;
    }
    let new = !there(b);
    let moved = std::fs::rename(a, b);
    forget_usage(reach.home);
    moved.map_err(|e| io_err(e, "rename", p))?;
    if matches!(from, Place::Picked(_)) {
        unmark(&reach.owner, a);
    }
    if matches!(to, Place::Picked(_)) {
        if new {
            mark(&reach.owner, b);
        }
        for f in own {
            if let Ok(inner) = f.strip_prefix(a) {
                mark(&reach.owner, &b.join(inner));
            }
        }
    }
    Ok(())
}

fn copy(reach: &Reach, from: &Place, p: &str, to: &Place) -> Result<(), String> {
    let (a, b) = (from.path(), to.path());
    let size = std::fs::metadata(a)
        .map_err(|e| io_err(e, "copyfile", p))?
        .len();
    let old = std::fs::metadata(b).ok().map(|m| m.len());
    // A file copied onto itself stays as it is.
    if old.is_some() && std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok() {
        return Ok(());
    }
    room(reach, to, size.saturating_sub(old.unwrap_or(0)), p)?;
    making(reach, to, |b| {
        std::fs::copy(a, b)
            .map(|_| ())
            .map_err(|e| io_err(e, "copyfile", p))
    })
}

fn truncate(reach: &Reach, place: &Place, p: &str, size: u64) -> Result<(), String> {
    let path = place.path();
    if matches!(place, Place::Picked(_)) && there(path) && !is_made(&reach.owner, path) {
        return Err(not_its_own("truncate", p));
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| io_err(e, "open", p))?;
    let old = file.metadata().map(|m| m.len()).unwrap_or(0);
    room(reach, place, size.saturating_sub(old), p)?;
    file.set_len(size).map_err(|e| io_err(e, "ftruncate", p))?;
    if size < old && matches!(place, Place::Home(_)) {
        forget_usage(reach.home);
    }
    Ok(())
}

/// Writes `data` into the file at `place`, from byte `offset` on.
pub(super) fn write_at(
    reach: &Reach,
    place: &Place,
    p: &str,
    offset: u64,
    data: &[u8],
) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(place.path())
        .map_err(|e| io_err(e, "open", p))?;
    let old = file.metadata().map(|m| m.len()).unwrap_or(0);
    let end = offset.saturating_add(data.len() as u64);
    room(reach, place, end.saturating_sub(old), p)?;
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.write_all(data))
        .map_err(|e| io_err(e, "write", p))
}

/// Milliseconds since 1970 as the file system's time.
fn time_of(ms: f64) -> std::time::SystemTime {
    let since = std::time::Duration::try_from_secs_f64(ms.abs() / 1000.0).unwrap_or_default();
    let at = if ms < 0.0 {
        std::time::UNIX_EPOCH.checked_sub(since)
    } else {
        std::time::UNIX_EPOCH.checked_add(since)
    };
    at.unwrap_or(std::time::UNIX_EPOCH)
}

fn utimes(path: &Path, accessed: f64, modified: f64) -> std::io::Result<()> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        // Its attributes only, and folders too.
        how.access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    how.open(path)?.set_times(
        std::fs::FileTimes::new()
            .set_accessed(time_of(accessed))
            .set_modified(time_of(modified)),
    )
}

/// Who may read, write and run the file. Windows has no such modes (Node
/// makes a file read-only there, which would only be in the way).
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o777))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::fsops::{bytes_op, fs_op_for, grant};
    use super::*;

    struct Place3 {
        base: PathBuf,
        home: PathBuf,
        chosen: PathBuf,
        runtime: RuntimeId,
    }

    impl Place3 {
        /// A plugin with a data folder and a folder the user picked for it,
        /// which holds a song of the user's.
        fn new(name: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("luna-fsfiles-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let (home, chosen) = (base.join("home"), base.join("chosen"));
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&chosen).unwrap();
            std::fs::write(chosen.join("mine.flac"), b"the user's").unwrap();
            let runtime = RuntimeId::unique();
            grant(runtime, "mover", &chosen, true);
            Self {
                base,
                home,
                chosen,
                runtime,
            }
        }

        fn at(&self, name: &str) -> String {
            self.chosen.join(name).to_string_lossy().into_owned()
        }

        fn op(&self, arg: Value) -> Result<Value, String> {
            fs_op_for(self.runtime, "mover", &self.home, &arg)
        }

        fn write(&self, p: &str, data: &[u8]) -> Result<(), String> {
            self.bytes(json!({ "op": "write", "path": p }), data)
        }

        fn bytes(&self, arg: Value, data: &[u8]) -> Result<(), String> {
            bytes_op(self.runtime, "mover", &self.home, &arg, Some(data.to_vec())).map(|_| ())
        }
    }

    impl Drop for Place3 {
        fn drop(&mut self) {
            super::super::fsops::forget_plugin(self.runtime, "mover", &self.home);
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    /// The way downloaders write: into a temporary file, then renamed to its
    /// name, in the plugin's folder or in the one the user picked; and the
    /// temporary file taken away when something went wrong.
    #[test]
    fn a_download_moves_to_where_the_user_picked() {
        let t = Place3::new("moves");
        t.write("song.part", b"0123").unwrap();
        t.op(json!({ "op": "rename", "path": "song.part", "to": t.at("a.flac") }))
            .unwrap();
        assert_eq!(std::fs::read(t.at("a.flac")).unwrap(), b"0123");
        assert!(!t.home.join("song.part").exists());
        t.write(&t.at("b.part"), b"45").unwrap();
        t.op(json!({ "op": "rename", "path": t.at("b.part"), "to": t.at("b.flac") }))
            .unwrap();
        t.op(json!({ "op": "copy", "path": t.at("b.flac"), "to": t.at("c.flac") }))
            .unwrap();
        t.op(json!({ "op": "copy", "path": t.at("mine.flac"), "to": "copy.flac" }))
            .unwrap();
        for own in ["a.flac", "b.flac", "c.flac"] {
            t.op(json!({ "op": "remove", "path": t.at(own) })).unwrap();
        }
        let left: Vec<_> = all_in(&t.chosen);
        assert_eq!(left, [t.chosen.join("mine.flac")]);
    }

    /// What the plugin did not make in the picked folder it cannot take
    /// away, by whatever way.
    #[test]
    fn the_users_own_files_stay() {
        let t = Place3::new("stay");
        let mine = t.at("mine.flac");
        for arg in [
            json!({ "op": "remove", "path": mine }),
            json!({ "op": "rename", "path": mine, "to": t.at("x.flac") }),
            json!({ "op": "rename", "path": mine, "to": "x.flac" }),
            json!({ "op": "chmod", "path": mine, "mode": 0 }),
            json!({ "op": "remove", "path": t.chosen.to_string_lossy(), "recursive": true }),
        ] {
            let refused = t.op(arg.clone()).unwrap_err();
            assert!(refused.starts_with("EACCES"), "{arg}: {refused}");
        }
        // A folder it made, in which the user then put a file.
        t.op(json!({ "op": "mkdir", "path": t.at("new/deep"), "recursive": true }))
            .unwrap();
        std::fs::write(t.at("new/deep/theirs.txt"), b"x").unwrap();
        let refused = t
            .op(json!({ "op": "remove", "path": t.at("new"), "recursive": true }))
            .unwrap_err();
        assert!(refused.starts_with("ENOTEMPTY"), "{refused}");
        std::fs::remove_file(t.at("new/deep/theirs.txt")).unwrap();
        t.op(json!({ "op": "remove", "path": t.at("new"), "recursive": true }))
            .unwrap();
        assert!(!t.chosen.join("new").exists());
        assert_eq!(std::fs::read(&mine).unwrap(), b"the user's");
        // Another plugin's folder and the whole data folder.
        let refused = t
            .op(json!({ "op": "rename", "path": "a", "to": "../elsewhere" }))
            .unwrap_err();
        assert!(refused.starts_with("EACCES"), "{refused}");
        assert!(t.op(json!({ "op": "remove", "path": "." })).is_err());
        assert!(
            t.op(json!({ "op": "rename", "path": ".", "to": t.at("h") }))
                .is_err()
        );
    }

    /// A name that differs from the user's file only as this system reads
    /// names (a trailing space here) is another file: making it does not
    /// hand the plugin the user's one.
    #[test]
    fn a_name_beside_the_users_file_is_not_that_file() {
        let t = Place3::new("beside");
        // Canonical, so that Windows too takes the names as written.
        let chosen = std::fs::canonicalize(&t.chosen).unwrap();
        grant(t.runtime, "mover", &chosen, true);
        let mine = chosen.join("mine.flac").to_string_lossy().into_owned();
        t.write(&format!("{mine} "), b"its own").unwrap();
        let refused = t.op(json!({ "op": "remove", "path": mine }));
        assert!(
            refused.as_ref().is_err_and(|e| e.starts_with("EACCES")),
            "{refused:?}"
        );
        assert_eq!(std::fs::read(&mine).unwrap(), b"the user's");
    }

    /// Only the first folder made is told, as Node does.
    #[test]
    fn mkdir_tells_the_first_folder_it_made() {
        let t = Place3::new("mkdir");
        let made = |p: &str| {
            t.op(json!({ "op": "mkdir", "path": p, "recursive": true }))
                .unwrap()
        };
        assert_eq!(made("a/b/c"), json!(t.home.join("a").to_string_lossy()));
        assert_eq!(made("a/b/c"), Value::Null);
        assert_eq!(
            made(&t.at("x/y")),
            json!(t.chosen.join("x").to_string_lossy())
        );
        let again = t.op(json!({ "op": "mkdir", "path": "a" })).unwrap_err();
        assert!(again.starts_with("EEXIST"), "{again}");
    }

    #[test]
    fn files_change_in_place() {
        let t = Place3::new("inplace");
        t.write("f", b"0123456789").unwrap();
        t.bytes(json!({ "op": "writeAt", "path": "f", "offset": 3 }), b"abc")
            .unwrap();
        t.bytes(json!({ "op": "writeAt", "path": "f", "offset": 12 }), b"z")
            .unwrap();
        let now = std::fs::read(t.home.join("f")).unwrap();
        assert_eq!(now, b"012abc6789\0\0z");
        t.op(json!({ "op": "truncate", "path": "f", "size": 4 }))
            .unwrap();
        assert_eq!(std::fs::read(t.home.join("f")).unwrap(), b"012a");
        t.op(json!({ "op": "utimes", "path": "f", "atime": 1_000_000.0, "mtime": 1_700_000_000_500.0 }))
            .unwrap();
        let stat = t.op(json!({ "op": "stat", "path": "f" })).unwrap();
        assert_eq!(stat["mtimeMs"], json!(1_700_000_000_500.0));
        assert_eq!(stat["atimeMs"], json!(1_000_000.0));
        // macOS moves it back along with an earlier `mtime`, and a file system
        // that keeps none gives the `mtime`.
        assert!(stat["birthtimeMs"].as_f64().unwrap() >= 1_700_000_000_500.0);
        let gone = t
            .bytes(
                json!({ "op": "writeAt", "path": "none", "offset": 0 }),
                b"x",
            )
            .unwrap_err();
        assert!(gone.starts_with("ENOENT"), "{gone}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            t.op(json!({ "op": "chmod", "path": "f", "mode": 0o755 }))
                .unwrap();
            let mode = std::fs::metadata(t.home.join("f"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
            assert_eq!(
                t.op(json!({ "op": "stat", "path": "f" })).unwrap()["mode"],
                json!(0o100755)
            );
        }
    }

    /// A length or a write far past a file's end counts against the quota.
    #[test]
    fn growing_a_file_counts() {
        let t = Place3::new("grow");
        t.write("f", b"x").unwrap();
        t.write(&t.at("g"), b"x").unwrap();
        for p in ["f".to_string(), t.at("g")] {
            let far = PLUGIN_QUOTA + 2;
            let longer = t.op(json!({ "op": "truncate", "path": p, "size": far }));
            assert!(longer.unwrap_err().starts_with("ENOSPC"));
            let wrote = t.bytes(json!({ "op": "writeAt", "path": p, "offset": far }), b"x");
            assert!(wrote.unwrap_err().starts_with("ENOSPC"));
        }
        assert_eq!(std::fs::metadata(t.home.join("f")).unwrap().len(), 1);
    }

    #[test]
    fn rename_and_truncate_protect_users_files_in_picked_folder() {
        let t = Place3::new("protect");
        let mine = t.at("mine.flac");
        // Plugin-created directory containing a user-added file cannot be renamed out or around.
        t.op(json!({ "op": "mkdir", "path": t.at("plug_dir/sub"), "recursive": true }))
            .unwrap();
        std::fs::write(t.at("plug_dir/sub/user.txt"), b"keep me").unwrap();
        for to in ["stolen".to_string(), t.at("moved_dir")] {
            let err = t
                .op(json!({ "op": "rename", "path": t.at("plug_dir"), "to": to }))
                .unwrap_err();
            assert!(err.starts_with("EACCES"), "rename dir -> {to}: {err}");
        }
        assert_eq!(
            std::fs::read(t.at("plug_dir/sub/user.txt")).unwrap(),
            b"keep me"
        );
        // Plugin-created file cannot overwrite an existing user file via rename.
        t.write(&t.at("own.txt"), b"overwrite").unwrap();
        let err = t
            .op(json!({ "op": "rename", "path": t.at("own.txt"), "to": mine }))
            .unwrap_err();
        assert!(err.starts_with("EACCES"), "rename onto user file: {err}");
        assert_eq!(std::fs::read(&mine).unwrap(), b"the user's");
        // Plugin cannot truncate an existing user file in a picked folder.
        let err = t
            .op(json!({ "op": "truncate", "path": mine, "size": 0 }))
            .unwrap_err();
        assert!(err.starts_with("EACCES"), "truncate user file: {err}");
        assert_eq!(std::fs::read(&mine).unwrap(), b"the user's");
        // Truncating its own file in the picked folder still works.
        t.op(json!({ "op": "truncate", "path": t.at("own.txt"), "size": 4 }))
            .unwrap();
        assert_eq!(std::fs::read(t.at("own.txt")).unwrap(), b"over");
    }
}
