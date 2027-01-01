//! Persistence: JSON files under the Luna data directory, written
//! atomically (temporary file + rename).
//!
//! Layout:
//! - `plugins.json`: installed plugins (records without code)
//! - `stores.json`: plugin store URLs
//! - `code/<plugin>.mjs`: each plugin's code
//! - `settings/<plugin>.json`: a plugin's `ReactiveStore.getPluginStorage`
//! - `storage/<store>.json`: other `ReactiveStore.getStore(name)` stores
//! - `data/<plugin>/`: the only directory a plugin's `fs` can reach
//!
//! Removing a plugin deletes all of it: the code, its data folder, and
//! what it kept in the stores, which [`StoredClaims`] remembers per plugin.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A file-system-safe, collision-free name for a plugin or store.
pub fn safe_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    s = s.trim_matches(|c| c == '.' || c == '_').to_string();
    if s.is_empty() {
        s = "plugin".into();
    }
    s.truncate(48);
    let digest = Sha256::digest(name.as_bytes());
    format!(
        "{s}-{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

/// Write `bytes` to `path` so readers see the old or the new file, never a
/// torn one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Write `bytes` atomically using a fresh non-colliding temp file so an
/// existing sibling `.tmp` file in a user-picked folder is never clobbered.
pub fn write_atomic_unique(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let pid = std::process::id();
    let mut tmp = PathBuf::new();
    let mut file = None;
    for _ in 0..64 {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        tmp = dir.join(format!(".{stem}.{pid}.{n}.tmp"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => {
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let mut f = file.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate unique temp file",
        )
    })?;
    let write_res = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    let res = write_res.and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

pub fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_json(path: &Path, v: &Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?;
    write_atomic(path, &bytes)
}

/// How long a store's next change waits after it was written, so a plugin
/// changing its settings every frame costs two writes a second, not sixty.
pub const COALESCE: Duration = Duration::from_millis(500);

/// The most one store (a plugin's settings, or a named store) may hold, as
/// JSON: browsers give a site's `localStorage` 5 MB.
pub const MAX_STORE_BYTES: usize = 16 << 20;

/// The key/value stores plugins persist through `ReactiveStore`.
///
/// Reads come from memory. A change is written by a writer thread: at once
/// when the store was not written in the last [`COALESCE`], otherwise
/// together with the changes after it when that time is up
/// ([`Storage::flush_due`]); [`Storage::flush`] (sync, export, shutdown)
/// writes everything now and waits for the disk.
pub struct Storage {
    root: PathBuf,
    cache: HashMap<PathBuf, BTreeMap<String, Value>>,
    /// Bytes each cached store holds as JSON (keys and values).
    sizes: HashMap<PathBuf, usize>,
    /// Per-key JSON byte sizes so updates/deletes avoid re-serializing old entries.
    key_sizes: HashMap<PathBuf, HashMap<String, usize>>,
    /// Stores changed since they were last handed to the writer.
    pending: BTreeSet<PathBuf>,
    written: HashMap<PathBuf, Instant>,
    writer: Option<Writer>,
    /// The time changes are stamped with, set by tests that drive the
    /// interval themselves.
    #[cfg(test)]
    clock: Option<Instant>,
}

pub const PLUGIN_STORAGE: &str = "@luna/pluginStorage";

/// The store holding the shared `localStorage`: one object under `data`.
pub const LOCAL_STORAGE: &str = "@luna/localStorage";
const LOCAL_KEY: &str = "data";

/// The most of each kind one plugin may have remembered (a record is saved
/// whole every time it changes).
const MAX_CLAIMS: usize = 512;

/// What one plugin keeps in Luna's stores, remembered so that removing the
/// plugin deletes it: a plugin chooses its own storage names (3d-cover
/// keeps its settings under `3DCover`, not under its package name), so the
/// name alone cannot say what is its.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredClaims {
    /// Keys of its `getPluginStorage` settings.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub settings: BTreeSet<String>,
    /// Stores it opened by name (`getStore`, IndexedDB-style `idbStore`),
    /// whole.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub stores: BTreeSet<String>,
    /// Items it set in the shared `localStorage`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub local: BTreeSet<String>,
}

impl StoredClaims {
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.stores.is_empty() && self.local.is_empty()
    }

    /// The plugin used `key` of `store`. Luna's own stores (`@luna/...`)
    /// belong to no plugin. True when this was new.
    pub fn claim(&mut self, store: &str, key: &str) -> bool {
        let (set, name) = if store == PLUGIN_STORAGE {
            (&mut self.settings, key)
        } else if store.starts_with("@luna/") {
            return false;
        } else {
            (&mut self.stores, store)
        };
        set.len() < MAX_CLAIMS && set.insert(name.to_string())
    }

    /// The plugin set these items of `localStorage`.
    pub fn claim_local(&mut self, items: impl IntoIterator<Item = String>) -> bool {
        let mut new = false;
        for item in items {
            if self.local.len() < MAX_CLAIMS {
                new |= self.local.insert(item);
            }
        }
        new
    }

    /// Everything of `self` that `others` do not also use.
    pub fn alone(&self, others: &[&StoredClaims]) -> Self {
        let only = |mine: &BTreeSet<String>, theirs: fn(&StoredClaims) -> &BTreeSet<String>| {
            mine.iter()
                .filter(|k| !others.iter().any(|o| theirs(o).contains(*k)))
                .cloned()
                .collect()
        };
        Self {
            settings: only(&self.settings, |c| &c.settings),
            stores: only(&self.stores, |c| &c.stores),
            local: only(&self.local, |c| &c.local),
        }
    }

    pub fn merge(&mut self, other: &StoredClaims) {
        self.settings.extend(other.settings.iter().cloned());
        self.stores.extend(other.stores.iter().cloned());
        self.local.extend(other.local.iter().cloned());
    }
}

enum Job {
    Write(PathBuf, BTreeMap<String, Value>),
    Remove(PathBuf),
    Done(mpsc::Sender<()>),
}

fn write_map_atomic(path: &Path, map: BTreeMap<String, Value>) {
    let snapshot = Value::Object(map.into_iter().collect());
    match serde_json::to_vec_pretty(&snapshot) {
        Ok(bytes) => {
            if let Err(e) = write_atomic(path, &bytes) {
                log::warn!(target: "luna", "could not save {}: {e}", path.display());
            }
        }
        Err(e) => {
            log::warn!(target: "luna", "could not save {}: {e}", path.display());
        }
    }
}

struct Writer {
    tx: mpsc::Sender<Job>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    fn start() -> Option<Writer> {
        let (tx, rx) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("luna-storage".into())
            .spawn(move || {
                for job in rx {
                    match job {
                        Job::Write(path, map) => write_map_atomic(&path, map),
                        Job::Remove(path) => match std::fs::remove_file(&path) {
                            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                                log::warn!(target: "luna", "could not remove {}: {e}", path.display());
                            }
                            _ => {}
                        },
                        Job::Done(reply) => {
                            let _ = reply.send(());
                        }
                    }
                }
            })
            .ok()?;
        Some(Writer {
            tx,
            thread: Some(thread),
        })
    }
}

fn entry_bytes(key: &str, value: &Value) -> usize {
    key.len() + serde_json::to_vec(value).map_or(0, |b| b.len()) + 8
}

/// Exact byte length of `s` when serialized as a JSON string (including quotes),
/// with zero heap allocation.
fn json_str_len(s: &str) -> usize {
    let mut len = 2 + s.len();
    for b in s.bytes() {
        match b {
            b'"' | b'\\' | 0x08 | 0x09 | 0x0a | 0x0c | 0x0d => len += 1,
            0x00..=0x1f => len += 5,
            _ => {}
        }
    }
    len
}

fn local_kv_bytes(key: &str, value: &Value) -> usize {
    let val_len = match value {
        Value::String(s) => json_str_len(s),
        _ => serde_json::to_vec(value).map_or(0, |b| b.len()),
    };
    json_str_len(key) + val_len + 2
}

impl Storage {
    pub fn new(root: PathBuf) -> Self {
        Storage {
            root,
            cache: HashMap::new(),
            sizes: HashMap::new(),
            key_sizes: HashMap::new(),
            pending: BTreeSet::new(),
            written: HashMap::new(),
            writer: None,
            #[cfg(test)]
            clock: None,
        }
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(t) = self.clock {
            return t;
        }
        Instant::now()
    }

    /// Where a store key lives. Plugin storage gets one file per plugin.
    fn file(&self, store: &str, key: &str) -> (PathBuf, String) {
        if store == PLUGIN_STORAGE {
            (
                self.root
                    .join("settings")
                    .join(format!("{}.json", safe_name(key))),
                key.to_string(),
            )
        } else {
            (
                self.root
                    .join("storage")
                    .join(format!("{}.json", safe_name(store))),
                key.to_string(),
            )
        }
    }

    fn load(&mut self, file: &Path) -> &mut BTreeMap<String, Value> {
        if !self.cache.contains_key(file) {
            let map: BTreeMap<String, Value> = match read_json(file) {
                Some(Value::Object(m)) => m.into_iter().collect(),
                _ => BTreeMap::new(),
            };
            let mut per_key = HashMap::with_capacity(map.len());
            let mut size = 0usize;
            for (k, v) in &map {
                let bytes = entry_bytes(k, v);
                size += bytes;
                per_key.insert(k.clone(), bytes);
            }
            self.sizes.insert(file.to_path_buf(), size);
            self.key_sizes.insert(file.to_path_buf(), per_key);
            self.cache.insert(file.to_path_buf(), map);
        }
        self.cache.entry(file.to_path_buf()).or_default()
    }

    pub fn get(&mut self, store: &str, key: &str) -> Option<Value> {
        let (file, key) = self.file(store, key);
        self.load(&file).get(&key).cloned()
    }

    pub fn set(&mut self, store: &str, key: &str, value: Value) -> std::io::Result<()> {
        let (file, key) = self.file(store, key);
        self.load(&file);
        if self
            .cache
            .get(&file)
            .and_then(|m| m.get(&key))
            .is_some_and(|v| *v == value)
        {
            return Ok(());
        }
        let old = self
            .key_sizes
            .get(&file)
            .and_then(|m| m.get(&key))
            .copied()
            .unwrap_or(0);
        let new = entry_bytes(&key, &value);
        let size = self.sizes.get(&file).copied().unwrap_or(0);
        let after = size.saturating_sub(old) + new;
        if new > old && after > MAX_STORE_BYTES {
            return Err(std::io::Error::other(format!(
                "QuotaExceededError: a store may hold {} MB",
                MAX_STORE_BYTES >> 20
            )));
        }
        self.cache
            .entry(file.clone())
            .or_default()
            .insert(key.clone(), value);
        self.key_sizes
            .entry(file.clone())
            .or_default()
            .insert(key, new);
        self.sizes.insert(file.clone(), after);
        self.changed(file);
        Ok(())
    }

    pub fn delete(&mut self, store: &str, key: &str) -> std::io::Result<()> {
        let (file, key) = self.file(store, key);
        self.load(&file);
        let Some(_) = self.cache.get_mut(&file).and_then(|m| m.remove(&key)) else {
            return Ok(());
        };
        let old_bytes = self
            .key_sizes
            .get_mut(&file)
            .and_then(|m| m.remove(&key))
            .unwrap_or(0);
        let size = self.sizes.get(&file).copied().unwrap_or(0);
        self.sizes
            .insert(file.clone(), size.saturating_sub(old_bytes));
        self.changed(file);
        Ok(())
    }

    /// Snapshot of all `localStorage` entries, called once lazily by JS to
    /// warm its in-memory mirror.
    pub fn local_all(&mut self) -> Value {
        let (file, data_key) = self.file(LOCAL_STORAGE, LOCAL_KEY);
        match self.load(&file).get(&data_key) {
            Some(Value::Object(m)) => Value::Object(m.clone()),
            _ => Value::Object(serde_json::Map::new()),
        }
    }

    /// Set a single `localStorage` item in O(1) without cloning or
    /// re-serializing the rest of the shared store.
    pub fn local_set(&mut self, key: &str, value: String) -> std::io::Result<()> {
        let (file, data_key) = self.file(LOCAL_STORAGE, LOCAL_KEY);
        self.load(&file);
        let (old_kv, had_data_obj) = match self.cache.get(&file).and_then(|m| m.get(&data_key)) {
            Some(Value::Object(items)) => {
                if items.get(key).and_then(Value::as_str) == Some(value.as_str()) {
                    return Ok(());
                }
                let old = items.get(key).map_or(0, |v| local_kv_bytes(key, v));
                (old, true)
            }
            _ => (0, false),
        };
        let new_kv = json_str_len(key) + json_str_len(&value) + 2;
        let base_overhead = if had_data_obj { 0 } else { data_key.len() + 10 };
        let old_data_size = if had_data_obj {
            0
        } else {
            self.key_sizes
                .get(&file)
                .and_then(|m| m.get(&data_key))
                .copied()
                .unwrap_or(0)
        };
        let size = self.sizes.get(&file).copied().unwrap_or(0);
        let delta_add = base_overhead + new_kv;
        let delta_sub = old_kv + old_data_size;
        let after = size.saturating_sub(delta_sub) + delta_add;
        if delta_add > delta_sub && after > MAX_STORE_BYTES {
            return Err(std::io::Error::other(format!(
                "QuotaExceededError: a store may hold {} MB",
                MAX_STORE_BYTES >> 20
            )));
        }
        let map = self.cache.entry(file.clone()).or_default();
        let entry = map
            .entry(data_key.clone())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(serde_json::Map::new());
        }
        if let Value::Object(items) = entry {
            items.insert(key.to_string(), Value::String(value));
        }
        self.sizes.insert(file.clone(), after);
        let ks = self.key_sizes.entry(file.clone()).or_default();
        if had_data_obj {
            let cur = ks.get(&data_key).copied().unwrap_or(0);
            ks.insert(data_key, cur.saturating_sub(old_kv) + new_kv);
        } else {
            ks.insert(data_key, base_overhead + new_kv);
        }
        self.changed(file);
        Ok(())
    }

    /// Delete a single `localStorage` item in O(1), removing the backing file
    /// once the last key is gone.
    pub fn local_delete(&mut self, key: &str) -> std::io::Result<()> {
        let (file, data_key) = self.file(LOCAL_STORAGE, LOCAL_KEY);
        self.load(&file);
        let (removed_bytes, now_empty) = {
            let Some(Value::Object(items)) =
                self.cache.get_mut(&file).and_then(|m| m.get_mut(&data_key))
            else {
                return Ok(());
            };
            let Some(old) = items.remove(key) else {
                return Ok(());
            };
            (local_kv_bytes(key, &old), items.is_empty())
        };
        if now_empty {
            return self.delete(LOCAL_STORAGE, LOCAL_KEY);
        }
        let size = self.sizes.get(&file).copied().unwrap_or(0);
        self.sizes
            .insert(file.clone(), size.saturating_sub(removed_bytes));
        if let Some(ks) = self.key_sizes.get_mut(&file)
            && let Some(cur) = ks.get_mut(&data_key)
        {
            *cur = cur.saturating_sub(removed_bytes);
        }
        self.changed(file);
        Ok(())
    }

    /// Clear every `localStorage` entry and remove the empty backing file.
    pub fn local_clear(&mut self) -> std::io::Result<()> {
        self.delete(LOCAL_STORAGE, LOCAL_KEY)
    }

    /// A store changed: hand it to the writer now, or when its interval
    /// since the last write is up.
    fn changed(&mut self, file: PathBuf) {
        let now = self.now();
        let recent = self
            .written
            .get(&file)
            .is_some_and(|t| now.duration_since(*t) < COALESCE);
        if recent || self.pending.contains(&file) {
            self.pending.insert(file);
        } else {
            self.write(&file, now);
        }
    }

    fn write(&mut self, file: &Path, now: Instant) {
        self.pending.remove(file);
        self.written.insert(file.to_path_buf(), now);
        let Some(map) = self.cache.get(file) else {
            return;
        };
        // A store with nothing left in it is no file (it reads the same).
        // Pretty-printing happens on the background writer thread so large
        // stores never stall the Luna runtime loop.
        let job = if map.is_empty() {
            Job::Remove(file.to_path_buf())
        } else {
            Job::Write(file.to_path_buf(), map.clone())
        };
        if self.writer.is_none() {
            self.writer = Writer::start();
        }
        let job = match &self.writer {
            Some(w) => match w.tx.send(job) {
                Ok(()) => return,
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        // No writer thread: write here.
        match job {
            Job::Write(path, map) => write_map_atomic(&path, map),
            Job::Remove(path) => {
                let _ = std::fs::remove_file(path);
            }
            Job::Done(_) => {}
        }
    }

    /// Write the stores whose interval is up; returns how long until the
    /// next one is, if any is waiting.
    pub fn flush_due(&mut self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        let pending: Vec<PathBuf> = self.pending.iter().cloned().collect();
        for file in pending {
            let due = self.written.get(&file).map_or(now, |t| *t + COALESCE);
            if due <= now {
                self.write(&file, now);
            } else {
                let left = due - now;
                next = Some(next.map_or(left, |n| n.min(left)));
            }
        }
        next
    }

    /// Write every change now and wait (up to a few seconds) until it is
    /// on disk.
    pub fn flush(&mut self) {
        let now = self.now();
        let pending: Vec<PathBuf> = self.pending.iter().cloned().collect();
        for file in pending {
            self.write(&file, now);
        }
        if let Some(w) = &self.writer {
            let (tx, rx) = mpsc::channel();
            if w.tx.send(Job::Done(tx)).is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(10));
            }
        }
    }

    pub fn keys(&mut self, store: &str) -> Vec<String> {
        if store == PLUGIN_STORAGE {
            let dir = self.root.join("settings");
            let mut files: BTreeSet<PathBuf> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect();
            // Settings not written yet are in memory only.
            files.extend(
                self.cache
                    .keys()
                    .filter(|p| p.parent() == Some(dir.as_path()))
                    .cloned(),
            );
            let mut out = Vec::new();
            for path in files {
                out.extend(self.load(&path).keys().cloned());
            }
            out.sort();
            out.dedup();
            return out;
        }
        let (file, _) = self.file(store, "");
        self.load(&file).keys().cloned().collect()
    }

    /// Delete what a removed plugin kept in the stores (`doomed`: its
    /// claims that no other plugin shares): its settings, the named stores
    /// it opened, and the `localStorage` items it set.
    pub fn purge(&mut self, doomed: &StoredClaims) {
        for key in &doomed.settings {
            let _ = self.delete(PLUGIN_STORAGE, key);
        }
        for store in &doomed.stores {
            for key in self.keys(store) {
                let _ = self.delete(store, &key);
            }
        }
        for key in &doomed.local {
            let _ = self.local_delete(key);
        }
    }

    /// The plugin's sandbox directory for `fs`.
    pub fn data_dir(&self, plugin: &str) -> PathBuf {
        self.root.join("data").join(safe_name(plugin))
    }

    /// Where large fetched bodies wait for their plugin to read them
    /// ([`super::downloads`]).
    pub fn spool_dir(&self) -> PathBuf {
        self.root.join("spool")
    }

    /// A dev plugin's source map, beside its code.
    pub fn map_path(&self, plugin: &str) -> PathBuf {
        self.root
            .join("code")
            .join(format!("{}.mjs.map", safe_name(plugin)))
    }

    pub fn code_path(&self, plugin: &str) -> PathBuf {
        self.root
            .join("code")
            .join(format!("{}.mjs", safe_name(plugin)))
    }
}

impl Drop for Storage {
    /// Everything changed reaches the disk before the runtime goes.
    fn drop(&mut self) {
        self.flush();
        if let Some(Writer { tx, thread }) = self.writer.take() {
            drop(tx);
            if let Some(t) = thread {
                let _ = t.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "tidalfast-storage-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    impl Storage {
        /// Wait until the writer handled everything handed to it so far,
        /// without writing what is still waiting.
        fn settle(&self) {
            if let Some(w) = &self.writer {
                let (tx, rx) = mpsc::channel();
                w.tx.send(Job::Done(tx)).unwrap();
                rx.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        }
    }

    /// L3: a store changed every frame is written at once, then at most
    /// once per interval with the newest value; flush and drop write the
    /// rest. The test sets the time itself: a slow machine taking longer
    /// than the interval over the hundred changes must not change what it
    /// checks.
    #[test]
    fn rapid_changes_are_written_together() {
        let root = dir("coalesce");
        let file = root
            .join("storage")
            .join(format!("{}.json", safe_name("s")));
        let mut s = Storage::new(root.clone());
        let t0 = Instant::now();
        s.clock = Some(t0);
        s.set("s", "k", json!(0)).unwrap();
        for i in 1..=100 {
            // A change a frame, all inside the interval.
            s.clock = Some(t0 + Duration::from_millis(4 * i));
            s.set("s", "k", json!(i)).unwrap();
        }
        s.settle();
        assert_eq!(read_json(&file), Some(json!({ "k": 0 })));
        assert_eq!(s.get("s", "k"), Some(json!(100)));
        let at = t0 + Duration::from_millis(400);
        assert_eq!(s.flush_due(at), Some(COALESCE - Duration::from_millis(400)));
        s.settle();
        assert_eq!(read_json(&file), Some(json!({ "k": 0 })));
        assert_eq!(s.flush_due(t0 + COALESCE), None);
        s.settle();
        assert_eq!(read_json(&file), Some(json!({ "k": 100 })));

        // Written at `t0 + COALESCE`: a change just after waits, and drop
        // writes it.
        s.clock = Some(t0 + COALESCE + Duration::from_millis(1));
        s.set("s", "k", json!("last")).unwrap();
        s.settle();
        assert_eq!(read_json(&file), Some(json!({ "k": 100 })));
        drop(s);
        assert_eq!(read_json(&file), Some(json!({ "k": "last" })));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// L3: a store cannot grow past its cap; shrinking it always works.
    #[test]
    fn a_store_is_capped() {
        let root = dir("cap");
        let mut s = Storage::new(root.clone());
        let big = "x".repeat(MAX_STORE_BYTES / 2);
        s.set("s", "a", json!(big)).unwrap();
        let e = s.set("s", "b", json!(big)).unwrap_err();
        assert!(e.to_string().contains("QuotaExceededError"), "{e}");
        s.set("s", "a", json!("small")).unwrap();
        s.set("s", "b", json!(big)).unwrap();
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Plugin settings not on disk yet are listed; emptied ones are removed.
    #[test]
    fn unsaved_and_emptied_plugin_settings() {
        let root = dir("keys");
        let mut s = Storage::new(root.clone());
        s.set(PLUGIN_STORAGE, "A", json!(1)).unwrap();
        s.set(PLUGIN_STORAGE, "A", json!(2)).unwrap();
        s.set(PLUGIN_STORAGE, "B", json!(1)).unwrap();
        assert_eq!(s.keys(PLUGIN_STORAGE), vec!["A", "B"]);
        s.flush();
        let a = root
            .join("settings")
            .join(format!("{}.json", safe_name("A")));
        assert_eq!(read_json(&a), Some(json!({ "A": 2 })));
        s.delete(PLUGIN_STORAGE, "A").unwrap();
        assert_eq!(s.get(PLUGIN_STORAGE, "A"), None);
        s.flush();
        assert!(!a.exists());
        assert_eq!(s.keys(PLUGIN_STORAGE), vec!["B"]);
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A removed plugin's claims are deleted unless another plugin uses the
    /// same; Luna's own stores belong to nobody; emptied files are removed.
    #[test]
    fn purging_a_plugins_claims_leaves_the_others() {
        let root = dir("purge");
        let mut s = Storage::new(root.clone());
        s.set(PLUGIN_STORAGE, "Mine", json!({ "a": 1 })).unwrap();
        s.set(PLUGIN_STORAGE, "Shared", json!(1)).unwrap();
        s.set(PLUGIN_STORAGE, "Theirs", json!(1)).unwrap();
        s.set("my-db", "k", json!("v")).unwrap();
        s.set("their-db", "k", json!("v")).unwrap();
        s.set(
            LOCAL_STORAGE,
            LOCAL_KEY,
            json!({ "mine": "1", "theirs": "2" }),
        )
        .unwrap();
        s.flush();
        let mut mine = StoredClaims::default();
        assert!(mine.claim(PLUGIN_STORAGE, "Mine"));
        assert!(!mine.claim(PLUGIN_STORAGE, "Mine"), "claimed once");
        mine.claim(PLUGIN_STORAGE, "Shared");
        mine.claim("my-db", "k");
        assert!(!mine.claim("@luna/storage", "themes"), "Luna's own");
        assert!(!mine.claim("@luna/plugins", "x"), "Luna's own");
        mine.claim_local(["mine".to_string()]);
        let mut theirs = StoredClaims::default();
        theirs.claim(PLUGIN_STORAGE, "Shared");
        theirs.claim(PLUGIN_STORAGE, "Theirs");
        theirs.claim("their-db", "k");
        theirs.claim_local(["theirs".to_string()]);
        let doomed = mine.alone(&[&theirs]);
        assert_eq!(doomed.settings, BTreeSet::from(["Mine".to_string()]));
        s.purge(&doomed);
        s.flush();
        let file = |dir: &str, name: &str| root.join(dir).join(format!("{}.json", safe_name(name)));
        assert!(!file("settings", "Mine").exists());
        assert!(file("settings", "Shared").exists());
        assert!(file("settings", "Theirs").exists());
        assert!(
            !file("storage", "my-db").exists(),
            "an emptied store is no file"
        );
        assert!(file("storage", "their-db").exists());
        assert_eq!(
            s.get(LOCAL_STORAGE, LOCAL_KEY),
            Some(json!({ "theirs": "2" }))
        );
        // Taking the last item removes the file.
        s.purge(&theirs.alone(&[]));
        s.flush();
        assert!(!file("storage", LOCAL_STORAGE).exists());
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Per-key `localStorage` mutations preserve the `{"data": {...}}` disk
    /// format, enforce the store size cap, load pre-existing files, and
    /// remove the file when cleared or emptied.
    #[test]
    fn per_key_local_storage_persists_caps_and_clears() {
        let root = dir("local-per-key");
        let path = root
            .join("storage")
            .join(format!("{}.json", safe_name(LOCAL_STORAGE)));

        // Pre-existing file written in the legacy {"data": {...}} format.
        write_json(
            &path,
            &json!({ "data": { "existing": "hello\n\"world\"" } }),
        )
        .unwrap();

        let mut s = Storage::new(root.clone());
        assert_eq!(s.local_all(), json!({ "existing": "hello\n\"world\"" }));
        s.local_set("a", "1".into()).unwrap();
        s.local_set("b", "2".into()).unwrap();
        // Repeating the same value is a no-op.
        s.local_set("a", "1".into()).unwrap();
        s.flush();
        assert_eq!(
            read_json(&path),
            Some(json!({ "data": { "existing": "hello\n\"world\"", "a": "1", "b": "2" } }))
        );

        // Quota enforcement rejects oversized values without clobbering existing keys.
        let huge = "x".repeat(MAX_STORE_BYTES + 1024);
        let err = s.local_set("too-big", huge).unwrap_err();
        assert!(err.to_string().contains("QuotaExceededError"), "{err}");
        assert!(s.local_all().get("too-big").is_none());

        // Single-key delete preserves siblings; clear removes the file.
        s.local_delete("a").unwrap();
        s.flush();
        assert_eq!(
            read_json(&path),
            Some(json!({ "data": { "existing": "hello\n\"world\"", "b": "2" } }))
        );
        s.local_clear().unwrap();
        s.flush();
        assert!(!path.exists());
        assert_eq!(s.local_all(), json!({}));

        // Verify json_str_len matches serde_json byte length on control chars & UTF-8.
        for sample in ["", "plain", "a\"b\\c\n\t\r\u{0000}\u{001f}é🎵"] {
            assert_eq!(
                json_str_len(sample),
                serde_json::to_vec(sample).unwrap().len(),
                "sample={sample:?}"
            );
        }
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
    }
}
