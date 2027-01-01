//! The Luna thread: one QuickJS runtime, the shims, the host operations
//! plugins reach through `__op`, and the plugin manager (install, update,
//! enable/disable, stores).
//!
//! Re-entrancy rule: Rust never holds a borrow of [`Inner`] while calling
//! into JavaScript, because JavaScript calls back into `__op`, which borrows
//! it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rquickjs::context::EvalOptions;
use rquickjs::function::Rest;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{
    ArrayBuffer, CatchResultExt, CaughtError, Context, Ctx, Function, Module, Persistent, Runtime,
};

use super::caller::Caller;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::child::{self, ChildHub};
use super::dom::{DomEvent, DomOverlay, Style, VNode};
use super::fork::{FromChild, Reply as ForkReply, Route as ForkRoute, ToChild};
use super::host::{HostCommand, LunaEvent, LunaHost, NetRequest, NetVerdict, NotifyLevel};
use super::net::{NetHub, Target};
use super::redux::{
    ACCOUNT_WRITE_ASKED, ACCOUNT_WRITE_DENIED, ActionOutcome, EXCLUSIVE_ASKED, EXCLUSIVE_DENIED,
    EXCLUSIVE_UNSUPPORTED, action_outcome, event_action, is_tidal_action, redux_state_parts,
};
use super::settings::{SettingValue, SettingsNode};
use super::storage::{self, LOCAL_STORAGE, PLUGIN_STORAGE, Storage, StoredClaims};
use super::worker::{BlobRegistry, FromWorker, WorkerHub, WorkerPayload};
use super::ws::WsHub;
use super::{
    ContextMenuItem, ContextTarget, LogLevel, LogLine, LunaConfig, LunaSnapshot, Msg, Permission,
    PluginInfo, PluginStatus, StoreInfo, StorePlugin,
};

/// The shims a forked process runs ([`super::fork`]): the browser-ish
/// globals and Node's modules, without the page, React or Luna's own API.
pub(super) fn shims_for_fork() -> impl Iterator<Item = (&'static str, &'static str)> {
    SHIMS.iter().copied().filter(|(file, _)| {
        matches!(
            *file,
            "prelude.js"
                | "intl.js"
                | "encoding.js"
                | "clone.js"
                | "streams.js"
                | "fetch.js"
                | "crypto.js"
                | "timing.js"
        ) || file.starts_with("node")
    })
}

/// The shims a dedicated Web Worker runs ([`super::worker`]): browser worker
/// globals, WebAssembly, OffscreenCanvas/WebCodecs, and transformers/worker glue.
pub(super) fn shims_for_worker() -> impl Iterator<Item = (&'static str, &'static str)> {
    SHIMS.iter().copied().filter(|(file, _)| {
        matches!(
            *file,
            "prelude.js"
                | "intl.js"
                | "encoding.js"
                | "clone.js"
                | "streams.js"
                | "fetch.js"
                | "crypto.js"
                | "timing.js"
                | "wasm.js"
                | "media.js"
                | "xhr.js"
                | "ml.js"
        )
    })
}

const SHIMS: &[(&str, &str)] = &[
    ("prelude.js", include_str!("js/prelude.js")),
    ("intl.js", include_str!("js/intl.js")),
    ("encoding.js", include_str!("js/encoding.js")),
    ("clone.js", include_str!("js/clone.js")),
    ("streams.js", include_str!("js/streams.js")),
    ("fetch.js", include_str!("js/fetch.js")),
    ("crypto.js", include_str!("js/crypto.js")),
    ("timing.js", include_str!("js/timing.js")),
    ("wasm.js", include_str!("js/wasm.js")),
    ("shorthand.js", include_str!("js/shorthand.js")),
    ("collections.js", include_str!("js/collections.js")),
    ("dom.js", include_str!("js/dom.js")),
    ("tidal_cascade.js", include_str!("js/tidal_cascade.js")),
    // TIDAL's own `::before`/`::after` boxes for css.js (`tidal_pseudo`).
    (
        "tidal_pseudo.js",
        concat!(
            "globalThis.__lunaInternal.tidalPseudo = ",
            include_str!("tidal_pseudo.json"),
            ";"
        ),
    ),
    // TIDAL's own custom properties for tokens.js ([`super::tidal_tokens`]).
    (
        "tidal_tokens.js",
        concat!(
            "globalThis.__lunaInternal.tidalTokens = ",
            include_str!("tidal_tokens.json"),
            ";"
        ),
    ),
    ("tokens.js", include_str!("js/tokens.js")),
    ("css.js", include_str!("js/css.js")),
    ("react.js", include_str!("js/react.js")),
    ("reactluna.js", include_str!("js/reactluna.js")),
    ("reactdom.js", include_str!("js/reactdom.js")),
    ("reactsettings.js", include_str!("js/reactsettings.js")),
    ("ui.js", include_str!("js/ui.js")),
    // Node's modules: each from its own file, put together by node.js.
    ("nodeevents.js", include_str!("js/nodeevents.js")),
    ("nodebuffer.js", include_str!("js/nodebuffer.js")),
    ("nodeutil.js", include_str!("js/nodeutil.js")),
    ("nodepath.js", include_str!("js/nodepath.js")),
    ("nodeurl.js", include_str!("js/nodeurl.js")),
    ("nodestream.js", include_str!("js/nodestream.js")),
    ("nodezlib.js", include_str!("js/nodezlib.js")),
    ("nodecrypto.js", include_str!("js/nodecrypto.js")),
    ("nodetimers.js", include_str!("js/nodetimers.js")),
    ("nodefs.js", include_str!("js/nodefs.js")),
    ("nodenet.js", include_str!("js/nodenet.js")),
    ("nodehttp.js", include_str!("js/nodehttp.js")),
    ("node.js", include_str!("js/node.js")),
    ("idb.js", include_str!("js/idb.js")),
    ("core.js", include_str!("js/core.js")),
    ("media.js", include_str!("js/media.js")),
    ("webdom.js", include_str!("js/webdom.js")),
    ("xhr.js", include_str!("js/xhr.js")),
    ("webapi.js", include_str!("js/webapi.js")),
    ("lib.js", include_str!("js/lib.js")),
    ("ml.js", include_str!("js/ml.js")),
    // Last: it reads what the page's globals are.
    ("nodescope.js", include_str!("js/nodescope.js")),
];

/// `@luna/lib`'s `redux.actionTypes`: every action type TIDAL's store
/// knows, one per line (upstream's list; `scripts/luna-api-diff.py` checks
/// it is current).
const ACTION_TYPES: &str = include_str!("action-types.txt");

const LOG_LINES: usize = 300;
const MAX_CODE: usize = 16 * 1024 * 1024;
const MAX_SAVE_BYTES: usize = 64 * 1024 * 1024;

/// Upper bound on Base64-encoded length for `limit` decoded bytes.
const fn max_b64_len(limit: usize) -> usize {
    (limit / 3 + 1) * 4
}

fn decode_b64_capped(
    b64: &str,
    limit: usize,
    too_large_err: &str,
    invalid_prefix: Option<&str>,
) -> Result<Vec<u8>, String> {
    if b64.len() > max_b64_len(limit) {
        return Err(too_large_err.into());
    }
    let decoded = B64.decode(b64).map_err(|e| match invalid_prefix {
        Some(prefix) => format!("{prefix}: {e}"),
        None => e.to_string(),
    })?;
    if decoded.len() > limit {
        return Err(too_large_err.into());
    }
    Ok(decoded)
}

/// Sanitizes a suggested save filename to a safe basename without directory
/// components, parent traversal (`..`), control characters, or Windows
/// reserved characters (`<>:"|?*`).
fn sanitize_save_basename(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty()
        || base == "."
        || base == ".."
        || base.contains("..")
        || base.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')
        })
    {
        return None;
    }
    Some(base.to_string())
}

/// Results of the manager's network work, done on worker threads.
pub(crate) enum Fetched {
    /// `<url>.json` + `<url>.mjs` for an install or an update.
    Package {
        url: String,
        update: bool,
        result: Result<(Value, String), String>,
    },
    /// `<url>.json` for an update check.
    UpdateInfo {
        name: String,
        url: String,
        /// The address the plugin is installed from when `url` is the
        /// replacement for it ([`super::migrated_plugin_url`]): the record
        /// moves to `url` only when `url` answers with the same plugin.
        from: Option<String>,
        /// Install the new build (else only flag it).
        apply: bool,
        result: Result<Value, String>,
    },
    /// A dev install's source (`poll`: a live-reload check).
    Dev {
        source: String,
        poll: bool,
        result: Result<(Value, String), String>,
    },
    Store {
        url: String,
        result: Result<StoreInfo, String>,
    },
    /// Luna's local dev store (no error is ever shown for it).
    DevStore(Result<StoreInfo, String>),
    /// A theme's CSS.
    Theme {
        url: String,
        result: Result<String, String>,
        /// The base a colourway turned out to need, found in its repository:
        /// its address and CSS.
        base: Option<(String, String)>,
        /// Asked for with "Reload theme".
        reload: bool,
    },
    /// `<url>.json` for a live-reload check.
    LiveCheck {
        name: String,
        url: String,
        result: Result<Value, String>,
    },
}

fn deserialize_vec_lossy<'de, D, T>(de: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let Some(items) = Option::<Vec<Value>>::deserialize(de)? else {
        return Ok(Vec::new());
    };
    Ok(items
        .into_iter()
        .filter_map(|v| serde_json::from_value::<T>(v).ok())
        .collect())
}

/// Deserialize `plugins.json` entry-by-entry so a single malformed record
/// never wipes every other installed plugin.
fn load_plugin_records(path: &std::path::Path) -> (Vec<PluginRecord>, Vec<String>) {
    let mut warnings = Vec::new();
    let Some(raw) = storage::read_json(path) else {
        return (Vec::new(), warnings);
    };
    let Some(arr) = raw.as_array() else {
        warnings.push("plugins.json did not contain a JSON array; ignoring malformed file".into());
        return (Vec::new(), warnings);
    };
    let mut records = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        match serde_json::from_value::<PluginRecord>(item.clone()) {
            Ok(r) => records.push(r),
            Err(e) => {
                let label = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("<unnamed>");
                let msg = format!("Skipped malformed plugins.json entry #{idx} ({label}): {e}");
                log::warn!(target: "luna", "{msg}");
                warnings.push(msg);
            }
        }
    }
    (records, warnings)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisableKind {
    /// Persist `r.enabled = false` in `plugins.json` (unsupported/reserved
    /// plugin, missing code file, or fatal non-transient load failure).
    Permanent,
    /// Stop and unload for this session only, keeping `r.enabled = true` in
    /// `plugins.json` so transient watchdog/OOM/network failures do not
    /// permanently disable the plugin across restarts.
    Session,
}

fn is_transient_load_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("out of memory")
        || lower.contains("interrupted")
        || lower.contains("eaddrinuse")
        || lower.contains("fetch failed")
        || lower.contains("econnrefused")
        || lower.contains("etimedout")
        || lower.contains("enotfound")
        || lower.contains("networkerror")
        || lower.contains("network error")
}

fn missing_enabled_plugin_dep(
    err: &str,
    self_name: &str,
    records: &[PluginRecord],
    rts: &HashMap<String, PluginRt>,
) -> Option<String> {
    let lower = err.to_ascii_lowercase();
    let looks_missing_module = lower.contains("cannot find module")
        || lower.contains("does not exist in core.modules")
        || lower.contains("luna.core.modules")
        || lower.contains("not loaded")
        || lower.contains("missing dependency");
    if !looks_missing_module {
        return None;
    }
    records
        .iter()
        .find(|r| {
            r.enabled
                && r.name != self_name
                && err.contains(&r.name)
                && !matches!(
                    rts.get(&r.name).and_then(|rt| rt.status.as_ref()),
                    Some(PluginStatus::Running)
                )
        })
        .map(|r| r.name.clone())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PluginRecord {
    name: String,
    url: String,
    enabled: bool,
    /// The published package.json (with `hash`), without code.
    #[serde(default)]
    package: Value,
    #[serde(default)]
    uses_dom: bool,
    /// Remembered from the last load so disabled plugins still know whether
    /// they export a `Settings` component.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    has_settings: bool,
    /// Dev install: the source without `.mjs` (a path or loopback URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dev: Option<String>,
    /// Luna's `hideSettings`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hide_settings: bool,
    /// Programs (full paths) the user allowed this plugin to run with
    /// Always. Never exported and never imported.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    programs: Vec<String>,
    /// The user allowed this plugin to change their playlists and favourites
    /// with Always. Never exported and never imported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    account_writes: bool,
    /// What else the user allowed this plugin with Always (the TIDAL
    /// sign-in, system-wide shortcuts, a program's pipe, saving TIDAL
    /// audio). Never exported and never imported.
    #[serde(
        default,
        deserialize_with = "deserialize_vec_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    grants: Vec<super::Access>,
    /// Files and folders the user picked for this plugin in a file dialog,
    /// which its `fs` may use (see `fsops`); kept so a folder it saved in
    /// its settings works in the next session too. Never exported.
    #[serde(
        default,
        deserialize_with = "deserialize_vec_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    picks: Vec<super::fsops::Picked>,
    /// What the plugin has done (network, files, IPC, a server, native
    /// code), recorded by the ops that did it.
    #[serde(
        default,
        deserialize_with = "deserialize_vec_lossy",
        skip_serializing_if = "Vec::is_empty"
    )]
    used: Vec<Permission>,
    /// What the plugin keeps in Luna's stores, so removing it can delete
    /// that and nothing else (see [`StoredClaims`]). Never exported.
    #[serde(default, skip_serializing_if = "StoredClaims::is_empty")]
    stored: StoredClaims,
}

#[derive(Default)]
struct PluginRt {
    status: Option<PluginStatus>,
    /// Stopped for the current session due to a transient failure (watchdog,
    /// OOM, network error) while keeping `r.enabled = true` in `plugins.json`.
    stopped_for_session: bool,
    /// Monotonic load sequence bumped whenever this plugin reaches Running.
    loaded_seq: u64,
    message: Option<String>,
    /// Shown instead of the plugin's own message ([`NATIVE_ADDON_NOTE`]):
    /// the plugin's error is then only a symptom of it.
    note: Option<String>,
    uses_dom: bool,
    /// The plugin exports `Settings` (said when it loads).
    has_settings: bool,
    settings: Option<SettingsNode>,
    logs: VecDeque<LogLine>,
}

struct PendingLocalPlayback {
    plugin: String,
    track_id: String,
    quality: crate::tidal_engine::Quality,
    reply: Sender<Result<crate::tidal_engine::StreamInfo, String>>,
}

struct Inner {
    cfg: LunaConfig,
    host: Arc<dyn LunaHost>,
    tx: Sender<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    storage: Storage,
    net: NetHub,
    ws: WsHub,
    children: ChildHub,
    /// Plugins' forked processes (`child_process.fork`, see [`super::fork`]).
    forks: super::fork::ForkHub,
    /// Plugins' dedicated Web Workers (`new Worker(...)`, see [`super::worker`]).
    workers: WorkerHub,
    /// Shared JS `blob:` module bytes so worker threads can `import(blobUrl)`.
    blobs: BlobRegistry,
    /// Plugins' windows (Electron's `BrowserWindow`, see [`super::page`]).
    pages: super::page::PageHub,
    /// Who may change the account (see [`super::writes`]).
    writes: Arc<super::writes::Grants>,
    /// The other permissions plugins ask for (see [`super::permits`]).
    permits: Arc<super::permits::Permits>,
    /// Plugins' system-wide shortcuts (see [`super::hotkeys`]).
    hotkeys: super::hotkeys::Hotkeys,
    /// This runtime, which what the process keeps for plugins (downloads,
    /// TIDAL streams, file dialog picks, depth models) is keyed by with the
    /// plugin's name (see [`super::RuntimeId`]).
    id: super::RuntimeId,
    /// Message boxes plugins wait on, and the next id.
    boxes: Vec<super::MessageBox>,
    next_box: u64,
    /// When the user last did something plugins hear about (a click or key
    /// on the page, a menu entry, a setting): clipboard writes need one.
    gesture_at: Option<Instant>,
    /// Workers for plugins' TIDAL lookups (`host.*`, the user's session).
    lookups: super::pool::Pool,
    /// Workers for plugins' other asynchronous ops (`fetch`).
    requests: super::pool::Pool,
    records: Vec<PluginRecord>,
    /// [`super::fsops::picks_version`] when the records last took in the
    /// file dialog picks.
    picks_seen: u64,
    rts: HashMap<String, PluginRt>,
    stores: Vec<String>,
    store_info: HashMap<String, StoreInfo>,
    context_menu: Vec<ContextMenuItem>,
    custom_tabs: Vec<super::CustomSettingsTab>,
    shortcuts: Vec<super::LunaShortcutInfo>,
    runtime_log: VecDeque<LogLine>,
    /// Module specifier -> source, for the module loader.
    codes: HashMap<String, String>,
    generation: u64,
    dirty: bool,
    /// New log lines not published yet (they wait for [`LOG_PUBLISH`]).
    logs_dirty: bool,
    last_publish: Instant,
    version: u64,
    http: Option<reqwest::blocking::Client>,
    /// For plugin `fetch`: follows no redirects (see [`fetch`]).
    plugin_http: Option<Arc<super::fetch::Http>>,
    /// Plugins that failed inside a JS call; disabled once it returns.
    to_disable: Vec<(String, String, DisableKind)>,
    /// Monotonic counter bumped each time a plugin finishes loading.
    load_seq: u64,
    /// True while the initial startup plugin wave is loading.
    startup_wave: bool,
    /// Dependant plugin -> enabled dependency plugin it is waiting on.
    waiting_for_dep: HashMap<String, String>,
    /// Plugins already deferred once during startup so retries never loop.
    startup_retried: HashSet<String>,
    /// Stopped plugins whose servers, sockets, processes and streams end
    /// once their unloads finished (TIDAL's runtime leaves those to the
    /// plugin), or at the deadline.
    closing: HashMap<String, Instant>,
    /// Deferred QuickJS GC requested by plugin unload; executed once JS
    /// finishes `unloadPlugin` + `sweepPlugin` instead of prematurely before.
    gc_pending: bool,
    /// Plugins turned on (or reloaded) while their last run was still
    /// stopping: they load once it stopped, as TidaLuna awaits the unload.
    load_after: HashSet<String>,
    /// Newest published hash per plugin, from update checks.
    latest: HashMap<String, String>,
    /// Import data waiting for the plugin's package: url -> (enabled, settings).
    pending_import: HashMap<String, (bool, Option<Value>)>,
    /// Dev sources: last seen file stamp, and fetches in flight.
    dev_stamps: HashMap<String, String>,
    dev_busy: HashSet<String>,
    /// Source maps of dev plugins (and plugins served from this computer),
    /// by plugin name: log lines show their positions in the sources.
    maps: HashMap<String, super::sourcemap::DevMap>,
    /// Unsupported Redux actions a dev plugin was already warned about.
    warned_actions: HashSet<(String, String)>,
    /// DOM bridge: what plugins did to the document, shared with the UI.
    overlay: OverlayCell,
    /// The newest host tree not yet reconciled (syncs coalesce).
    trees: TreeCell,
    /// The number of the last input event dispatched to the listeners
    /// ([`super::layout::TreeSlot::events`]).
    events_done: u64,
    /// The newest overlay that could move boxes, and the newest one the
    /// reconciled boxes were laid out with ([`super::dom::HostTree::laid_out`]).
    boxes_version: u64,
    laid_out: u64,
    /// How many overlays dom.js sent that were taken since its last whole
    /// one (that one counts 1): a change list (`dom.overlay_patch`) applies
    /// only to the overlay it was worked out against.
    overlay_taken: u64,
    /// The last host tree the page script got ([`super::dom::HostTree::wire`]).
    sent_tree: Option<Arc<super::dom::HostTree>>,
    /// How long the first plugin turned on while the app runs may wait for
    /// one ([`Engine::wait_for_page`]); zero once it has.
    wait_for_dom: Duration,
    /// The store's large parts as reads of the state last had them
    /// (`getState` leaves out the ones the reader already holds).
    state_parts: super::redux::StateParts,
    /// Plugins with live reload on (never saved: Luna resets it on start),
    /// dev plugins the user turned it off for, and checks in flight.
    live: HashSet<String>,
    live_off_dev: HashSet<String>,
    live_busy: HashSet<String>,
    /// Plugin URLs the automatic update check is installing.
    auto_updating: HashSet<String>,
    /// Plugin URLs the user asked to update and has not heard about yet.
    asked_updates: HashSet<String>,
    /// Plugin names currently undergoing a batch `check_updates(true)` check
    /// or package download/reload, synced to JS so dependants wait for all
    /// updating dependencies instead of reloading prematurely.
    updating_plugins: HashSet<String>,
    updating_sent: Vec<String>,
    /// Redux action types with active JS interceptors, mirrored for the UI.
    intercepted: Arc<super::InterceptorSet>,
    /// Count of UI-thread callers currently blocked waiting on Luna.
    interactive_waiters: Arc<AtomicU32>,
    /// Hide-settings flags waiting for an imported plugin's package.
    pending_hide: HashMap<String, bool>,
    /// The Plugins tab is open ([`super::Luna::set_settings_open`]), and
    /// the view the page script was last told (open, folded-away names).
    settings_open: bool,
    settings_sent: Option<(bool, Vec<String>)>,
    install_outcomes: Vec<super::InstallOutcome>,
    outcome_seq: u64,
    background_updates: Vec<super::BackgroundUpdate>,
    update_seq: u64,
    transfer: Option<super::TransferOutcome>,
    transfer_seq: u64,
    /// Theme fetch state: url -> (loading, error).
    theme_state: HashMap<String, (bool, Option<String>)>,
    dev_log: super::DevLog,
    dev_store: Option<StoreInfo>,
    /// `@luna/storage`'s `themes` (url -> `{enabled, css}`), as Luna keeps it.
    themes: serde_json::Map<String, Value>,
    /// Each theme's preview, by URL, with the length and hash of the CSS it
    /// was made from (made once per CSS, on this thread).
    theme_previews: RefCell<HashMap<String, (u64, Arc<crate::ui::theme_preview::Previews>)>>,
    /// Active loopback TCP listener handle -> owning plugin name.
    listener_owners: HashMap<u32, String>,
    /// Active bound loopback TCP listener handle -> (owning plugin name, port).
    listening_ports: HashMap<u32, (String, u16)>,
    /// Next id for an in-flight local playback lookup.
    next_local_playback: u64,
    /// Local playback lookups waiting on [`super::Access::LocalPlayback`].
    pending_local_permits: Vec<PendingLocalPlayback>,
    /// Local playback lookups waiting for JS `local_playback.reply`.
    inflight_local_playback: HashMap<u64, PendingLocalPlayback>,
    /// Plugins whose synchronous `child_process` (`spawnSync`/`execSync`) filed
    /// an `ask_for_later` program prompt and failed with `EACCES`. When the user
    /// grants that prompt (`Once` or `Always`), the plugin reloads automatically
    /// so it starts working without an app restart.
    sync_program_asks: HashSet<String>,
    /// Shared visibility/focus/playback hints for adaptive worker CPU pacing.
    worker_pace: Arc<super::worker::WorkerPace>,
    /// Shared flag telling the UI whether any plugin, theme, or overlay is active.
    active_content: Arc<std::sync::atomic::AtomicBool>,
    /// Whether this runtime already has a native file dialog open.
    file_dialog_open: Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) type OverlayCell = Arc<Mutex<Arc<DomOverlay>>>;

/// What the runtime shares with the UI: the plugins' page as drawn
/// ([`OverlayCell`]), the UI's anchor trees ([`TreeCell`]) and the plugins'
/// windows ([`super::page::PageWindows`]).
#[derive(Clone, Default)]
pub(crate) struct Views {
    pub overlay: OverlayCell,
    pub trees: TreeCell,
    pub pages: Arc<super::page::PageWindows>,
    pub intercepted: Arc<super::InterceptorSet>,
    pub interactive_waiters: Arc<AtomicU32>,
    pub worker_pace: Arc<super::worker::WorkerPace>,
    pub active_content: Arc<std::sync::atomic::AtomicBool>,
}
pub(crate) use super::layout::TreeCell;

type S = Rc<RefCell<Inner>>;

/// The longest log line kept (a plugin logging a whole document).
const MAX_LOG_LINE: usize = 4000;

/// How often new log lines alone make the runtime publish its state (and
/// the window repaint): a plugin logging every frame costs one snapshot
/// per interval, not one per line.
const LOG_PUBLISH: Duration = Duration::from_millis(500);
/// The longest one tick runs timers that keep coming due (a plugin's busy
/// intervals while each overlay build takes a while) before the messages
/// waiting get their turn.
const TICK_BUDGET: Duration = Duration::from_millis(50);
/// Tighter budget used whenever the UI thread is blocked waiting on an
/// interactive verdict (`Msg::Dispatch` or `Msg::DomEvent`), so clicks and
/// navigation are answered immediately instead of hitting timeout.
const INTERACTIVE_BUDGET: Duration = Duration::from_millis(4);
/// How long a stopping plugin's unloads (an `await` on closing its own
/// server, say) may run before the runtime closes what it left open.
const UNLOAD_GRACE: Duration = Duration::from_secs(3);
/// The longest the loop takes messages that keep arriving before the
/// timers get their turn (see [`TICK_BUDGET`] for the other way round).
const DRAIN_BUDGET: Duration = Duration::from_millis(50);

fn push_log(logs: &mut VecDeque<LogLine>, level: LogLevel, mut message: String) {
    if logs.len() >= LOG_LINES {
        logs.pop_front();
    }
    if message.len() > MAX_LOG_LINE {
        let mut end = MAX_LOG_LINE;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
        message.push('…');
    }
    logs.push_back(LogLine {
        at: SystemTime::now(),
        level,
        message,
    });
}

fn level_of(s: &str) -> LogLevel {
    match s {
        "error" => LogLevel::Error,
        "warn" => LogLevel::Warn,
        "debug" => LogLevel::Debug,
        _ => LogLevel::Info,
    }
}

/// `https://.../DiscordRPC.mjs` -> `https://.../DiscordRPC`.
pub(crate) fn normalize_plugin_url(url: &str) -> String {
    let url = url.trim();
    for ext in [".mjs.map", ".mjs", ".json"] {
        if let Some(s) = url.strip_suffix(ext) {
            return s.to_string();
        }
    }
    url.to_string()
}

pub(crate) fn normalize_store_url(url: &str) -> String {
    let url = url.trim();
    let url = url.strip_suffix("/store.json").unwrap_or(url);
    url.trim_end_matches('/').to_string()
}

/// Luna's store entry -> install URL (`plugin.replace(" ", ".")`, first
/// space only, as GitHub renames release assets).
pub(crate) fn store_plugin_url(store: &str, file: &str) -> String {
    normalize_plugin_url(&format!(
        "{}/{}",
        normalize_store_url(store),
        file.replacen(' ', ".", 1)
    ))
}

/// What a plugin's card says when its code ships a native Node addon (a
/// `.node` file it writes out and loads with `createRequire` or
/// `process.dlopen`, as TidalMediaControls does). Such a plugin may catch
/// the load failure and carry on silently, so the reason is shown up front.
pub(crate) const NATIVE_ADDON_NOTE: &str = "Part of this plugin is a native Node addon (machine code built for Electron's Node.js). Tidalfast runs plugins in its own JavaScript engine, which cannot load native addons, so what needs it does nothing here. This is a technical limit, not a setting";

pub(crate) fn ships_native_addon(code: &str) -> bool {
    let loads = code.contains("createRequire") || code.contains("dlopen");
    loads
        && [".node`", ".node\"", ".node'"]
            .iter()
            .any(|p| code.contains(p))
}

impl Inner {
    fn rt(&mut self, name: &str) -> &mut PluginRt {
        self.rts.entry(name.to_string()).or_default()
    }

    fn record(&self, name: &str) -> Option<&PluginRecord> {
        self.records.iter().find(|r| r.name == name)
    }

    fn record_mut(&mut self, name: &str) -> Option<&mut PluginRecord> {
        self.records.iter_mut().find(|r| r.name == name)
    }

    /// The plugin an op acts for used `key` of `store`: remembered, so that
    /// removing the plugin deletes it (see [`StoredClaims`]).
    fn claim_storage(&mut self, who: &Who, store: &str, key: &str) {
        let Some(plugin) = who.attributed() else {
            return;
        };
        let Some(r) = self.record_mut(&plugin) else {
            return;
        };
        if r.stored.claim(store, key) {
            self.save_records();
        }
    }

    /// What `name` kept in Luna's stores (a plugin's settings are often
    /// under its package name too, whether or not it was seen using them),
    /// and what every other installed plugin did: the part of the first that
    /// no other uses is the plugin's alone (see [`StoredClaims::alone`]).
    fn stored_claims(&self, name: &str) -> (StoredClaims, Vec<StoredClaims>) {
        let mut mine = self
            .record(name)
            .map(|r| r.stored.clone())
            .unwrap_or_default();
        mine.settings.insert(name.to_string());
        let others = self
            .records
            .iter()
            .filter(|r| r.name != name)
            .map(|r| {
                let mut c = r.stored.clone();
                c.settings.insert(r.name.clone());
                c
            })
            .collect();
        (mine, others)
    }

    /// Claim a single `localStorage` key for the calling plugin in O(1).
    fn claim_local_key(&mut self, who: &Who, key: &str) {
        let Some(plugin) = who.attributed() else {
            return;
        };
        let Some(r) = self.record_mut(&plugin) else {
            return;
        };
        if r.stored.claim_local([key.to_string()]) {
            self.save_records();
        }
    }

    /// [`Inner::claim_storage`] for a write: for the shared `localStorage`
    /// the items whose value changed are the plugin's.
    fn claim_storage_set(&mut self, who: &Who, store: &str, key: &str, value: &Value) {
        if store != LOCAL_STORAGE {
            return self.claim_storage(who, store, key);
        }
        let Some(plugin) = who.attributed() else {
            return;
        };
        let before = self.storage.get(store, key);
        let before = before.as_ref().and_then(Value::as_object);
        let changed: Vec<String> = value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| before.is_none_or(|b| b.get(*k) != Some(*v)))
            .map(|(k, _)| k.clone())
            .collect();
        if changed.is_empty() {
            return;
        }
        let Some(r) = self.record_mut(&plugin) else {
            return;
        };
        if r.stored.claim_local(changed) {
            self.save_records();
        }
    }

    /// Fail any queued or in-flight local playback lookups for `plugin`
    /// (`None` fails every plugin's lookups, used at shutdown).
    fn fail_local_playback(&mut self, plugin: Option<&str>, reason: &str) {
        let mut kept = Vec::with_capacity(self.pending_local_permits.len());
        for pending in self.pending_local_permits.drain(..) {
            if plugin.is_none_or(|p| pending.plugin == p) {
                let _ = pending.reply.send(Err(reason.to_string()));
            } else {
                kept.push(pending);
            }
        }
        self.pending_local_permits = kept;
        let ids: Vec<u64> = self
            .inflight_local_playback
            .iter()
            .filter(|(_, p)| plugin.is_none_or(|name| p.plugin == name))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(pending) = self.inflight_local_playback.remove(&id) {
                let _ = pending.reply.send(Err(reason.to_string()));
            }
        }
    }

    /// A plugin stopped (unloaded, disabled, failed, the app closing): what
    /// it had open outside the sandbox goes, and calls waiting for a
    /// permission answer fail.
    fn close_plugin_io(&mut self, name: &str) {
        super::downloads::stop_plugin(self.id, name);
        super::unregister_plugin_tracks(self.id, name);
        self.listener_owners.retain(|_, owner| owner != name);
        self.listening_ports.retain(|_, (owner, _)| owner != name);
        self.fail_local_playback(Some(name), STOPPED);
        self.net.close_plugin(name);
        self.ws.close_plugin(name);
        if self.sync_program_asks.contains(name) {
            self.children.close_plugin_keep_later(name);
        } else {
            self.children.close_plugin(name);
        }
        self.forks.close_plugin(name);
        self.workers.close_plugin(name);
        self.blobs.sweep_plugin(name);
        if !self.pages.close_plugin(name).is_empty() {
            self.host.changed();
        }
        self.end_run(name);
    }

    /// A plugin's run ends (it stops, or loads again): Allow once and Deny
    /// answers end with it, and so do its system-wide shortcuts and TIDAL
    /// audio streams; calls waiting for a permission answer fail.
    fn end_run(&mut self, name: &str) {
        self.hotkeys.close_plugin(name);
        self.custom_tabs.retain(|t| t.plugin != name);
        self.shortcuts.retain(|s| s.plugin != name);
        super::audio::close_plugin(self.id, name);
        for op in self.permits.close_plugin(name) {
            let _ = self.tx.send(Msg::OpDone {
                id: op,
                ok: false,
                json: json!(STOPPED).to_string(),
            });
        }
        self.dirty = true;
    }

    /// `plugin` did what `p` describes (recorded once, saved with it).
    fn used(&mut self, plugin: &str, p: Permission) {
        let Some(r) = self.record_mut(plugin) else {
            return;
        };
        if r.used.contains(&p) {
            return;
        }
        r.used.push(p);
        r.used.sort();
        self.save_records();
    }

    fn log(&mut self, plugin: Option<&str>, level: LogLevel, message: String) {
        // A TIDAL sign-in handed to a plugin never shows in a log, even when
        // the plugin prints it.
        let hidden = match super::permits::redact(&message) {
            std::borrow::Cow::Owned(m) => Some(m),
            std::borrow::Cow::Borrowed(_) => None,
        };
        let message = hidden.unwrap_or(message);
        match plugin.filter(|p| self.record(p).is_some()) {
            Some(p) => {
                let message = match self.maps.get(p).and_then(|m| m.get()) {
                    Some(map) if message.contains("plugin:") => map.remap(&message, p),
                    _ => message,
                };
                log::debug!(target: "luna", "[{p}] {message}");
                push_log(&mut self.rt(p).logs, level, message);
            }
            None => {
                log::debug!(target: "luna", "{message}");
                push_log(&mut self.runtime_log, level, message);
            }
        }
        self.logs_dirty = true;
    }

    /// A plugin under development: a dev install, or served from this
    /// computer (the template's dev store).
    fn is_dev(&self, plugin: &str) -> bool {
        self.record(plugin)
            .is_some_and(|r| r.dev.is_some() || is_loopback_url(&r.url))
    }

    /// Keep (or drop) a plugin's source map: it is saved beside the code so
    /// a restart still shows source positions, and read back by
    /// [`Inner::load_source_maps`].
    fn set_source_map(&mut self, plugin: &str, text: Option<String>) {
        let path = self.storage.map_path(plugin);
        let Some(text) = text else {
            if self.maps.remove(plugin).is_some() {
                let _ = std::fs::remove_file(path);
            }
            return;
        };
        let map = super::sourcemap::DevMap::new(text.clone());
        let Some(parsed) = map.get() else {
            self.maps.remove(plugin);
            let _ = std::fs::remove_file(path);
            self.log(
                Some(plugin),
                LogLevel::Warn,
                "The source map could not be read; errors show positions in the built file".into(),
            );
            return;
        };
        let note = format!(
            "Source map loaded ({} source files): errors show positions in your sources",
            parsed.source_count()
        );
        if let Err(e) = storage::write_atomic(&path, text.as_bytes()) {
            log::debug!(target: "luna", "could not save the source map of {plugin}: {e}");
        }
        self.maps.insert(plugin.to_string(), map);
        self.log(Some(plugin), LogLevel::Info, note);
    }

    /// Source maps saved by an earlier run, for the plugins that have one.
    fn load_source_maps(&mut self) {
        let names: Vec<String> = self
            .records
            .iter()
            .filter(|r| r.dev.is_some() || is_loopback_url(&r.url))
            .map(|r| r.name.clone())
            .collect();
        for name in names {
            let path = self.storage.map_path(&name);
            if std::fs::metadata(&path).is_ok_and(|m| m.len() <= super::sourcemap::MAX_MAP as u64)
                && let Ok(text) = std::fs::read_to_string(path)
            {
                self.maps.insert(name, super::sourcemap::DevMap::new(text));
            }
        }
    }

    fn save_records(&mut self) {
        let path = self.cfg.data_dir.join("plugins.json");
        if let Err(e) = storage::write_json(
            &path,
            &serde_json::to_value(&self.records).unwrap_or(Value::Null),
        ) {
            push_log(
                &mut self.runtime_log,
                LogLevel::Error,
                format!("Could not save plugins.json: {e}"),
            );
        }
        self.dirty = true;
    }

    /// A file dialog (on a worker) gave a plugin a new pick: keep the picks
    /// with the records, so they hold after a restart.
    fn save_picks(&mut self) {
        let now = super::fsops::picks_version();
        if now == self.picks_seen {
            return;
        }
        self.picks_seen = now;
        let mut changed = false;
        for r in &mut self.records {
            let picks = super::fsops::picks_of(self.id, &r.name);
            if picks != r.picks {
                r.picks = picks;
                changed = true;
            }
        }
        if changed {
            self.save_records();
        }
    }

    fn save_stores(&mut self) {
        let path = self.cfg.data_dir.join("stores.json");
        if let Err(e) = storage::write_json(&path, &json!(self.stores)) {
            push_log(
                &mut self.runtime_log,
                LogLevel::Error,
                format!("Could not save stores.json: {e}"),
            );
        }
        self.dirty = true;
    }

    fn http(&mut self) -> Result<reqwest::blocking::Client, String> {
        if let Some(c) = &self.http {
            return Ok(c.clone());
        }
        let c = reqwest::blocking::Client::builder()
            .user_agent(concat!("Tidalfast-Luna/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(15))
            // Every hop of a plugin's, store's or theme's download is held
            // to the rule its first address was: HTTPS, or plain HTTP only
            // from this computer.
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("too many redirects")
                } else if is_secure_source(attempt.url().as_str()) {
                    attempt.follow()
                } else {
                    let why = insecure_source_error(attempt.url().as_str());
                    attempt.error(why)
                }
            }))
            .build()
            .map_err(|e| e.to_string())?;
        self.http = Some(c.clone());
        Ok(c)
    }

    fn plugin_http(&mut self) -> Result<Arc<super::fetch::Http>, String> {
        if let Some(c) = &self.plugin_http {
            return Ok(c.clone());
        }
        let c = Arc::new(super::fetch::Http::new()?);
        self.plugin_http = Some(c.clone());
        Ok(c)
    }

    fn snapshot(&self) -> LunaSnapshot {
        let denied_permissions = self.permits.all_denied();
        let once_grants = self.permits.all_once();
        let once_programs = self.children.all_once();
        let once_account_writes = self.writes.all_once();
        let denied_programs = self.children.all_denied();
        let denied_account_writes = self.writes.all_denied();
        let plugins = self
            .records
            .iter()
            .map(|r| {
                let rt = self.rts.get(&r.name);
                let p = &r.package;
                let author = super::author::parse(&p["author"]);
                let mut permissions = r.used.clone();
                if (!r.programs.is_empty()
                    || once_programs.get(&r.name).is_some_and(|v| !v.is_empty()))
                    && !permissions.contains(&Permission::RunPrograms)
                {
                    permissions.push(Permission::RunPrograms);
                }
                if (r.account_writes || once_account_writes.contains(&r.name))
                    && !permissions.contains(&Permission::AccountWrites)
                {
                    permissions.push(Permission::AccountWrites);
                }
                for g in &r.grants {
                    if !permissions.contains(&g.permission()) {
                        permissions.push(g.permission());
                    }
                }
                if let Some(once) = once_grants.get(&r.name) {
                    for g in once {
                        if !permissions.contains(&g.permission()) {
                            permissions.push(g.permission());
                        }
                    }
                }
                let uses_dom = r.uses_dom || rt.is_some_and(|x| x.uses_dom);
                if uses_dom && !permissions.contains(&Permission::Dom) {
                    permissions.push(Permission::Dom);
                }
                let effective_enabled = r.enabled && !rt.is_some_and(|x| x.stopped_for_session);
                let is_running = effective_enabled
                    && rt.is_some_and(|x| x.status == Some(PluginStatus::Running));
                let has_settings = if is_running {
                    rt.is_some_and(|x| x.has_settings)
                } else {
                    r.has_settings
                };
                PluginInfo {
                    name: r.name.clone(),
                    url: r.url.clone(),
                    version: p["version"].as_str().map(str::to_string),
                    description: p["description"].as_str().map(str::to_string),
                    author: author.name,
                    author_url: author.url,
                    author_avatar: author.avatar,
                    homepage: p["homepage"].as_str().map(str::to_string),
                    hash: p["hash"].as_str().map(str::to_string),
                    dev: r.dev.clone(),
                    update_available: self
                        .latest
                        .get(&r.name)
                        .is_some_and(|l| Some(l.as_str()) != p["hash"].as_str()),
                    latest_hash: self.latest.get(&r.name).cloned(),
                    tags: tags_of(p),
                    dependencies: dependencies_of(p),
                    enabled: effective_enabled,
                    status: rt.and_then(|x| x.status.clone()).unwrap_or(if r.enabled {
                        PluginStatus::Loading
                    } else {
                        PluginStatus::Disabled
                    }),
                    message: rt.and_then(|x| x.note.clone().or_else(|| x.message.clone())),
                    uses_dom,
                    permissions,
                    programs: r.programs.clone(),
                    account_writes: r.account_writes,
                    grants: r.grants.clone(),
                    has_settings,
                    settings: rt.and_then(|x| x.settings.clone()),
                    logs: rt
                        .map(|x| x.logs.iter().cloned().collect())
                        .unwrap_or_default(),
                    live_reload: if r.dev.is_some() {
                        !self.live_off_dev.contains(&r.name)
                    } else {
                        self.live.contains(&r.name)
                    },
                    hide_settings: r.hide_settings,
                    has_stored: !r.stored.is_empty()
                        || !r.programs.is_empty()
                        || r.account_writes
                        || !r.grants.is_empty()
                        || !r.picks.is_empty(),
                }
            })
            .collect();
        let stores = self
            .stores
            .iter()
            .map(|u| {
                let mut s = self.store_info.get(u).cloned().unwrap_or(StoreInfo {
                    url: u.clone(),
                    name: None,
                    description: None,
                    plugins: Vec::new(),
                    loading: false,
                    error: None,
                    author: None,
                    author_url: None,
                    author_avatar: None,
                    homepage: None,
                });
                for p in &mut s.plugins {
                    p.installed = self
                        .records
                        .iter()
                        .any(|r| r.url == p.url || Some(&r.name) == p.name.as_ref());
                }
                s
            })
            .collect();
        LunaSnapshot {
            plugins,
            stores,
            context_menu: self.context_menu.clone(),
            custom_tabs: self.custom_tabs.clone(),
            shortcuts: self.shortcuts.clone(),
            runtime_log: self.runtime_log.iter().cloned().collect(),
            runtime_error: None,
            version: self.version,
            themes: self.theme_infos(),
            dev_log: self.dev_log.clone(),
            dev_store: self.dev_store.clone().map(|mut s| {
                for p in &mut s.plugins {
                    p.installed = self
                        .records
                        .iter()
                        .any(|r| r.url == p.url || Some(&r.name) == p.name.as_ref());
                }
                s
            }),
            install_outcomes: self.install_outcomes.clone(),
            background_updates: self.background_updates.clone(),
            transfer: self.transfer.clone(),
            program_requests: self.children.requests(),
            permission_requests: self.permits.requests(),
            message_boxes: self.boxes.clone(),
            denied_permissions,
            once_grants,
            once_programs,
            once_account_writes,
            denied_programs,
            denied_account_writes,
            loaded_seqs: self
                .rts
                .iter()
                .filter(|(_, rt)| rt.loaded_seq > 0 && rt.status == Some(PluginStatus::Running))
                .map(|(name, rt)| (name.clone(), rt.loaded_seq))
                .collect(),
        }
    }

    /// Whether the app draws the themes (see [`super::LunaConfig::native_themes`]).
    fn native_themes(&self) -> bool {
        self.cfg
            .native_themes
            .unwrap_or_else(super::themes::native_theme_mode)
    }

    fn has_active_content(&self) -> bool {
        self.records.iter().any(|r| r.enabled)
            || (!self.native_themes()
                && self
                    .themes
                    .values()
                    .any(|t| t["enabled"].as_bool() == Some(true)))
            || !self.live.is_empty()
            || self.overlay.lock().is_ok_and(|o| o.has_plugin_content())
    }

    fn sync_active_content(&self) {
        self.active_content
            .store(self.has_active_content(), Ordering::Release);
    }

    fn publish(&mut self) {
        self.sync_active_content();
        let logs_due = self.logs_dirty && self.last_publish.elapsed() >= LOG_PUBLISH;
        if !self.dirty && !logs_due {
            return;
        }
        self.dirty = false;
        self.logs_dirty = false;
        self.last_publish = Instant::now();
        self.version += 1;
        let snap = self.snapshot();
        let has_prompts = !snap.program_requests.is_empty()
            || !snap.permission_requests.is_empty()
            || !snap.message_boxes.is_empty();
        if let Ok(mut s) = self.shared.lock() {
            *s = snap;
        }
        REPAINTS[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        super::with_urgent_change(has_prompts, || self.host.changed());
    }
}

/// Repaints the runtime asked for (snapshot, overlay, canvas), for
/// `TIDALFAST_LUNA_STATS`.
static REPAINTS: [std::sync::atomic::AtomicU32; 3] = [
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
];

#[path = "runtime_ext.rs"]
mod ext;
pub(crate) use ext::export_file_name;

// ------------------------------------------------------------------ JS glue

fn js_eval<'js>(
    ctx: Ctx<'js>,
    code: String,
    filename: String,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let mut opts = EvalOptions::default();
    opts.strict = false;
    opts.filename = Some(filename);
    let value = ctx.eval_with_options(code, opts)?;
    drop_stale_exception(&ctx);
    Ok(value)
}

/// QuickJS's lookahead for an arrow function (`js_parse_skip_parens_token`)
/// can raise a syntax error that it then ignores (its "should clear the
/// exception"): in `for (const f of list()) /^x-[0-9a-f]+$/.test(f)` it
/// reads the regular expression as a division and fails on `9a`. The
/// parse itself succeeds, but the error stays pending, and the next call
/// that looks for one (another plugin's import) fails with it. After a
/// successful compile no error can be pending, so one is dropped.
pub(super) fn drop_stale_exception(ctx: &Ctx<'_>) {
    if ctx.has_exception() {
        let _ = ctx.catch();
    }
}

pub(super) fn bytes_of(buf: &ArrayBuffer<'_>, off: f64, len: f64) -> Vec<u8> {
    // SAFETY: copied out at once; no JavaScript runs while the slice lives.
    let all = unsafe { buf.as_bytes() };
    let (o, l) = (off.max(0.0) as usize, len.max(0.0) as usize);
    all.and_then(|b| b.get(o..o.saturating_add(l)))
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

/// How many bytes scripts are given until what they dropped of them is
/// collected.
const GIVEN: usize = 256 << 20;

/// `bytes` for a script. They are not in the engine's own heap, and it
/// collects objects that refer to each other (a response and its listeners)
/// only once that has grown: a plugin that downloads or reads one large file
/// after the other would fill the memory with those it is done with.
pub(super) fn give<'js>(ctx: Ctx<'js>, bytes: Vec<u8>) -> rquickjs::Result<ArrayBuffer<'js>> {
    thread_local! {
        static SO_FAR: Cell<usize> = const { Cell::new(0) };
    }
    let given = SO_FAR.get() + bytes.len();
    if given > GIVEN {
        ctx.run_gc();
    }
    SO_FAR.set(if given > GIVEN { 0 } else { given });
    ArrayBuffer::new(ctx, bytes)
}

pub(super) fn utf8_enc<'js>(ctx: Ctx<'js>, s: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    give(ctx, s.into_bytes())
}

pub(super) fn utf8_dec(buf: ArrayBuffer<'_>, off: f64, len: f64) -> String {
    String::from_utf8_lossy(&bytes_of(&buf, off, len)).into_owned()
}

pub(super) fn b64_enc(buf: ArrayBuffer<'_>, off: f64, len: f64) -> String {
    B64.encode(bytes_of(&buf, off, len))
}

pub(super) fn b64_dec<'js>(ctx: Ctx<'js>, s: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    let bytes = B64
        .decode(s.trim_end_matches('=').as_bytes())
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(s.trim_end_matches('=').as_bytes())
        })
        .unwrap_or_default();
    give(ctx, bytes)
}

/// A JS failure, with the plugin its stack names (for the log only: the
/// code that threw can shape a stack string).
#[derive(Debug)]
struct JsFailure {
    message: String,
    stack: Option<String>,
    plugin: Option<String>,
    /// The watchdog stopped it (who was running is in
    /// [`super::caller::take_blame`]), or the heap ran out.
    interrupted: bool,
}

use super::caller::plugin_from_stack;

fn describe<'js>(ctx: &Ctx<'js>, err: CaughtError<'js>) -> JsFailure {
    let (message, stack) = match &err {
        CaughtError::Exception(e) => {
            let message = e.message().unwrap_or_else(|| "Error".into());
            let stack = e
                .stack()
                .map(|s| super::caller::frames(&message, &s).to_string());
            (message, stack)
        }
        CaughtError::Value(v) => (
            ctx.json_stringify(v.clone())
                .ok()
                .flatten()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_else(|| format!("{v:?}")),
            None,
        ),
        CaughtError::Error(e) => (e.to_string(), None),
    };
    let plugin = stack.as_deref().and_then(plugin_from_stack);
    let interrupted = message.contains("interrupted") || message.contains("out of memory");
    JsFailure {
        message,
        stack,
        plugin,
        interrupted,
    }
}

/// What the calls a stopped plugin had waiting fail with.
pub(super) const STOPPED: &str = "ECANCELED: the plugin stopped";

/// The global array of `[promise, reason]` rejections nobody has handled yet.
const REJECTIONS: &str = "__luna_rejections";

struct LunaResolver;

fn is_shim(name: &str) -> bool {
    name.starts_with("@luna/")
        || name == "@mui/material"
        || name.starts_with("@mui/material/")
        || name == "@mui/icons-material"
        || name.starts_with("@mui/icons-material/")
        || matches!(
            name,
            "react"
                | "react/jsx-runtime"
                | "react/jsx-dev-runtime"
                | "react-dom"
                | "react-dom/client"
                | "oby"
        )
}

impl Resolver for LunaResolver {
    fn resolve<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        // Only the plugin manager (core.js) loads plugin modules: a plugin
        // importing another's module (or an older generation) is refused.
        if (name.starts_with("plugin:") && base.starts_with("luna:"))
            || name.starts_with("luna-shim:")
        {
            Ok(name.to_string())
        } else if name.starts_with("blob:") {
            blob_module_name(ctx, base, name)
        } else if is_shim(name) {
            Ok(format!("luna-shim:{name}"))
        } else {
            Err(rquickjs::Error::new_resolving_message(
                base,
                name,
                "Luna plugins can only import @luna/*, react and oby",
            ))
        }
    }
}

thread_local! {
    /// The shims' `__luna_module` (see [`module_entry`]), kept for the
    /// module loader once the global is gone.
    static MODULE_ENTRY: RefCell<Option<Persistent<Function<'static>>>> = const { RefCell::new(None) };
}

/// Asks the shims about a `blob:` module: its owner (`kind` "owner": the
/// plugin that made a JavaScript blob URL, or null) or its source
/// ("source", in worker `worker`, or the page when empty).
fn module_entry<'js>(
    ctx: &Ctx<'js>,
    kind: &str,
    url: &str,
    worker: &str,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let f = MODULE_ENTRY.with(|e| e.borrow().clone());
    let Some(f) = f else {
        return Err(rquickjs::Error::new_loading_message(
            url,
            "modules are not ready",
        ));
    };
    let f: Function = f.restore(ctx)?;
    f.call((kind, url, worker))
}

/// `blob:...#worker=<n>` as the blob's URL and the worker (or "").
fn split_worker(spec: &str) -> (String, String) {
    match spec.split_once("#worker=") {
        Some((url, w)) if !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()) => {
            (url.to_string(), w.to_string())
        }
        _ => (
            spec.split('#').next().unwrap_or(spec).to_string(),
            String::new(),
        ),
    }
}

/// The module name for an `import()` of a blob URL: it runs as the plugin
/// that made the blob (`plugin:<that plugin>@blob:...`), so the stack names
/// it. Only that plugin's own code, or the runtime's (a `Worker` it
/// started), may import it, and only a blob of JavaScript. Inside a worker
/// the name carries the worker, so each worker gets its own instance, as
/// each browser worker does.
fn blob_module_name(ctx: &Ctx<'_>, base: &str, name: &str) -> rquickjs::Result<String> {
    let refuse = |why: &str| Err(rquickjs::Error::new_resolving_message(base, name, why));
    let (url, mut worker) = split_worker(name);
    if worker.is_empty()
        && let Some((_, w)) = base.split_once("#worker=")
    {
        worker = w.to_string();
    }
    let owner = module_entry(ctx, "owner", &url, "")?;
    let Some(owner) = owner
        .as_string()
        .map(rquickjs::String::to_string)
        .transpose()?
    else {
        return refuse("not a JavaScript blob made by this plugin");
    };
    let importer = super::caller::module_plugin(base);
    if !(base.starts_with("luna:") || importer.as_deref() == Some(owner.as_str())) {
        return refuse("a blob URL can only be imported by the plugin that made it");
    }
    let tail = if worker.is_empty() {
        String::new()
    } else {
        format!("#worker={worker}")
    };
    Ok(format!(
        "plugin:{}@{url}{tail}",
        urlencoding::encode(&owner)
    ))
}

struct LunaLoader(S);

impl Loader for LunaLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        if let Some(spec) = name.strip_prefix("luna-shim:") {
            let q = serde_json::to_string(spec).unwrap_or_default();
            let keys: Vec<String> = ctx.eval(format!(
                "(luna.core.__ensureShim?.({q}), Object.keys(luna.core.modules[{q}] ?? {{}}).filter((k) => k !== 'default'))"
            ))?;
            let mut src = format!(
                "luna.core.__ensureShim?.({q});\nconst m = luna.core.modules[{q}];\nif (m === undefined) throw new Error('Cannot find module ' + {q});\nexport default (m.default ?? m);\n"
            );
            for (i, k) in keys.iter().enumerate() {
                let kq = serde_json::to_string(k).unwrap_or_default();
                src.push_str(&format!(
                    "const __e{i} = m[{kq}];\nexport {{ __e{i} as {kq} }};\n"
                ));
            }
            return Module::declare(ctx.clone(), name, src);
        }
        if let Some((_, rest)) = name.split_once("@blob:")
            && name.starts_with("plugin:")
        {
            let (url, worker) = split_worker(&format!("blob:{rest}"));
            let src = module_entry(ctx, "source", &url, &worker)?;
            let Some(src) = src
                .as_string()
                .map(rquickjs::String::to_string)
                .transpose()?
            else {
                return Err(rquickjs::Error::new_loading_message(
                    name,
                    "the blob is gone",
                ));
            };
            let module = Module::declare(ctx.clone(), name, src)?;
            drop_stale_exception(ctx);
            return Ok(module);
        }
        let code = self
            .0
            .borrow()
            .codes
            .get(name)
            .cloned()
            .ok_or_else(|| rquickjs::Error::new_loading(name))?;
        let module = Module::declare(ctx.clone(), name, code)?;
        drop_stale_exception(ctx);
        Ok(module)
    }
}

/// Keep `code` as the source of `spec`, the newest generation of plugin
/// `name`. Older generations' source goes: QuickJS keeps the modules it
/// loaded, and a load of an older one still in flight is stale and ends
/// without running (core.js `loadTokens`).
pub(super) fn set_generation(
    codes: &mut HashMap<String, String>,
    name: &str,
    spec: &str,
    code: String,
) {
    let prefix = format!("plugin:{}@", urlencoding::encode(name));
    codes.retain(|k, _| !k.starts_with(&prefix));
    codes.insert(spec.to_string(), code);
}

// ------------------------------------------------------------------ ops

/// Who an op is for: the plugin whose code is on the live stack (read by
/// Rust), and the plugin the shim says it acts for (its own argument, never
/// part of the JSON). They must agree.
struct Who {
    caller: Caller,
    claimed: Option<String>,
}

impl Who {
    /// The plugin the op acts as, for ops that reach a plugin's own things
    /// (its files, sockets, settings, status): the plugin on the stack, or,
    /// when only the runtime's code is running (a shim finishing work a
    /// plugin started), the plugin the shim names. A plugin naming another,
    /// and code no plugin's module contains (`eval`), get nothing.
    fn acting(&self) -> Result<String, String> {
        match (&self.caller, self.claimed.as_deref()) {
            (Caller::Plugin(p), Some(c)) if p != c => {
                Err(format!("EACCES: plugin {p} cannot act as {c}"))
            }
            (Caller::Plugin(p), _) => Ok(p.clone()),
            (Caller::Host, Some(c)) => Ok(c.to_string()),
            (Caller::Host, None) => Err("EACCES: this needs a plugin".into()),
            (Caller::Unknown, _) => Err(
                "EACCES: code outside a plugin's own modules (eval, new Function) cannot do this"
                    .into(),
            ),
        }
    }

    /// Whom a log line or notification is from.
    fn attributed(&self) -> Option<String> {
        match &self.caller {
            Caller::Plugin(p) => Some(p.clone()),
            Caller::Host => self.claimed.clone(),
            Caller::Unknown => None,
        }
    }
}

/// The largest overlay the runtime takes from the shims (dom.js caps the
/// nodes and css.js the CSS well below this).
const MAX_OVERLAY_BYTES: usize = 32 << 20;

/// Keeps QuickJS's collection point inside a runtime's memory limit.
/// QuickJS collects cycles once its heap passes half again what was live
/// after the last collection. With more than two thirds of the limit live,
/// that point lies past the limit: garbage piles up and an allocation
/// fails with "out of memory" though a collection would free room (many
/// plugins together, each well within it). V8 collects before it gives up;
/// here the point is kept at seven eighths of the limit, checked as the
/// interrupt check runs while scripts do. Every runtime the plugins run in
/// has one: the plugins' own, a forked script's (src/luna/fork.rs) and a
/// plugin window's page (src/luna/page.rs).
#[derive(Clone)]
pub(super) struct GcCap {
    raw: Rc<Cell<usize>>,
    cap: usize,
}

impl GcCap {
    /// For a runtime limited to `limit` bytes (0: no limit).
    pub(super) fn new(limit: usize) -> Self {
        Self {
            raw: Rc::new(Cell::new(0)),
            cap: limit - limit / 4,
        }
    }

    /// The runtime, from its first context (before it there is nothing to
    /// collect).
    pub(super) fn attach(&self, ctx: &Context) {
        // SAFETY: the context is alive; QuickJS hands back its runtime.
        self.raw
            .set(unsafe { rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) } as usize);
    }

    /// Lowers the collection point to the cap when it lies above it; run
    /// from the runtime's interrupt handler.
    pub(super) fn check(&self) {
        let raw = self.raw.get();
        if raw == 0 || self.cap == 0 {
            return;
        }
        let rt = raw as *mut rquickjs::qjs::JSRuntime;
        // SAFETY: called on the runtime's own thread from its interrupt
        // check, while the runtime is alive; both calls only read or write
        // its collection threshold.
        let cap = self.cap as rquickjs::qjs::size_t;
        unsafe {
            if rquickjs::qjs::JS_GetGCThreshold(rt) > cap {
                rquickjs::qjs::JS_SetGCThreshold(rt, cap);
            }
        }
    }
}

/// QuickJS's own accounting of the plugins' heap, for `v8`.
fn heap_stats(ctx: &Ctx<'_>, inner: &S) -> String {
    let limit = inner.borrow().cfg.memory_limit;
    let mut usage = std::mem::MaybeUninit::<rquickjs::qjs::JSMemoryUsage>::zeroed();
    // SAFETY: `ctx` is the live context this call runs in; the runtime
    // behind it fills the plain-data struct and keeps no pointer to it.
    let usage = unsafe {
        let rt = rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        rquickjs::qjs::JS_ComputeMemoryUsage(rt, usage.as_mut_ptr());
        usage.assume_init()
    };
    json!({ "ok": {
        "limit": limit,
        "mallocSize": usage.malloc_size,
        "usedSize": usage.memory_used_size,
        "objects": usage.obj_count,
        "codeSize": usage.js_func_code_size,
    } })
    .to_string()
}

/// `dom.overlay`: publishes the overlay dom.js built when it differs from
/// the last one; whether the boxes can have moved.
fn publish_overlay(inner: &S, mut ov: DomOverlay) -> Result<Value, String> {
    let (cell, host, trees) = {
        let i = inner.borrow();
        (i.overlay.clone(), i.host.clone(), i.trees.clone())
    };
    let changed = {
        let Ok(mut cur) = cell.lock() else {
            return Ok(Value::Null);
        };
        ov.version = cur.version;
        // Worked out here, off the UI thread: the looks the UI
        // resolved from the theme stay while this holds.
        ov.root_theme_version = if cur.same_root_theme(&ov) {
            cur.root_theme_version
        } else {
            cur.root_theme_version + 1
        };
        ov.theme_version =
            if ov.root_theme_version == cur.root_theme_version && cur.hosts == ov.hosts {
                cur.theme_version
            } else {
                cur.theme_version + 1
            };
        if **cur == ov {
            None
        } else {
            let moved = cur.may_move_boxes(&ov);
            ov.version += 1;
            let version = ov.version;
            // Noted before the UI can see it: the UI's frame that
            // draws it is timed from it.
            if moved && let Ok(mut slot) = trees.0.lock() {
                slot.published(version);
            }
            *cur = Arc::new(ov);
            Some((moved, version))
        }
    };
    // Whether the boxes can have moved: the next read of one waits
    // for them (`dom.wait_layout`).
    let Some((moved, version)) = changed else {
        return Ok(Value::Null);
    };
    inner.borrow().sync_active_content();
    REPAINTS[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if moved {
        inner.borrow_mut().boxes_version = version;
        host.boxes_changed();
    } else {
        host.changed();
    }
    Ok(Value::Bool(moved))
}

/// `dom.overlay_styles`: the published overlay with the styles of some
/// plugin elements replaced, all that changed when a plugin moved its own
/// element (the runtime then has nothing to parse but those styles).
/// `"missing"` when one is not in it: dom.js then sends the whole overlay.
fn patch_overlay(inner: &S, styles: Vec<(u64, Style)>) -> Result<Value, String> {
    fn inspect(
        nodes: &[VNode],
        styles: &HashMap<u64, Style>,
        found: &mut usize,
        changed: &mut bool,
    ) {
        for n in nodes {
            if let Some(s) = styles.get(&n.id) {
                *found += 1;
                if n.style != *s {
                    *changed = true;
                }
            }
            if n.from.is_some() {
                *changed = true;
            }
            inspect(&n.children, styles, found, changed);
        }
    }
    fn restyle(nodes: &mut [VNode], styles: &mut HashMap<u64, Style>) {
        for n in nodes {
            if let Some(s) = styles.remove(&n.id) {
                n.style = s;
            }
            // Only the first overlay that shows an element has it.
            n.from = None;
            restyle(&mut n.children, styles);
        }
    }
    let (cell, host) = {
        let i = inner.borrow();
        (i.overlay.clone(), i.host.clone())
    };
    let mut styles: HashMap<u64, Style> = styles.into_iter().collect();
    let expected = styles.len();
    let cur = {
        let Ok(cur) = cell.lock() else {
            return Ok(Value::Null);
        };
        cur.clone()
    };
    let mut found = 0usize;
    let mut changed = false;
    for at in &cur.injected {
        inspect(&at.nodes, &styles, &mut found, &mut changed);
    }
    if found < expected {
        return Ok(json!("missing"));
    }
    let published = if !changed {
        false
    } else {
        // `hosts`, `vars`, `fonts`, `keyframes`, and `image_overrides` are
        // copy-on-write `Shared<T>`, so this shares them via O(1) `Arc::clone`
        // and only clones `injected` to apply the style patch.
        let mut ov = (*cur).clone();
        for at in &mut ov.injected {
            restyle(&mut at.nodes, &mut styles);
        }
        if !styles.is_empty() {
            return Ok(json!("missing"));
        }
        // Style-only patches leave root theme, host overrides, and box
        // topology untouched, so theme versions carry forward and
        // `may_move_boxes` is guaranteed false without scanning the full
        // overlay again. Only a sheet behind the page is part of the look.
        let recoloured = u64::from(!cur.same_sheets(&ov));
        ov.root_theme_version = cur.root_theme_version + recoloured;
        ov.theme_version = cur.theme_version + recoloured;
        ov.version = cur.version + 1;
        drop(cur);
        let Ok(mut slot) = cell.lock() else {
            return Ok(Value::Null);
        };
        *slot = Arc::new(ov);
        true
    };
    inner.borrow_mut().overlay_taken += 1;
    if !published {
        return Ok(Value::Null);
    }
    inner.borrow().sync_active_content();
    REPAINTS[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    host.changed();
    Ok(Value::Bool(false))
}

/// `dom.overlay_patch`: what changed since the overlay dom.js sent last,
/// part by part (see `sendChanges` in dom.js).
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct OverlayPatch {
    /// The count of overlays taken ([`Inner::overlay_taken`]) the changes
    /// were worked out against.
    base: u64,
    /// Top-level fields with their new value, by their JSON name.
    set: serde_json::Map<String, Value>,
    /// Top-level fields the new overlay leaves out (their default).
    unset: Vec<String>,
    /// App elements' entries that are new or changed.
    hosts: std::collections::BTreeMap<String, super::dom::HostOverride>,
    hosts_removed: Vec<String>,
    /// The new number of injected groups, when it changed.
    injected_len: Option<usize>,
    /// Injected groups that are new or changed, by index.
    injected_set: Vec<(usize, super::dom::Injected)>,
    /// Runs of a group's top elements that changed: the group, where the
    /// run starts, how many elements it replaces, and the new ones.
    injected_splices: Vec<(usize, usize, usize, Vec<super::dom::VNode>)>,
}

impl OverlayPatch {
    /// `ov` with the changes made: the overlay dom.js built whole.
    pub(crate) fn apply(self, ov: &mut DomOverlay) -> Result<(), String> {
        macro_rules! field {
            ($name:expr, $value:expr, $($f:ident),* $(,)?) => {
                match $name {
                    $(stringify!($f) => {
                        ov.$f = match $value {
                            Some(v) => serde_json::from_value(v).map_err(|e| format!("overlay {}: {e}", stringify!($f)))?,
                            None => Default::default(),
                        }
                    })*
                    other => return Err(format!("overlay: no field {other}")),
                }
            };
        }
        let changes = self
            .set
            .into_iter()
            .map(|(k, v)| (k, Some(v)))
            .chain(self.unset.into_iter().map(|k| (k, None)));
        for (name, value) in changes {
            field!(
                name.as_str(),
                value,
                vars,
                page,
                wimp_fill,
                scrollbar,
                fonts,
                scroll_to,
                scroll_top,
                node_scrolls,
                clicks,
                css_bytes,
                keyframes,
                hover,
                active,
                keys_first,
                measure,
                image_overrides,
            );
        }
        for key in &self.hosts_removed {
            if ov.hosts.contains_key(key) {
                ov.hosts.remove(key);
            }
        }
        if !self.hosts.is_empty() {
            ov.hosts.extend(self.hosts);
        }
        if let Some(n) = self.injected_len {
            ov.injected.truncate(n);
            ov.injected.resize_with(n, || super::dom::Injected {
                anchor: String::new(),
                position: super::dom::Position::Append,
                nodes: Vec::new(),
            });
        }
        for (i, group) in self.injected_set {
            *ov.injected
                .get_mut(i)
                .ok_or_else(|| format!("overlay: no injected group {i}"))? = group;
        }
        for (i, at, gone, nodes) in self.injected_splices {
            let group = ov
                .injected
                .get_mut(i)
                .filter(|g| at.checked_add(gone).is_some_and(|end| end <= g.nodes.len()))
                .ok_or_else(|| format!("overlay: no injected elements {i}/{at}+{gone}"))?;
            group.nodes.splice(at..at + gone, nodes);
        }
        Ok(())
    }
}

/// Applies a [`OverlayPatch`] to the published overlay. `"missing"` when it
/// was worked out against another one: dom.js then sends it whole.
fn patch_overlay_parts(inner: &S, patch: OverlayPatch) -> Result<Value, String> {
    if patch.base != inner.borrow().overlay_taken {
        return Ok(json!("missing"));
    }
    let cur = {
        let cell = inner.borrow().overlay.clone();
        let Ok(cur) = cell.lock() else {
            return Ok(Value::Null);
        };
        cur.clone()
    };
    let mut ov = (*cur).clone();
    drop(cur);
    patch.apply(&mut ov)?;
    inner.borrow_mut().overlay_taken += 1;
    publish_overlay(inner, ov)
}

fn op_sync(inner: &S, who: Who, name: &str, arg: &str) -> String {
    if (name == "dom.overlay" || name == "dom.overlay_patch") && arg.len() > MAX_OVERLAY_BYTES {
        return json!({ "err": "the plugins' page is too large to show" }).to_string();
    }
    // The overlay (hundreds of kB with many plugins, at every change they
    // make) is read straight into its type, not through a JSON value first.
    if name == "dom.overlay" {
        let out = match super::text::from_script::<DomOverlay>(arg) {
            Ok(ov) => {
                inner.borrow_mut().overlay_taken = 1;
                publish_overlay(inner, ov)
            }
            Err(e) => Err(format!("overlay: {e}")),
        };
        return match out {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "err": e }),
        }
        .to_string();
    }
    if name == "dom.overlay_patch" {
        let out = match super::text::from_script::<OverlayPatch>(arg) {
            Ok(patch) => patch_overlay_parts(inner, patch),
            Err(e) => Err(format!("overlay patch: {e}")),
        };
        return match out {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "err": e }),
        }
        .to_string();
    }
    if name == "dom.overlay_styles" {
        let out = match super::text::from_script::<Vec<(u64, Style)>>(arg) {
            Ok(styles) => patch_overlay(inner, styles),
            Err(e) => Err(format!("overlay styles: {e}")),
        };
        return match out {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "err": e }),
        }
        .to_string();
    }
    let a: Value = super::text::from_script(arg).unwrap_or(Value::Null);
    let out = match op_sync_inner(inner, &who, name, &a) {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    };
    out.to_string()
}

thread_local! {
    /// The runtime `__fs_bytes` works for (one per Luna thread).
    static FS_INNER: RefCell<Option<std::rc::Weak<RefCell<Inner>>>> = const { RefCell::new(None) };
    /// The runtime this thread runs.
    static RUNTIME: Cell<Option<super::RuntimeId>> = const { Cell::new(None) };
}

/// This thread's runtime, for `__fetch_take` and `__fetch_drop`.
fn downloads_here<'js>(c: &Ctx<'js>) -> rquickjs::Result<super::RuntimeId> {
    RUNTIME
        .with(Cell::get)
        .ok_or_else(|| rquickjs::Exception::throw_message(c, "EIO: the runtime is gone"))
}

/// `__fetch_take(token)`: a large fetched body, read from its file into one
/// `ArrayBuffer` (see [`super::downloads`]); only the plugin that fetched it
/// gets it.
fn fetch_take<'js>(c: Ctx<'js>, token: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    let runtime = downloads_here(&c)?;
    let caller = super::caller::caller(&c);
    let bytes = super::downloads::take(runtime, caller.plugin(), &token)
        .map_err(|e| rquickjs::Exception::throw_message(&c, &e))?;
    give(c, bytes)
}

/// `__fetch_drop(token)`: the response holding a large fetched body went
/// unread (collected, or its fetch aborted); its file goes.
fn fetch_drop(c: Ctx<'_>, token: String) -> rquickjs::Result<()> {
    let runtime = downloads_here(&c)?;
    let caller = super::caller::caller(&c);
    super::downloads::release(runtime, caller.plugin(), &token);
    Ok(())
}

/// `__fs_bytes(json, plugin, ArrayBuffer?)`: [`fs_bytes`] from the shim.
fn fs_bytes_js<'js>(
    c: Ctx<'js>,
    arg: String,
    claimed: Option<String>,
    data: Option<ArrayBuffer<'js>>,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let Some(inner) = FS_INNER.with(|f| f.borrow().as_ref().and_then(std::rc::Weak::upgrade))
    else {
        return Err(rquickjs::Exception::throw_message(
            &c,
            "EIO: the runtime is gone",
        ));
    };
    let who = Who {
        caller: super::caller::caller(&c),
        claimed,
    };
    let a: Value = super::text::from_script(&arg).unwrap_or(Value::Null);
    let data = data.map(|b| bytes_of(&b, 0.0, b.len() as f64));
    match fs_bytes(&inner, &who, &a, data) {
        Ok(Some(bytes)) => Ok(give(c, bytes)?.into_value()),
        Ok(None) => Ok(rquickjs::Value::new_undefined(c)),
        Err(e) => Err(rquickjs::Exception::throw_message(&c, &e)),
    }
}

/// `fs` reads and writes with the bytes beside the JSON (`__fs_bytes`): a
/// file a plugin keeps (a 100 MB model) never passes through base64, whose
/// copies would not fit the plugins' memory. The same checks as the `fs`
/// op.
fn fs_bytes(
    inner: &S,
    who: &Who,
    a: &Value,
    data: Option<Vec<u8>>,
) -> Result<Option<Vec<u8>>, String> {
    let plugin = who.acting()?;
    let (home, runtime) = {
        let mut i = inner.borrow_mut();
        if i.record(&plugin).is_none() {
            return Err(format!("EACCES: unknown plugin {plugin}"));
        }
        i.used(&plugin, Permission::PluginFiles);
        (i.storage.data_dir(&plugin), i.id)
    };
    super::fsops::bytes_op(runtime, &plugin, &home, a, data)
}

fn str_of<'a>(a: &'a Value, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or_default()
}

/// The operations that need nothing but their arguments, for plugins and
/// for plugin windows' pages ([`super::page`]); `None` for any other.
pub(super) fn pure_op(name: &str, a: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "platform" => Ok(json!(if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        })),
        "arch" => Ok(json!(match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" => "ia32",
            other => other,
        })),
        "url.parse" => {
            let href = str_of(a, "href");
            match a.get("base").and_then(Value::as_str) {
                Some(b) => url::Url::parse(b).and_then(|b| b.join(href)),
                None => url::Url::parse(href),
            }
            .map(|u| url_parts(&u))
            .map_err(|e| format!("Invalid URL: {href} ({e})"))
        }
        "url.set" => url_set(a),
        "crypto.random" => {
            let n = a["n"].as_u64().unwrap_or(0).min(1 << 20) as usize;
            let mut buf = vec![0u8; n];
            rand::RngCore::fill_bytes(&mut rand::rng(), &mut buf);
            Ok(json!(B64.encode(buf)))
        }
        "crypto.hmac" => B64
            .decode(str_of(a, "key"))
            .and_then(|key| Ok((key, B64.decode(str_of(a, "data"))?)))
            .map_err(|e| e.to_string())
            .and_then(|(key, data)| hmac(str_of(a, "alg"), &key, &data))
            .map(|h| json!(B64.encode(h))),
        // Named time zones and the system's own (js/intl.js).
        "time.zone" => Ok(json!(jiff::tz::TimeZone::system().iana_name())),
        "time.offset" => Ok(json!(
            jiff::tz::TimeZone::get(str_of(a, "zone"))
                .ok()
                .zip(
                    jiff::Timestamp::from_millisecond(a["at"].as_f64().unwrap_or_default() as i64)
                        .ok()
                )
                .map(|(zone, at)| f64::from(zone.to_offset(at).seconds()) / 60.0)
        )),
        // `TextDecoder` (js/encoding.js).
        "text.label" => Ok(json!(super::text::name(str_of(a, "label")))),
        "text.decode" => B64
            .decode(str_of(a, "data"))
            .map_err(|e| e.to_string())
            .and_then(|data| {
                let is = |k: &str| a[k].as_bool() == Some(true);
                super::text::decode(str_of(a, "encoding"), &data, is("last"), is("fatal"))
            })
            .map(|text| json!(text)),
        "crypto.hash" => B64
            .decode(str_of(a, "data"))
            .map_err(|e| e.to_string())
            .and_then(|data| hash(str_of(a, "alg"), &data))
            .map(|h| json!(B64.encode(h))),
        _ => return None,
    })
}

fn url_set(a: &Value) -> Result<Value, String> {
    let mut u = url::Url::parse(str_of(a, "href")).map_err(|e| e.to_string())?;
    let v = str_of(a, "value");
    match str_of(a, "part") {
        "protocol" => {
            let _ = u.set_scheme(v.trim_end_matches(':'));
        }
        "username" => {
            let _ = u.set_username(v);
        }
        "password" => {
            let _ = u.set_password(Some(v).filter(|s| !s.is_empty()));
        }
        "host" => {
            let (h, p) = v
                .rsplit_once(':')
                .map_or((v, None), |(h, p)| (h, p.parse::<u16>().ok()));
            let _ = u.set_host(Some(h));
            if p.is_some() {
                let _ = u.set_port(p);
            }
        }
        "hostname" => {
            let _ = u.set_host(Some(v));
        }
        "port" => {
            let _ = u.set_port(v.parse().ok());
        }
        "pathname" => u.set_path(v),
        "search" => u.set_query(Some(v.trim_start_matches('?')).filter(|s| !s.is_empty())),
        "hash" => u.set_fragment(Some(v.trim_start_matches('#')).filter(|s| !s.is_empty())),
        _ => {}
    }
    Ok(url_parts(&u))
}

fn op_sync_inner(inner: &S, who: &Who, name: &str, a: &Value) -> Result<Value, String> {
    if let Some(r) = pure_op(name, a) {
        return r;
    }
    match name {
        // The most memory plugins' JS may use in all (`v8.getHeapStatistics`).
        "heap.limit" => Ok(json!(inner.borrow().cfg.memory_limit)),
        // The displays, the app window's among them (`electron.screen`,
        // `window.screen`, `devicePixelRatio`).
        "screen" => Ok(super::screen::op(None)),
        // The system's resolvers, for `dns.getServers`.
        "dns.servers" => Ok(json!(
            super::dnsq::system_servers()
                .iter()
                .map(|s| if s.port() == 53 {
                    s.ip().to_string()
                } else {
                    s.to_string()
                })
                .collect::<Vec<_>>()
        )),
        "env" => {
            let mut m = serde_json::Map::new();
            for k in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP", "LANG"] {
                if let Ok(v) = std::env::var(k) {
                    m.insert(k.into(), json!(v));
                }
            }
            Ok(Value::Object(m))
        }
        "log" => {
            let plugin = who.attributed();
            inner.borrow_mut().log(
                plugin.as_deref(),
                level_of(str_of(a, "level")),
                str_of(a, "msg").to_string(),
            );
            Ok(Value::Null)
        }
        "notify" => {
            let plugin = who.attributed();
            let plugin = plugin.as_deref();
            let level = match str_of(a, "level") {
                "error" => NotifyLevel::Error,
                "warn" => NotifyLevel::Warn,
                _ => NotifyLevel::Info,
            };
            let msg = str_of(a, "msg");
            let host = {
                let mut i = inner.borrow_mut();
                i.log(
                    plugin,
                    level_of(str_of(a, "level")),
                    format!("(notification) {msg}"),
                );
                i.host.clone()
            };
            host.notify(plugin, level, msg);
            Ok(Value::Null)
        }
        // A plugin asks the user a question with buttons (`confirm`,
        // `showMessageBox`). The answer comes back as the host call
        // `dialog`; `null` here means too many are open already.
        "dialog.ask" => {
            let plugin = who.attributed().unwrap_or_else(|| "A plugin".to_string());
            let text = |k: &str, max: usize| str_of(a, k).chars().take(max).collect::<String>();
            let mut buttons: Vec<String> = a
                .get("buttons")
                .and_then(Value::as_array)
                .map(|b| {
                    b.iter()
                        .filter_map(Value::as_str)
                        .take(MAX_BOX_BUTTONS)
                        .map(|s| s.chars().take(60).collect())
                        .collect()
                })
                .unwrap_or_default();
            if buttons.is_empty() {
                buttons.push("OK".to_string());
            }
            let default_id = a
                .get("defaultId")
                .and_then(Value::as_u64)
                .map_or(0, |d| d as usize)
                .min(buttons.len() - 1);
            let mut i = inner.borrow_mut();
            if i.boxes.iter().filter(|b| b.plugin == plugin).count() >= MAX_BOXES_PER_PLUGIN
                || i.boxes.len() >= MAX_BOXES
            {
                i.log(
                    Some(&plugin),
                    LogLevel::Warn,
                    "Too many dialogs are open; this one was cancelled".to_string(),
                );
                return Ok(Value::Null);
            }
            let id = i.next_box;
            i.next_box += 1;
            i.boxes.push(super::MessageBox {
                id,
                plugin,
                title: text("title", 200),
                message: text("message", 2000),
                detail: text("detail", 2000),
                buttons,
                default_id,
                install: None,
            });
            i.dirty = true;
            i.publish();
            Ok(json!(id))
        }
        // `LunaPlugin#install` of a plugin that is not installed: the user
        // is asked, and the app installs it itself if they say yes (see
        // `Msg::BoxAnswer`); the plugin only hears the answer.
        "plugin.install" => {
            let plugin = who
                .attributed()
                .ok_or("EACCES: only a plugin can ask to install a plugin")?;
            let url = normalize_plugin_url(str_of(a, "url"));
            if !url.starts_with("https://") && !is_loopback_url(&url) {
                return Err(format!("Not a plugin URL: {url}"));
            }
            if !is_secure_source(&url) {
                return Err(insecure_source_error(&url));
            }
            if let Some(why) = super::unsupported_url(&url) {
                return Err(format!("{url}: {why}"));
            }
            let name: String = str_of(a, "name").chars().take(80).collect();
            let mut i = inner.borrow_mut();
            if i.records
                .iter()
                .any(|r| super::plugin_identity(&r.url) == super::plugin_identity(&url))
            {
                return Ok(Value::Null);
            }
            if i.boxes.iter().filter(|b| b.plugin == plugin).count() >= MAX_BOXES_PER_PLUGIN
                || i.boxes.len() >= MAX_BOXES
            {
                return Err("Too many dialogs are open; asking again later".to_string());
            }
            let id = i.next_box;
            i.next_box += 1;
            i.boxes.push(super::MessageBox {
                id,
                plugin: plugin.clone(),
                title: "Install a plugin?".to_string(),
                message: format!(
                    "{plugin} wants to install {}.",
                    if name.is_empty() { &url } else { &name }
                ),
                detail: format!(
                    "{url}

It is installed and switched on; what it may do is asked when it does it, and it can be removed on the Plugins page."
                ),
                buttons: vec!["Install".to_string(), "Cancel".to_string()],
                default_id: 1,
                install: Some(url),
            });
            i.dirty = true;
            i.publish();
            Ok(json!(id))
        }
        "open_url" => {
            let url = str_of(a, "url");
            let ok = url::Url::parse(url)
                .is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "tidal" | "mailto"));
            if !ok {
                return Err(format!("Refusing to open {url}"));
            }
            let host = inner.borrow().host.clone();
            host.open_url(url);
            Ok(Value::Null)
        }
        "clipboard" => {
            // As in browsers, only right after the user did something (a
            // click, a key, a menu entry, a setting): a plugin cannot
            // overwrite what the user copied whenever it likes.
            let recent = inner
                .borrow()
                .gesture_at
                .is_some_and(|t| t.elapsed() < GESTURE_WINDOW);
            if !recent {
                return Err(
                    "NotAllowedError: writing to the clipboard needs a user action (a click or key press) just before"
                        .into(),
                );
            }
            let host = inner.borrow().host.clone();
            host.clipboard_write(str_of(a, "text"));
            Ok(Value::Null)
        }
        "clipboard.read" => {
            let host = inner.borrow().host.clone();
            Ok(host.clipboard_read().map_or(Value::Null, Value::String))
        }
        // The main window: `window.fullscreen` is what `requestFullscreen` /
        // `BrowserWindow.setFullScreen` come down to ({ value: bool }).
        "window.fullscreen" => {
            let on = a.get("value").and_then(Value::as_bool).unwrap_or(true);
            let host = inner.borrow().host.clone();
            host.command(HostCommand::SetFullscreen(on));
            Ok(Value::Null)
        }
        // The main window's size limit: `{ w, h }` sets it (what
        // `setMinimumSize` comes down to), no arguments ask for the one the
        // window has without a plugin (what `getMinimumSize` answers first).
        "window.min_size" => {
            let own = crate::window::MAIN_MIN_SIZE;
            let (w, h) = (
                a.get("w").and_then(Value::as_f64),
                a.get("h").and_then(Value::as_f64),
            );
            let (Some(w), Some(h)) = (w, h) else {
                return Ok(json!([own[0] as u32, own[1] as u32]));
            };
            let (w, h) = (w.max(0.0) as u32, h.max(0.0) as u32);
            // Asking for Tidalfast's own limit (or more) is asking for
            // nothing special, as a plugin restoring what it read does.
            let ask = (w < own[0] as u32 || h < own[1] as u32).then_some([w, h]);
            let host = inner.borrow().host.clone();
            host.command(HostCommand::SetMinSize(ask));
            Ok(Value::Null)
        }
        "window.control" => {
            let host = inner.borrow().host.clone();
            match str_of(a, "op") {
                "minimize" => host.command(HostCommand::Minimize),
                "focus" => host.command(HostCommand::FocusWindow),
                "maximize" => host.command(HostCommand::SetMaximized(true)),
                "unmaximize" | "restore" => host.command(HostCommand::SetMaximized(false)),
                "close" => host.command(HostCommand::CloseWindow),
                other => return Err(format!("unknown window op {other}")),
            }
            Ok(Value::Null)
        }
        "editor.open" => {
            let host = inner.borrow().host.clone();
            host.command(HostCommand::OpenEditor {
                window: a.get("window").and_then(Value::as_u64).unwrap_or(0) as u32,
                title: str_of(a, "title").to_string(),
                language: str_of(a, "language").to_string(),
                text: str_of(a, "text").to_string(),
            });
            Ok(Value::Null)
        }
        "editor.close" => {
            let host = inner.borrow().host.clone();
            let window = a.get("window").and_then(Value::as_u64).unwrap_or(0) as u32;
            host.command(HostCommand::CloseEditor(window));
            Ok(Value::Null)
        }
        // Plugins' own windows (`BrowserWindow`, see `page.rs`): made,
        // loaded, changed, messaged and closed by the plugin that owns them.
        "window.create" | "window.load" | "window.set" | "window.send" | "window.eval"
        | "window.insert_css" | "window.remove_css" | "window.reply" | "window.close" => {
            window_op(inner, &who.acting()?, name, a)
        }
        // A plugin's `<audio>` stands in for TIDAL's muted player element
        // (media.js): Tidalfast's engine plays its address for the song.
        "host.replace_audio" => {
            let track = str_of(a, "track");
            if track.is_empty() || !track.bytes().all(|b| b.is_ascii_digit()) {
                return Err("replace_audio: not a track id".into());
            }
            let url = match a.get("url").and_then(Value::as_str) {
                Some(u) => {
                    let ok = url::Url::parse(u)
                        .is_ok_and(|p| matches!(p.scheme(), "http" | "https") && p.has_host());
                    if !ok {
                        return Err("replace_audio: only http(s) addresses play".into());
                    }
                    Some(super::host::PrivateUrl(u.to_string()))
                }
                None => None,
            };
            let host = inner.borrow().host.clone();
            host.command(HostCommand::ReplaceAudio {
                track: track.to_string(),
                url,
                own: a.get("own").and_then(Value::as_bool).unwrap_or(false),
            });
            Ok(Value::Null)
        }
        "window.state" => {
            let host = inner.borrow().host.clone();
            let w = host.playback().window;
            Ok(json!({
                "fullscreen": w.fullscreen,
                "maximized": w.maximized,
                "minimized": w.minimized,
                "focused": w.focused,
            }))
        }
        "module_props" => {
            let host = inner.borrow().host.clone();
            Ok(Value::Object(host.module_properties()))
        }
        // System-wide shortcuts (see `hotkeys.rs`): only for a plugin the
        // user allowed, and only where the system has them.
        "shortcut.supported" => Ok(json!(super::hotkeys::SUPPORTED)),
        "shortcut.global" => {
            let plugin = who.acting()?;
            let accelerator: String = str_of(a, "accelerator").chars().take(100).collect();
            let mut i = inner.borrow_mut();
            if i.record(&plugin).is_none() {
                return Err(format!("EACCES: unknown plugin {plugin}"));
            }
            if !i.permits.allowed(&plugin, &super::Access::GlobalShortcuts) {
                return Err(denied(&super::Access::GlobalShortcuts));
            }
            i.hotkeys.register(&plugin, &accelerator)?;
            i.used(&plugin, Permission::GlobalShortcuts);
            Ok(json!(true))
        }
        "shortcut.release" => {
            let plugin = who.acting()?;
            inner
                .borrow_mut()
                .hotkeys
                .unregister(&plugin, str_of(a, "accelerator"));
            Ok(Value::Null)
        }
        // How far `MediaItem.download` is, and closing a TIDAL stream.
        "audio.progress" => {
            let plugin = who.acting()?;
            let runtime = inner.borrow().id;
            Ok(
                match super::audio::progress(runtime, &plugin, str_of(a, "id")) {
                    Some((downloaded, total)) => {
                        json!({ "downloaded": downloaded, "total": total })
                    }
                    None => Value::Null,
                },
            )
        }
        "audio.close" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or_default() as u32;
            let runtime = inner.borrow().id;
            super::audio::close(runtime, &plugin, handle);
            Ok(Value::Null)
        }
        "state" => {
            let host = inner.borrow().host.clone();
            let snap = host.playback();
            let have = a.get("have").unwrap_or(&Value::Null);
            Ok(redux_state_parts(
                &snap,
                have,
                &mut inner.borrow_mut().state_parts,
            ))
        }
        "redux.interceptors" => {
            // `callOp` is closure-private to the runtime shims (`core.js`),
            // which syncs the active interceptor key set synchronously inside
            // `lib.redux.intercept(...)` while a plugin frame is on the stack.
            let next: HashSet<String> = a
                .get("types")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty() && s.len() <= 128)
                        .take(512)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            inner.borrow().intercepted.replace(next);
            Ok(Value::Null)
        }
        "redux.dispatch" => {
            let kind = str_of(a, "type");
            let payload = a.get("payload").cloned().unwrap_or(Value::Null);
            let plugin = who.attributed();
            let plugin = plugin.as_deref();
            let host = inner.borrow().host.clone();
            let outcome = action_outcome(kind, &payload, &host.playback());
            // Exclusive output takes the audio device for Tidalfast alone: a
            // plugin turns it on only after the user allowed it
            // (PersistSettings asks for it every second by default).
            let outcome = match outcome {
                ActionOutcome::Commands(cmds)
                    if cmds.contains(&HostCommand::SetExclusiveMode(true)) =>
                {
                    let access = super::Access::ExclusiveOutput;
                    let mut i = inner.borrow_mut();
                    let standing = match plugin {
                        Some(p) if i.record(p).is_some() => {
                            i.permits
                                .ask(p, access.clone(), None, super::permits::NO_OP)
                        }
                        _ => super::permits::Standing::Denied,
                    };
                    match standing {
                        super::permits::Standing::Allowed => {
                            if let Some(p) = plugin {
                                i.used(p, Permission::ExclusiveOutput);
                            }
                            ActionOutcome::Commands(cmds)
                        }
                        super::permits::Standing::Ask => {
                            i.dirty = true;
                            i.publish();
                            ActionOutcome::Bookkeeping(EXCLUSIVE_ASKED)
                        }
                        super::permits::Standing::Denied => {
                            ActionOutcome::Bookkeeping(EXCLUSIVE_DENIED)
                        }
                    }
                }
                outcome => outcome,
            };
            // Removing items from a playlist mutates the signed-in TIDAL
            // account: require the existing account-write grant.
            let outcome = match outcome {
                ActionOutcome::Commands(cmds)
                    if cmds
                        .iter()
                        .any(|c| matches!(c, HostCommand::RemoveFromPlaylist { .. })) =>
                {
                    let standing = match plugin {
                        Some(p) => inner.borrow().writes.standing(p),
                        None => super::writes::Standing::Denied,
                    };
                    match standing {
                        super::writes::Standing::Allowed => {
                            if let Some(p) = plugin {
                                inner.borrow_mut().used(p, Permission::AccountWrites);
                            }
                            ActionOutcome::Commands(cmds)
                        }
                        super::writes::Standing::Ask => {
                            ActionOutcome::Bookkeeping(ACCOUNT_WRITE_ASKED)
                        }
                        super::writes::Standing::Denied => {
                            ActionOutcome::Bookkeeping(ACCOUNT_WRITE_DENIED)
                        }
                    }
                }
                outcome => outcome,
            };
            let ask_account_write = matches!(
                &outcome,
                ActionOutcome::Bookkeeping(why) if *why == ACCOUNT_WRITE_ASKED
            );
            // An exclusive mode the platform lacks, or one the user has not
            // allowed (yet): the plugin's store write (applied before this
            // call) goes back.
            let revert = matches!(&outcome, ActionOutcome::Bookkeeping(why)
                if [EXCLUSIVE_UNSUPPORTED, EXCLUSIVE_ASKED, EXCLUSIVE_DENIED].contains(why));
            match outcome {
                ActionOutcome::Commands(cmds) => {
                    for c in cmds {
                        let c = match c {
                            HostCommand::RegisterPluginTracks(mut tracks) => {
                                if let Some(p) = plugin {
                                    let snap = host.playback();
                                    tracks.retain(|t| !snap.known_items.contains_key(&t.id));
                                    for t in &mut tracks {
                                        t.plugin = p.to_string();
                                    }
                                    let rt_id = inner.borrow().id;
                                    super::register_plugin_tracks(rt_id, p, &tracks);
                                }
                                HostCommand::RegisterPluginTracks(tracks)
                            }
                            other => other,
                        };
                        inner
                            .borrow_mut()
                            .log(plugin, LogLevel::Debug, format!("{kind} -> {c:?}"));
                        host.command(c);
                    }
                }
                ActionOutcome::Notify(level, msg) => {
                    // As the `notify` op: the plugin's log keeps what it showed.
                    let log_level = match level {
                        NotifyLevel::Error => LogLevel::Error,
                        NotifyLevel::Warn => LogLevel::Warn,
                        _ => LogLevel::Info,
                    };
                    inner
                        .borrow_mut()
                        .log(plugin, log_level, format!("(notification) {msg}"));
                    host.notify(plugin, level, &msg)
                }
                ActionOutcome::Ignored => {
                    inner.borrow_mut().log(
                        plugin,
                        LogLevel::Debug,
                        format!("Redux action {kind}: the payload named nothing to act on"),
                    );
                }
                // No action is dropped without a line in the plugin's log
                // saying why.
                outcome @ (ActionOutcome::Bookkeeping(_) | ActionOutcome::Unknown) => {
                    let reason = match outcome {
                        ActionOutcome::Bookkeeping(why) => {
                            format!("does nothing in Tidalfast: {why}")
                        }
                        _ if is_tidal_action(kind) => {
                            "was not understood (its payload is not what TIDAL's action takes), so it did nothing"
                                .to_string()
                        }
                        _ => "is not an action type TIDAL has, so it did nothing".to_string(),
                    };
                    let mut i = inner.borrow_mut();
                    // A plugin under development is told once per action, as
                    // a warning; for everyone else it is a debug line (store
                    // plugins send such actions all the time).
                    let dev = plugin.is_some_and(|p| i.is_dev(p));
                    if dev
                        && i.warned_actions
                            .insert((plugin.unwrap_or_default().to_string(), kind.to_string()))
                    {
                        i.log(
                            plugin,
                            LogLevel::Warn,
                            format!("Redux action {kind} {reason}"),
                        );
                    } else if dev {
                        // Told once already, above.
                        i.log(
                            plugin,
                            LogLevel::Debug,
                            format!("TIDAL action {kind}: did nothing again"),
                        );
                    } else {
                        i.log(
                            plugin,
                            LogLevel::Debug,
                            format!("Redux action {kind} {reason}"),
                        );
                    }
                }
            }
            Ok(if revert {
                json!({ "patch": { "player": { "activeDeviceMode": "shared" } } })
            } else if ask_account_write {
                json!({ "askAccountWrite": true })
            } else {
                Value::Null
            })
        }
        "storage.get" => {
            let (store, key) = (str_of(a, "store"), str_of(a, "key"));
            let mut i = inner.borrow_mut();
            i.claim_storage(who, store, key);
            Ok(i.storage.get(store, key).unwrap_or(Value::Null))
        }
        "storage.set" => {
            let v = a.get("value").cloned().unwrap_or(Value::Null);
            let (store, key) = (str_of(a, "store"), str_of(a, "key"));
            let mut i = inner.borrow_mut();
            i.claim_storage_set(who, store, key, &v);
            i.storage.set(store, key, v).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "storage.del" => {
            let (store, key) = (str_of(a, "store"), str_of(a, "key"));
            let mut i = inner.borrow_mut();
            i.claim_storage(who, store, key);
            i.storage.delete(store, key).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "storage.keys" => {
            let store = str_of(a, "store");
            let mut i = inner.borrow_mut();
            // Listing every plugin's settings claims none of them.
            if store != PLUGIN_STORAGE {
                i.claim_storage(who, store, "");
            }
            Ok(json!(i.storage.keys(store)))
        }
        "storage.local_get_all" => {
            let mut i = inner.borrow_mut();
            let v = i.storage.local_all();
            super::ui_stats::record_local_storage_get(v.as_object().map_or(0, |m| m.len()));
            Ok(v)
        }
        "storage.local_set" => {
            let (key, val) = (str_of(a, "key"), str_of(a, "value"));
            let mut i = inner.borrow_mut();
            i.storage
                .local_set(key, val.to_string())
                .map_err(|e| e.to_string())?;
            i.claim_local_key(who, key);
            super::ui_stats::record_local_storage_set(key.len() + val.len());
            Ok(Value::Null)
        }
        "storage.local_del" => {
            let key = str_of(a, "key");
            let mut i = inner.borrow_mut();
            i.storage.local_delete(key).map_err(|e| e.to_string())?;
            super::ui_stats::record_local_storage_set(key.len());
            Ok(Value::Null)
        }
        "storage.local_clear" => {
            let mut i = inner.borrow_mut();
            i.storage.local_clear().map_err(|e| e.to_string())?;
            super::ui_stats::record_local_storage_set(0);
            Ok(Value::Null)
        }
        "plugin.status" => {
            let name = str_of(a, "name").to_string();
            let state = str_of(a, "state");
            // A plugin may set only its own message (its error signal);
            // loaded, failed and unloaded are the plugin manager's to say.
            if who.acting()? != name || (state != "message" && who.caller != Caller::Host) {
                return Err(format!("EACCES: cannot set the status of {name}"));
            }
            let mut i = inner.borrow_mut();
            match state {
                // Only a plugin that is still installed and on runs (it may
                // have been turned off while it loaded).
                "loaded" if i.record(&name).is_some_and(|r| r.enabled) => {
                    let has = a.get("hasSettings").and_then(Value::as_bool) == Some(true);
                    i.load_seq = i.load_seq.saturating_add(1);
                    let seq = i.load_seq;
                    let saved_has_changed = i.record_mut(&name).is_some_and(|r| {
                        let changed = r.has_settings != has;
                        r.has_settings = has;
                        changed
                    });
                    if saved_has_changed {
                        i.save_records();
                    }
                    let rt = i.rt(&name);
                    rt.status = Some(PluginStatus::Running);
                    rt.stopped_for_session = false;
                    rt.loaded_seq = seq;
                    rt.has_settings = has;
                    // A build without Settings leaves no box behind.
                    if !has {
                        rt.settings = None;
                    }
                    i.waiting_for_dep.remove(&name);
                    i.updating_plugins.remove(&name);
                    if !i.startup_wave {
                        let ready_deps: Vec<String> = i
                            .waiting_for_dep
                            .iter()
                            .filter(|(_, dep)| dep.as_str() == name.as_str())
                            .map(|(dependant, _)| dependant.clone())
                            .collect();
                        for dep_name in ready_deps {
                            i.waiting_for_dep.remove(&dep_name);
                            let _ = i.tx.send(Msg::Reload(dep_name));
                        }
                    }
                    i.log(Some(&name), LogLevel::Info, "Loaded".into());
                }
                "loaded" => {}
                "reloading" => {
                    // Quiet reload/update finished running unloads and sweepPlugin:
                    // release all host IO (sockets, listeners, children, forks, pages,
                    // audio handles) before the new generation is imported.
                    i.closing.remove(&name);
                    i.close_plugin_io(&name);
                }
                "error" => {
                    let err = str_of(a, "error").to_string();
                    i.updating_plugins.remove(&name);
                    let dep_loading = missing_enabled_plugin_dep(&err, &name, &i.records, &i.rts)
                        .filter(|dep| {
                            (i.startup_wave && !i.startup_retried.contains(&name))
                                || matches!(
                                    i.rts.get(dep.as_str()).and_then(|rt| rt.status.as_ref()),
                                    Some(PluginStatus::Loading)
                                )
                                || i.updating_plugins.contains(dep.as_str())
                        });
                    if let Some(dep) = dep_loading {
                        if i.startup_wave {
                            i.startup_retried.insert(name.clone());
                        }
                        i.waiting_for_dep.insert(name.clone(), dep.clone());
                        i.rt(&name).status = Some(PluginStatus::Loading);
                        i.log(
                            Some(&name),
                            LogLevel::Info,
                            format!("Waiting for {dep} to load before retrying"),
                        );
                    } else {
                        if let Some(stack) = a.get("stack").and_then(Value::as_str) {
                            i.log(
                                Some(&name),
                                LogLevel::Error,
                                format!("Failed to load: {err}\n{stack}"),
                            );
                        }
                        if !i.startup_wave {
                            let stuck_deps: Vec<String> = i
                                .waiting_for_dep
                                .iter()
                                .filter(|(_, dep)| dep.as_str() == name.as_str())
                                .map(|(dependant, _)| dependant.clone())
                                .collect();
                            for dep_name in stuck_deps {
                                i.waiting_for_dep.remove(&dep_name);
                                let _ = i.tx.send(Msg::Reload(dep_name));
                            }
                        }
                        let kind = if is_transient_load_error(&err) {
                            DisableKind::Session
                        } else {
                            DisableKind::Permanent
                        };
                        i.to_disable.push((name, err, kind));
                    }
                }
                "unloaded" => {
                    i.updating_plugins.remove(&name);
                    // Its unloads are done: the runtime closes what they left.
                    if i.closing.remove(&name).is_some() {
                        i.close_plugin_io(&name);
                    }
                    i.gc_pending = true;
                    let rt = i.rt(&name);
                    rt.settings = None;
                    rt.has_settings = false;
                    if !matches!(rt.status, Some(PluginStatus::Failed(_))) {
                        rt.status = Some(PluginStatus::Disabled);
                    }
                    i.log(Some(&name), LogLevel::Info, "Unloaded".into());
                }
                // Some seconds after that: the answers it never read go.
                "over" => super::fetch::drop_unread(i.id, &name),
                "message" => {
                    i.rt(&name).message = a
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                _ => {}
            }
            i.dirty = true;
            Ok(Value::Null)
        }
        // The page script, reading the store a plugin's `getState` wraps:
        // the words it gives the playing song (see `HostCommand::StoreLyrics`).
        "lyrics.store" => {
            if who.caller != Caller::Host {
                return Err("EACCES: only the runtime reads the store's lyrics".into());
            }
            let track_id = a
                .get("trackId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let lyrics = track_id.is_some().then(|| a.clone());
            let host = inner.borrow().host.clone();
            host.command(HostCommand::StoreLyrics { track_id, lyrics });
            Ok(Value::Null)
        }
        "plugin.settings" => {
            let name = str_of(a, "name").to_string();
            if who.acting()? != name {
                return Err(format!("EACCES: cannot set the settings of {name}"));
            }
            let tree = SettingsNode::from_json(a.get("tree").unwrap_or(&Value::Null));
            let mut i = inner.borrow_mut();
            i.rt(&name).settings = Some(tree);
            i.dirty = true;
            Ok(Value::Null)
        }
        // `LunaPlugin#enable/disable/reload/uninstall` from a plugin: the
        // same as the Plugins page's controls, applied after this call
        // returns. A plugin may uninstall only itself.
        "plugin.control" => {
            let name = str_of(a, "name").to_string();
            // Who asks, from the live frames.
            let from = who.caller.plugin();
            let i = inner.borrow();
            if i.record(&name).is_none() {
                return Err(format!("{name} is not installed"));
            }
            let msg = match str_of(a, "action") {
                "enable" => Msg::SetEnabled(name, true),
                "disable" => Msg::SetEnabled(name, false),
                "reload" => Msg::Reload(name),
                // `LunaPlugin#liveReload`, as the Plugins page's switch.
                "live_reload" => {
                    let on = a.get("on").and_then(Value::as_bool) == Some(true);
                    Msg::SetLiveReload(name, on)
                }
                "uninstall" if from == Some(name.as_str()) => Msg::Uninstall(name),
                "uninstall" => {
                    return Err(format!(
                        "a plugin can uninstall only itself; uninstall {name} on the Plugins page"
                    ));
                }
                other => return Err(format!("unknown plugin action {other}")),
            };
            let _ = i.tx.send(msg);
            Ok(Value::Null)
        }
        // A plugin registers `.native` code (node.js `loadNative`).
        "plugin.native" => {
            let plugin = who.acting()?;
            inner.borrow_mut().used(&plugin, Permission::NativeCode);
            Ok(Value::Null)
        }
        "plugin.uses_dom" => {
            let Some(name) = who.attributed() else {
                return Ok(Value::Null);
            };
            let mut i = inner.borrow_mut();
            if i.record(&name).is_some() && !i.rt(&name).uses_dom {
                i.rt(&name).uses_dom = true;
                if let Some(r) = i.record_mut(&name) {
                    r.uses_dom = true;
                }
                i.save_records();
                i.log(
                    Some(&name),
                    LogLevel::Info,
                    "Changes the app's look or adds controls (TIDAL page DOM/CSS)".into(),
                );
            }
            Ok(Value::Null)
        }
        // DOM bridge: the overlay dom.js built after plugin code changed the
        // document. Published only when it differs from the last one.
        "dom.overlay" => {
            let ov = DomOverlay::deserialize(a).map_err(|e| format!("overlay: {e}"))?;
            publish_overlay(inner, ov)
        }
        // A plugin reads a box after a change that can move boxes: wait for
        // the UI's tree laid out with it (on the frame that draws it, the
        // UI getting at least `ms` to start that frame; see `layout.rs`),
        // and hand it to the document to reconcile, as a browser lays out
        // on such a read.
        "dom.wait_layout" => {
            let floor = Duration::from_millis(a["ms"].as_u64().unwrap_or(64).min(250));
            let (cell, want, waiters) = {
                let i = inner.borrow();
                if i.laid_out >= i.boxes_version {
                    return Ok(Value::Null);
                }
                (
                    i.trees.clone(),
                    i.boxes_version,
                    i.interactive_waiters.clone(),
                )
            };
            let started = super::ui_stats::luna_enabled().then(Instant::now);
            let res = super::layout::wait(&cell, want, floor, Some(waiters.as_ref()));
            if let Some(started) = started {
                super::ui_stats::record_wait_layout(
                    started.elapsed(),
                    res.timed_out,
                    res.aborted_for_input,
                );
            }
            let Some(tree) = res.tree else {
                return Ok(Value::Null);
            };
            let mut i = inner.borrow_mut();
            i.laid_out = tree.laid_out;
            let wire = serde_json::to_value(tree.wire(i.sent_tree.as_deref()));
            i.sent_tree = wire.is_ok().then_some(tree);
            wire.map_err(|e| e.to_string())
        }
        // The question before an account write (see `writes.rs`): where this
        // plugin stands, and the user's answer.
        "account_write.state" => {
            let plugin = who.acting()?;
            let standing = inner.borrow().writes.standing(&plugin);
            Ok(json!(match standing {
                super::writes::Standing::Allowed => "allowed",
                super::writes::Standing::Denied => "denied",
                super::writes::Standing::Ask => "ask",
            }))
        }
        "account_write.answer" => {
            let plugin = who.acting()?;
            let allow = a["allow"].as_bool() == Some(true);
            let always = allow && a["always"].as_bool() == Some(true);
            let mut i = inner.borrow_mut();
            if i.record(&plugin).is_none() {
                return Err(format!("EACCES: unknown plugin {plugin}"));
            }
            if allow {
                i.writes.allow(&plugin, always);
                i.used(&plugin, Permission::AccountWrites);
                if always && let Some(r) = i.record_mut(&plugin) {
                    r.account_writes = true;
                    i.save_records();
                }
                i.log(
                    Some(&plugin),
                    LogLevel::Info,
                    if always {
                        "Allowed to change the account's playlists and favourites from now on"
                            .to_string()
                    } else {
                        "Allowed to change the account's playlists and favourites for a minute"
                            .to_string()
                    },
                );
            } else {
                i.writes.deny(&plugin);
                i.log(
                    Some(&plugin),
                    LogLevel::Info,
                    "Not allowed to change the account's playlists and favourites".to_string(),
                );
            }
            i.dirty = true;
            i.publish();
            Ok(Value::Null)
        }
        "context_menu.items" => {
            let items: Vec<ContextMenuItem> = a["items"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .map(|x| ContextMenuItem {
                            id: x["id"].as_u64().unwrap_or(0),
                            plugin: x["plugin"].as_str().map(str::to_string),
                            text: x["text"].as_str().unwrap_or_default().to_string(),
                            color: x["color"].as_str().map(|c| c.chars().take(64).collect()),
                            hidden: x["hidden"].as_bool() == Some(true),
                            disabled: x["disabled"].as_bool() == Some(true),
                            icon_svg: x["iconSvg"]
                                .as_str()
                                .or_else(|| x["icon_svg"].as_str())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.chars().take(16 * 1024).collect()),
                            progress: x["progress"]
                                .as_f64()
                                .filter(|p| p.is_finite())
                                .map(|p| (p as f32).clamp(0.0, 1.0)),
                        })
                        .collect()
                })
                .unwrap_or_default();
            #[cfg(feature = "demo")]
            super::plugrec::note_menu(&items);
            let mut i = inner.borrow_mut();
            i.context_menu = items;
            i.dirty = true;
            Ok(Value::Null)
        }
        "settings.custom_tabs" => {
            let tabs: Vec<super::CustomSettingsTab> = a["tabs"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .take(32)
                        .filter_map(|x| {
                            let id = x["id"].as_str()?.trim();
                            let label = x["label"].as_str()?.trim();
                            if id.is_empty() || label.is_empty() {
                                return None;
                            }
                            let tree = x
                                .get("tree")
                                .and_then(Value::as_array)
                                .map(|nodes| nodes.iter().map(SettingsNode::from_json).collect())
                                .unwrap_or_default();
                            Some(super::CustomSettingsTab {
                                id: id.chars().take(120).collect(),
                                label: label.chars().take(120).collect(),
                                plugin: x["plugin"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .chars()
                                    .take(120)
                                    .collect(),
                                tree,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut i = inner.borrow_mut();
            if i.custom_tabs != tabs {
                i.custom_tabs = tabs;
                i.dirty = true;
            }
            Ok(Value::Null)
        }
        "shortcuts.sync" => {
            let shortcuts: Vec<super::LunaShortcutInfo> = a["shortcuts"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .take(128)
                        .filter_map(|x| {
                            let id = x["id"].as_str()?.trim();
                            if id.is_empty() {
                                return None;
                            }
                            Some(super::LunaShortcutInfo {
                                id: id.chars().take(120).collect(),
                                plugin: x["plugin"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .chars()
                                    .take(120)
                                    .collect(),
                                label: x["label"]
                                    .as_str()
                                    .unwrap_or(id)
                                    .chars()
                                    .take(160)
                                    .collect(),
                                keys: x["keys"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .chars()
                                    .take(80)
                                    .collect(),
                                enabled: x["enabled"].as_bool().unwrap_or(true),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut i = inner.borrow_mut();
            if i.shortcuts != shortcuts {
                i.shortcuts = shortcuts;
                i.dirty = true;
            }
            Ok(Value::Null)
        }
        "net.dgram_send" => {
            let plugin = who.acting()?;
            {
                let mut i = inner.borrow_mut();
                if i.record(&plugin).is_none() {
                    return Err(format!("EACCES: unknown plugin {plugin}"));
                }
                i.used(&plugin, Permission::Network);
            }
            let host = a.get("host").and_then(Value::as_str).unwrap_or("127.0.0.1");
            let port = a
                .get("port")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .ok_or_else(|| "EINVAL: invalid UDP port".to_string())?;
            let limit = super::net::MAX_DGRAM_BYTES;
            let data = decode_b64_capped(
                str_of(a, "data"),
                limit,
                &format!("EMSGSIZE: UDP datagram exceeds {limit} bytes"),
                None,
            )?;
            let sent = super::net::dgram_send_loopback(host, port, &data)?;
            Ok(json!(sent))
        }
        "fetch.abort" => {
            super::fetch::abort(inner.borrow().id, str_of(a, "call"));
            Ok(Value::Null)
        }
        "fs" => {
            let plugin = who.acting()?;
            let (home, runtime) = {
                let mut i = inner.borrow_mut();
                if i.record(&plugin).is_none() {
                    return Err(format!("EACCES: unknown plugin {plugin}"));
                }
                if matches!(
                    str_of(a, "op"),
                    "read"
                        | "write"
                        | "mkdir"
                        | "remove"
                        | "rename"
                        | "copy"
                        | "truncate"
                        | "utimes"
                        | "chmod"
                ) {
                    i.used(&plugin, Permission::PluginFiles);
                }
                (i.storage.data_dir(&plugin), i.id)
            };
            super::fsops::fs_op_for(runtime, &plugin, &home, a)
        }
        "net.connect" => {
            let plugin = who.acting()?;
            let target = match (
                a.get("path").and_then(Value::as_str),
                a.get("port").and_then(Value::as_u64),
            ) {
                (Some(p), _) => Target::Ipc(p.to_string()),
                (None, Some(port)) => Target::Tcp {
                    host: a
                        .get("host")
                        .and_then(Value::as_str)
                        .unwrap_or("localhost")
                        .to_string(),
                    port: port as u16,
                },
                _ => return Err("EINVAL: connect needs a path or a port".into()),
            };
            let host = inner.borrow().host.clone();
            let req = match &target {
                Target::Ipc(path) => NetRequest::Ipc { path: path.clone() },
                Target::Tcp { host, port } => NetRequest::Tcp {
                    host: host.clone(),
                    port: *port,
                },
            };
            // Another program's pipe or socket (not Discord's): only after
            // the user allowed this plugin that path. "EASK" tells the shim
            // to ask (and wait for the answer) before it tries again.
            let pipe = match &target {
                Target::Ipc(path) if !super::net::is_discord_ipc_path(path) => {
                    let key = super::permits::pipe_key(path)?;
                    let access = super::Access::Pipe { path: key.clone() };
                    match inner.borrow().permits.standing(&plugin, &access) {
                        super::permits::Standing::Allowed => Some(key),
                        super::permits::Standing::Denied => return Err(denied(&access)),
                        super::permits::Standing::Ask => {
                            return Err(format!("EASK: {path} needs your permission"));
                        }
                    }
                }
                _ => None,
            };
            let target = match host.outbound(Some(&plugin), &req) {
                NetVerdict::Allow
                | NetVerdict::Respond { .. }
                | NetVerdict::AskOpenApi
                | NetVerdict::ReadStream => target,
                NetVerdict::Deny(why) | NetVerdict::Ask(why) => {
                    return Err(format!("ECONNREFUSED: {why}"));
                }
                NetVerdict::Redirect(path) if pipe.is_none() => Target::Ipc(path),
                NetVerdict::Redirect(_) => target,
            };
            let mut i = inner.borrow_mut();
            if i.record(&plugin).is_none() {
                return Err(format!("EACCES: unknown plugin {plugin}"));
            }
            i.used(
                &plugin,
                match &target {
                    Target::Ipc(_) if pipe.is_some() => Permission::ProgramPipes,
                    Target::Ipc(_) => Permission::LocalIpc,
                    Target::Tcp { .. } => Permission::Network,
                },
            );
            let tx = i.tx.clone();
            let h = i.net.connect(&plugin, target, pipe, move |ev| {
                let _ = tx.send(Msg::Net(ev));
            })?;
            Ok(json!(h))
        }
        "net.listen" => {
            let plugin = who.acting()?;
            let port = a.get("port").and_then(Value::as_u64).unwrap_or(0);
            let port = u16::try_from(port).map_err(|_| format!("ERR_SOCKET_BAD_PORT: {port}"))?;
            let host = inner.borrow().host.clone();
            match host.outbound(Some(&plugin), &NetRequest::Listen { port }) {
                NetVerdict::Allow
                | NetVerdict::Respond { .. }
                | NetVerdict::Redirect(_)
                | NetVerdict::AskOpenApi
                | NetVerdict::ReadStream => {}
                NetVerdict::Deny(why) | NetVerdict::Ask(why) => {
                    return Err(format!("EACCES: {why}"));
                }
            }
            let mut i = inner.borrow_mut();
            if i.record(&plugin).is_none() {
                return Err(format!("EACCES: unknown plugin {plugin}"));
            }
            i.used(&plugin, Permission::LocalServer);
            let tx = i.tx.clone();
            let h = i.net.listen(&plugin, port, move |ev| {
                let _ = tx.send(Msg::Net(ev));
            })?;
            i.listener_owners.insert(h, plugin);
            Ok(json!(h))
        }
        // What one of the plugin's requests was upgraded to (a WebSocket's
        // connection): a socket like those it opens itself.
        "net.adopt" => {
            let plugin = who.acting()?;
            let mut i = inner.borrow_mut();
            let stream = super::fetch::upgraded(i.id, &plugin, str_of(a, "token"))
                .ok_or("EPIPE: socket is closed")?;
            let tx = i.tx.clone();
            let h = i.net.take_over(&plugin, stream, move |ev| {
                let _ = tx.send(Msg::Net(ev));
            })?;
            Ok(json!(h))
        }
        // A plugin's own sockets only.
        "net.write" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let data = B64.decode(str_of(a, "data")).map_err(|e| e.to_string())?;
            let mut i = inner.borrow_mut();
            if !i.net.owned_by(handle, &plugin) {
                return Err("EPIPE: socket is closed".into());
            }
            i.net.write(handle, data, a["tell"] == json!(true))?;
            Ok(Value::Null)
        }
        "net.more" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let mut i = inner.borrow_mut();
            if i.net.owned_by(handle, &plugin) {
                let bytes = a["bytes"].as_u64().unwrap_or(0) as usize;
                i.net.more(handle, bytes);
            }
            Ok(Value::Null)
        }
        "net.end" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let mut i = inner.borrow_mut();
            if i.net.owned_by(handle, &plugin) {
                i.net.end(handle);
            }
            Ok(Value::Null)
        }
        "net.close" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let mut i = inner.borrow_mut();
            if i.net.owned_by(handle, &plugin) {
                i.net.close(handle);
                i.listener_owners.remove(&handle);
                i.listening_ports.remove(&handle);
            }
            Ok(Value::Null)
        }
        "local_playback.reply" => {
            if who.caller != Caller::Host {
                return Err("EACCES: local playback replies are internal".into());
            }
            let req_id = a.get("id").and_then(Value::as_u64).unwrap_or(0);
            let ok = a.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let data = a.get("data").cloned().unwrap_or(Value::Null);
            let pending = {
                let mut i = inner.borrow_mut();
                i.inflight_local_playback.remove(&req_id).map(|req| {
                    let allowed = i
                        .permits
                        .allowed(&req.plugin, &super::Access::LocalPlayback);
                    let ports: Vec<u16> = i
                        .listening_ports
                        .values()
                        .filter(|(owner, _)| owner == &req.plugin)
                        .map(|(_, port)| *port)
                        .collect();
                    (req, allowed, ports)
                })
            };
            if let Some((req, allowed, ports)) = pending {
                let result = if !allowed {
                    Err(denied(&super::Access::LocalPlayback))
                } else if !ok {
                    Err(data
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("plugin did not provide a local stream")
                        .to_string())
                } else {
                    parse_verified_local_stream(&data, req.quality, &ports)
                };
                let _ = req.reply.send(result);
            }
            Ok(Value::Null)
        }
        "ws.open" => {
            let plugin = who.acting()?;
            let raw_url = str_of(a, "url");
            let (parsed, host_name, port) = super::ws::parse_ws_target(raw_url)?;
            let protocols: Vec<String> = a
                .get("protocols")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let host = inner.borrow().host.clone();
            match host.outbound(
                Some(&plugin),
                &NetRequest::Tcp {
                    host: host_name,
                    port,
                },
            ) {
                NetVerdict::Allow
                | NetVerdict::Respond { .. }
                | NetVerdict::Redirect(_)
                | NetVerdict::AskOpenApi
                | NetVerdict::ReadStream => {}
                NetVerdict::Deny(why) | NetVerdict::Ask(why) => {
                    return Err(format!("ECONNREFUSED: {why}"));
                }
            }
            let mut i = inner.borrow_mut();
            if i.record(&plugin).is_none() {
                return Err(format!("EACCES: unknown plugin {plugin}"));
            }
            i.used(&plugin, Permission::Network);
            let tx = i.tx.clone();
            let h =
                i.ws.connect(&plugin, parsed.to_string(), protocols, move |ev| {
                    let _ = tx.send(Msg::Ws(ev));
                })?;
            Ok(json!(h))
        }
        "ws.send" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let i = inner.borrow();
            if !i.ws.owned_by(handle, &plugin) {
                return Err("EPIPE: WebSocket is closed".into());
            }
            if let Some(text) = a.get("text").and_then(Value::as_str) {
                i.ws.send_text(handle, text.to_string())?;
            } else if let Some(b64) = a.get("binary").and_then(Value::as_str) {
                let data = B64.decode(b64).map_err(|e| e.to_string())?;
                i.ws.send_binary(handle, data)?;
            } else {
                return Err("EINVAL: ws.send needs text or binary".into());
            }
            Ok(Value::Null)
        }
        "ws.close" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let code = a.get("code").and_then(Value::as_u64).map(|c| c as u16);
            let reason = str_of(a, "reason").to_string();
            let i = inner.borrow();
            if i.ws.owned_by(handle, &plugin) {
                i.ws.close(handle, code, reason);
            }
            Ok(Value::Null)
        }
        "child.spawn" | "child.spawnSync" => {
            child_spawn(inner, &who.acting()?, name == "child.spawnSync", a)
        }
        "fork.start" => fork_start(inner, &who.acting()?, a),
        "fork.send" | "fork.disconnect" | "fork.kill" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let i = inner.borrow();
            match name {
                "fork.send" => {
                    i.forks
                        .send(&plugin, handle, str_of(a, "data").to_string())?;
                    Ok(Value::Null)
                }
                "fork.disconnect" => {
                    i.forks.disconnect(&plugin, handle);
                    Ok(Value::Null)
                }
                _ => {
                    let signal = a["signal"].as_str().unwrap_or("SIGTERM");
                    Ok(json!(i.forks.kill(&plugin, handle, signal)))
                }
            }
        }
        "child.stdin" | "child.stdinEnd" | "child.kill" => {
            let plugin = who.acting()?;
            let handle = a["handle"].as_u64().unwrap_or(0) as u32;
            let mut i = inner.borrow_mut();
            if !i.children.owns(&plugin, handle) {
                return Err("EPIPE: the process has ended".into());
            }
            match name {
                "child.stdin" => {
                    let data = B64.decode(str_of(a, "data")).map_err(|e| e.to_string())?;
                    i.children.write(handle, data)?;
                    Ok(Value::Null)
                }
                "child.stdinEnd" => {
                    i.children.close_stdin(handle)?;
                    Ok(Value::Null)
                }
                _ => {
                    let signal = a["signal"].as_str().unwrap_or("SIGTERM");
                    Ok(json!(i.children.kill(handle, signal)))
                }
            }
        }
        other => Err(format!("Unknown operation {other}")),
    }
}

fn notifier(tx: Sender<Msg>) -> child::Notifier {
    Arc::new(move |ev| {
        let _ = tx.send(Msg::Child(ev));
    })
}

fn window_op(inner: &S, plugin: &str, name: &str, a: &Value) -> Result<Value, String> {
    let id = a["id"]
        .as_u64()
        .filter(|&n| n > 1 && n < 1 << 20)
        .ok_or("no window")? as u32;
    let mut i = inner.borrow_mut();
    match name {
        "window.create" => {
            let spec: super::page::WindowSpec =
                serde_json::from_value(a["spec"].clone()).map_err(|e| e.to_string())?;
            let tx = i.tx.clone();
            i.pages.create(plugin, id, spec, tx)?;
            i.host.changed();
        }
        "window.load" => {
            let preload = a["preload"]
                .as_str()
                .map(|src| (src.to_string(), str_of(a, "preloadFile").to_string()));
            i.pages.load(
                plugin,
                id,
                super::page::Load {
                    url: str_of(a, "url").to_string(),
                    html: str_of(a, "html").to_string(),
                    preload,
                },
            )?;
        }
        "window.set" => {
            i.pages.set(plugin, id, &a["spec"])?;
            i.host.changed();
        }
        "window.send" => i.pages.send(
            plugin,
            id,
            str_of(a, "channel").to_string(),
            str_of(a, "args").to_string(),
        )?,
        "window.eval" => i.pages.eval(
            plugin,
            id,
            a["op"].as_f64().unwrap_or(0.0),
            str_of(a, "code").to_string(),
        )?,
        "window.insert_css" => i.pages.insert_css(
            plugin,
            id,
            str_of(a, "cssId").to_string(),
            str_of(a, "css").to_string(),
        )?,
        "window.remove_css" => i
            .pages
            .remove_css(plugin, id, str_of(a, "cssId").to_string())?,
        "window.reply" => i.pages.reply(
            plugin,
            id,
            a["op"].as_f64().unwrap_or(0.0),
            a["ok"].as_bool().unwrap_or(false),
            str_of(a, "json").to_string(),
        )?,
        _ => {
            if i.pages.close(plugin, id) {
                i.host.changed();
            }
        }
    }
    Ok(Value::Null)
}

fn child_request(a: &Value) -> child::Request {
    let strings = |k: &str| -> Vec<String> {
        a[k].as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let env = a["env"].as_object().map(|m| {
        m.iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect()
    });
    let mut pipes = [true; 3];
    for (slot, v) in pipes
        .iter_mut()
        .zip(a["pipes"].as_array().into_iter().flatten())
    {
        *slot = v.as_bool().unwrap_or(true);
    }
    child::Request {
        runtime: super::RuntimeId::default(),
        plugin: String::new(),
        file: str_of(a, "file").to_string(),
        args: strings("args"),
        command: a["command"].as_str().map(String::from),
        shell: a["shell"].as_bool().unwrap_or(false),
        cwd: a["cwd"].as_str().map(String::from),
        env,
        pipes,
    }
}

/// `child_process`: start a program for a plugin. Asynchronously the plugin
/// gets a handle at once and everything else (a question to the user, the
/// start, its output, the end, errors) arrives as events; synchronously only
/// programs already allowed run, and the call waits for the end.
/// `plugin` is the acting plugin, checked against the live frames: a plugin
/// cannot run programs (or use another's allowed list) under another name.
fn child_spawn(inner: &S, plugin: &str, sync: bool, a: &Value) -> Result<Value, String> {
    if sync {
        let spec = sync_program(inner, plugin, a)?;
        let watchdog = inner.borrow().cfg.watchdog;
        let wanted = Duration::from_millis(a["timeout"].as_u64().unwrap_or(3000).max(1));
        let room = watchdog
            .saturating_sub(Duration::from_millis(1500))
            .max(Duration::from_millis(500));
        let max = a["maxBuffer"].as_u64().unwrap_or(1 << 20).min(32 << 20) as usize;
        let input = match a["input"].as_str() {
            Some(s) => Some(B64.decode(s).map_err(|e| e.to_string())?),
            None => None,
        };
        let r = child::run_sync(&spec, input, wanted.min(room), max);
        return Ok(json!({
            "pid": r.pid,
            "status": r.status,
            "signal": r.signal,
            "stdout": B64.encode(&r.stdout),
            "stderr": B64.encode(&r.stderr),
            "error": r.error,
        }));
    }
    let (plugin, notify, prepared) = prepare_program(inner, plugin, a)?;
    let mut i = inner.borrow_mut();
    i.used(&plugin, Permission::RunPrograms);
    let allowed_for = |i: &Inner, program: &str| {
        i.record(&plugin)
            .is_some_and(|r| r.programs.iter().any(|x| child::same_program(x, program)))
    };
    let result = match prepared {
        Err(e) => Ok(json!(i.children.reject(&notify, &e))),
        Ok(p) => {
            let allowed = allowed_for(&i, &p.program);
            let (handle, _) = i.children.submit(&plugin, p, allowed, &notify);
            Ok(json!(handle))
        }
    };
    i.dirty = true;
    i.publish();
    result
}

/// `child_process.fork`: the module the plugin named, read through its own
/// `fs`, starts as a forked process ([`super::fork`]) acting as the plugin.
fn fork_start(inner: &S, plugin: &str, a: &Value) -> Result<Value, String> {
    let (home, limit, tx) = {
        let mut i = inner.borrow_mut();
        if i.record(plugin).is_none() {
            return Err(format!("EACCES: unknown plugin {plugin}"));
        }
        i.used(plugin, Permission::PluginFiles);
        (i.storage.data_dir(plugin), i.cfg.memory_limit, i.tx.clone())
    };
    let file = str_of(a, "path").to_string();
    let runtime = inner.borrow().id;
    let bytes = super::fsops::read_bytes(runtime, plugin, &home, &file)
        .map_err(|e| format!("MODULE_NOT_FOUND: Cannot find module '{file}' ({e})"))?;
    if bytes.len() > MAX_CODE {
        return Err("E2BIG: the module is too large".into());
    }
    let code = String::from_utf8(bytes).map_err(|_| "EINVAL: the module is not UTF-8 text")?;
    let strings = |k: &str| -> Vec<String> {
        a[k].as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let spawn = super::fork::Spawn {
        plugin: plugin.to_string(),
        runtime,
        file,
        code,
        args: strings("args"),
        exec_argv: strings("execArgv"),
        env: a.get("env").filter(|e| e.is_object()).cloned(),
        cwd: a["cwd"]
            .as_str()
            .map_or_else(|| home.to_string_lossy().into_owned(), String::from),
        pipes: [
            a["stdout"].as_bool() == Some(true),
            a["stderr"].as_bool() == Some(true),
        ],
        serialization: str_of(a, "serialization").to_string(),
        ipc: true,
        memory_limit: limit,
        home,
    };
    let handle = inner.borrow_mut().forks.start(spawn, tx)?;
    Ok(json!(handle))
}

/// What `child_process` asked to run, resolved for the acting `plugin`:
/// the plugin, where its program's events go, and the program or why it
/// cannot start.
type PreparedProgram = (String, child::Notifier, Result<child::Prepared, String>);

fn prepare_program(inner: &S, plugin: &str, a: &Value) -> Result<PreparedProgram, String> {
    let plugin = plugin.to_string();
    let (data_dir, tx) = {
        let i = inner.borrow();
        if i.record(&plugin).is_none() {
            return Err(format!("EACCES: unknown plugin {plugin}"));
        }
        (i.storage.data_dir(&plugin), i.tx.clone())
    };
    let _ = std::fs::create_dir_all(&data_dir);
    let mut request = child_request(a);
    request.plugin = plugin.clone();
    request.runtime = inner.borrow().id;
    let prepared = child::prepare(&request, &data_dir);
    Ok((plugin, notifier(tx), prepared))
}

/// A synchronous run (`spawnSync`, `execSync`): only a program the user
/// allowed for good, or once for this call, may run, since nobody can be
/// asked while the caller waits; otherwise the question is filed for the
/// next call. The program to run.
fn sync_program(inner: &S, plugin: &str, a: &Value) -> Result<child::Spec, String> {
    let (plugin, _, prepared) = prepare_program(inner, plugin, a)?;
    let mut i = inner.borrow_mut();
    i.used(&plugin, Permission::RunPrograms);
    let p = prepared?;
    if p.shell {
        return Err(
            "EACCES: this command needs a shell. Plugins can start those only with the asynchronous exec/spawn, where the user can be asked".into(),
        );
    }
    let allowed = i.record(&plugin).is_some_and(|r| {
        r.programs
            .iter()
            .any(|x| child::same_program(x, &p.program))
    }) && p.remember;
    if !allowed && !i.children.take_once(&plugin, &p.program) {
        i.children.ask_for_later(&plugin, &p);
        i.sync_program_asks.insert(plugin.clone());
        i.dirty = true;
        i.publish();
        return Err(format!(
            "EACCES: {} is not allowed yet. The user was asked: call again after they answered",
            p.name
        ));
    }
    Ok(p.spec)
}

fn url_parts(u: &url::Url) -> Value {
    let host = u.host_str().unwrap_or_default();
    let port = u.port().map(|p| p.to_string()).unwrap_or_default();
    json!({
        "href": u.as_str(),
        "origin": if u.scheme() == "file" {
            "file://".to_string()
        } else {
            u.origin().ascii_serialization()
        },
        "protocol": format!("{}:", u.scheme()),
        "username": u.username(),
        "password": u.password().unwrap_or_default(),
        "host": if port.is_empty() { host.to_string() } else { format!("{host}:{port}") },
        "hostname": host,
        "port": port,
        "pathname": u.path(),
        "search": u.query().map(|q| format!("?{q}")).unwrap_or_default(),
        "hash": u.fragment().map(|f| format!("#{f}")).unwrap_or_default(),
    })
}

fn hash(alg: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    use sha2::Digest;
    Ok(match alg {
        "md5" => md5::Md5::digest(data).to_vec(),
        "sha1" => sha1::Sha1::digest(data).to_vec(),
        "sha224" => sha2::Sha224::digest(data).to_vec(),
        "sha256" => sha2::Sha256::digest(data).to_vec(),
        "sha384" => sha2::Sha384::digest(data).to_vec(),
        "sha512" => sha2::Sha512::digest(data).to_vec(),
        other => return Err(format!("Digest method not supported: {other}")),
    })
}

fn hmac(alg: &str, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    use hmac::{Hmac, Mac};
    macro_rules! run {
        ($d:ty) => {{
            let mut m = <Hmac<$d> as Mac>::new_from_slice(key).map_err(|e| e.to_string())?;
            m.update(data);
            m.finalize().into_bytes().to_vec()
        }};
    }
    Ok(match alg {
        "md5" => run!(md5::Md5),
        "sha1" => run!(sha1::Sha1),
        "sha224" => run!(sha2::Sha224),
        "sha256" => run!(sha2::Sha256),
        "sha384" => run!(sha2::Sha384),
        "sha512" => run!(sha2::Sha512),
        other => return Err(format!("Digest method not supported: {other}")),
    })
}

/// The ops that need a permission the user gives ([`super::permits`]).
fn gated(name: &str) -> Option<super::Access> {
    match name {
        "host.credentials" => Some(super::Access::Credentials),
        "audio.save" | "audio.open" | "audio.read" => Some(super::Access::SaveAudio),
        _ => None,
    }
}

/// The error a plugin gets for something the user did not allow.
fn denied(access: &super::Access) -> String {
    format!(
        "EACCES: you did not allow this plugin to {}",
        access.log_name()
    )
}

/// `L.permit(...)`: where the plugin stands for a permission. Allowed and
/// denied answer at once; otherwise the question is put to the user and
/// the op settles with the answer (see [`Msg::PermissionAnswer`]).
fn permit(inner: &S, who: &Who, arg: &str, id: f64) {
    let a: Value = super::text::from_script(arg).unwrap_or(Value::Null);
    let tx = inner.borrow().tx.clone();
    let settle = |ok: bool, value: Value| {
        let _ = tx.send(Msg::OpDone {
            id,
            ok,
            json: value.to_string(),
        });
    };
    let plugin = match who.acting() {
        Ok(p) => p,
        Err(e) => return settle(false, json!(e)),
    };
    let (access, detail) = match str_of(&a, "kind") {
        "credentials" => (super::Access::Credentials, None),
        "save_audio" => (super::Access::SaveAudio, None),
        "open_api" => (super::Access::OpenApi, None),
        "local_playback" => (super::Access::LocalPlayback, None),
        "global_shortcuts" => {
            if !super::hotkeys::SUPPORTED {
                return settle(
                    false,
                    json!("ENOTSUP: system-wide shortcuts are not available on this system"),
                );
            }
            let accelerator: String = str_of(&a, "accelerator").chars().take(100).collect();
            (
                super::Access::GlobalShortcuts,
                Some(accelerator).filter(|s| !s.is_empty()),
            )
        }
        "pipe" => match super::permits::pipe_key(str_of(&a, "path")) {
            Ok(path) => (super::Access::Pipe { path }, None),
            Err(e) => return settle(false, json!(e)),
        },
        other => return settle(false, json!(format!("EINVAL: no permission {other}"))),
    };
    let mut i = inner.borrow_mut();
    if i.record(&plugin).is_none() {
        return settle(false, json!(format!("EACCES: unknown plugin {plugin}")));
    }
    match i.permits.ask(&plugin, access.clone(), detail, id) {
        super::permits::Standing::Allowed => {
            // Its calls run on worker threads, which do not see the record.
            if matches!(access, super::Access::OpenApi | super::Access::SaveAudio) {
                i.used(&plugin, access.permission());
            }
            settle(true, json!(true))
        }
        super::permits::Standing::Denied => settle(false, json!(denied(&access))),
        super::permits::Standing::Ask => {
            i.dirty = true;
            i.publish();
        }
    }
}

fn op_async(inner: &S, who: Who, name: String, arg: String, id: f64) {
    if name == "permit" {
        return permit(inner, &who, &arg, id);
    }
    // The runtime checks the permission itself, whatever the shim did.
    if let Some(access) = gated(&name) {
        let allowed = {
            let mut i = inner.borrow_mut();
            match who.acting() {
                Ok(p) if i.permits.allowed(&p, &access) => {
                    i.used(&p, access.permission());
                    true
                }
                _ => false,
            }
        };
        if !allowed {
            let _ = inner.borrow().tx.send(Msg::OpDone {
                id,
                ok: false,
                json: json!(denied(&access)).to_string(),
            });
            return;
        }
    }
    let lookup = name.starts_with("host.");
    let mut a: Value = super::text::from_script(&arg).unwrap_or(Value::Null);
    // The host's outbound policy hears who asks from the live frames.
    let plugin = who.attributed();
    if let Some(o) = a.as_object_mut() {
        o.insert("plugin".into(), json!(plugin));
    }
    // Depth estimation has a thread of its own (it runs for a second or
    // more, which the request pools must not wait behind).
    if name.starts_with("depth.") {
        let tx = inner.borrow().tx.clone();
        let runtime = inner.borrow().id;
        super::depth::submit(&name, a, runtime, plugin, move |r| {
            let (ok, json) = match r {
                Ok(v) => (true, v.to_string()),
                Err(e) => (false, json!(e).to_string()),
            };
            let _ = tx.send(Msg::OpDone { id, ok, json });
        });
        return;
    }
    // The next piece of a body still arriving, whenever it comes.
    if name == "fetch.more" {
        let tx = inner.borrow().tx.clone();
        let runtime = inner.borrow().id;
        super::fetch::more(runtime, str_of(&a, "token"), move |r| {
            let (ok, json) = match r {
                Ok(more) => (true, json!(more).to_string()),
                Err(e) => (false, json!(e).to_string()),
            };
            let _ = tx.send(Msg::OpDone { id, ok, json });
        });
        return;
    }
    let (tx, host, http, grants, runtime) = {
        let mut i = inner.borrow_mut();
        let http = match name.as_str() {
            "fetch" => {
                if let Some(p) = &plugin {
                    i.used(p, Permission::Network);
                }
                Some(FetchCtx {
                    client: i.plugin_http(),
                    spool: i.storage.spool_dir(),
                    call: super::fetch::open(i.id, str_of(&a, "call")),
                })
            }
            "fetch.rest" => Some(FetchCtx {
                client: i.plugin_http(),
                spool: i.storage.spool_dir(),
                call: super::fetch::CallGuard::default(),
            }),
            _ => None,
        };
        let grants = Grants {
            writes: i.writes.clone(),
            permits: i.permits.clone(),
            file_dialog_open: i.file_dialog_open.clone(),
        };
        (i.tx.clone(), i.host.clone(), http, grants, i.id)
    };
    // TIDAL lookups (with the user's session) and everything else (fetch)
    // each run on a small pool, a few per plugin at a time; the rest wait
    // their turn instead of starting a thread each.
    let owner = plugin.clone().unwrap_or_default();
    let job = move || {
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
            op_async_run(&name, &a, &*host, http, &grants, runtime)
        }))
        .unwrap_or_else(|_| Err(format!("{name} panicked")));
        let (ok, json) = match r {
            Ok(v) => (true, v.to_string()),
            Err(e) => (false, json!(e).to_string()),
        };
        let _ = tx.send(Msg::OpDone { id, ok, json });
    };
    let spawned = {
        let i = inner.borrow();
        if lookup {
            i.lookups.submit(&owner, job)
        } else {
            i.requests.submit(&owner, job)
        }
    };
    if let Err(e) = spawned {
        let _ = inner.borrow().tx.send(Msg::OpDone {
            id,
            ok: false,
            json: json!(e.to_string()).to_string(),
        });
    }
}

/// `dialog.showOpenDialog` / `showSaveDialog` for a plugin: the host's
/// native dialog, and the pick becomes reachable to that plugin's `fs`.
/// A second dialog asked for in the same runtime while one is open is
/// answered as cancelled instead of stacking windows.
fn file_dialog(
    a: &Value,
    host: &dyn LunaHost,
    runtime: super::RuntimeId,
    dialog_open: &std::sync::atomic::AtomicBool,
) -> Result<Value, String> {
    use std::sync::atomic::Ordering;
    let save = str_of(a, "kind") == "save";
    let properties: Vec<&str> = a["properties"]
        .as_array()
        .map(|p| p.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let text = |key: &str| {
        a.get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(300).collect::<String>())
    };
    let filters = a["filters"]
        .as_array()
        .map(|list| {
            list.iter()
                .take(20)
                .map(|f| {
                    let extensions = f["extensions"]
                        .as_array()
                        .map(|e| {
                            e.iter()
                                .filter_map(Value::as_str)
                                .take(50)
                                .map(|x| x.trim_start_matches('.').to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    (
                        f["name"].as_str().unwrap_or_default().to_string(),
                        extensions,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let has_content = save
        && (a.get("contentBase64").and_then(Value::as_str).is_some()
            || a.get("content").and_then(Value::as_str).is_some());
    if save {
        if let Some(b64) = a.get("contentBase64").and_then(Value::as_str)
            && b64.len() > max_b64_len(MAX_SAVE_BYTES)
        {
            return Err("File content exceeds maximum save size".into());
        }
        if let Some(s) = a.get("content").and_then(Value::as_str)
            && s.len() > MAX_SAVE_BYTES
        {
            return Err("File content exceeds maximum save size".into());
        }
    }
    let default_path = if has_content {
        text("defaultPath").and_then(|raw| sanitize_save_basename(&raw))
    } else {
        text("defaultPath")
    };
    let request = super::host::FileDialogRequest {
        save,
        title: text("title"),
        default_path,
        filters,
        directory: !save && properties.contains(&"openDirectory"),
        multiple: !save && properties.contains(&"multiSelections"),
    };
    let plugin = a.get("plugin").and_then(Value::as_str);
    let key = if save { "filePath" } else { "filePaths" };
    let cancelled = || {
        let mut r = json!({ "canceled": true });
        r[key] = if save { json!("") } else { json!([]) };
        r
    };
    if dialog_open.swap(true, Ordering::AcqRel) {
        return Ok(cancelled());
    }
    let picked = std::panic::catch_unwind(AssertUnwindSafe(|| host.file_dialog(plugin, &request)));
    dialog_open.store(false, Ordering::Release);
    let Some(paths) = picked.ok().flatten().filter(|p| !p.is_empty()) else {
        return Ok(cancelled());
    };
    if let Some(plugin) = plugin {
        for path in &paths {
            super::fsops::grant(runtime, plugin, path, request.directory);
        }
    }
    // `downloadObject` / `<a download>`: content the plugin gave is written to
    // the picked file by the app, so the plugin needs no file access for it.
    if save {
        let payload: Option<Vec<u8>> =
            if let Some(b64) = a.get("contentBase64").and_then(Value::as_str) {
                Some(decode_b64_capped(
                    b64,
                    MAX_SAVE_BYTES,
                    "File content exceeds maximum save size",
                    Some("Invalid contentBase64"),
                )?)
            } else if let Some(s) = a.get("content").and_then(Value::as_str) {
                if s.len() > MAX_SAVE_BYTES {
                    return Err("File content exceeds maximum save size".into());
                }
                Some(s.as_bytes().to_vec())
            } else {
                None
            };
        if let Some(bytes) = payload {
            let target = &paths[0];
            let tmp = target.with_extension("tidalfast-part");
            std::fs::write(&tmp, bytes)
                .and_then(|()| std::fs::rename(&tmp, target))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("Could not write {}: {e}", target.display())
                })?;
        }
    }
    let shown: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if save {
        return Ok(json!({ "canceled": false, "filePath": shown[0] }));
    }
    if a.get("readFiles").and_then(Value::as_bool) == Some(true) {
        const MAX_PICKED_BYTES: u64 = 64 * 1024 * 1024;
        const MAX_TOTAL_PICKED_BYTES: u64 = 64 * 1024 * 1024;
        let mut total_bytes: u64 = 0;
        let mut files = Vec::with_capacity(paths.len());
        for path in &paths {
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            if !meta.is_file()
                || meta.len() > MAX_PICKED_BYTES
                || total_bytes.saturating_add(meta.len()) > MAX_TOTAL_PICKED_BYTES
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let len = bytes.len() as u64;
            if len > MAX_PICKED_BYTES || total_bytes.saturating_add(len) > MAX_TOTAL_PICKED_BYTES {
                continue;
            }
            total_bytes = total_bytes.saturating_add(len);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mime = mime_for_extension(
                path.extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default(),
            );
            let last_modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            files.push(json!({
                "name": name,
                "type": mime,
                "size": bytes.len(),
                "lastModified": last_modified,
                "data": B64.encode(&bytes),
            }));
        }
        return Ok(json!({ "canceled": false, "filePaths": shown, "files": files }));
    }
    Ok(json!({ "canceled": false, "filePaths": shown }))
}

fn mime_for_extension(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "css" => "text/css",
        "txt" | "lrc" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" | "mp4a" => "audio/mp4",
        "aac" => "audio/aac",
        "opus" => "audio/opus",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// What a `fetch` takes from its runtime: the client and where a large body
/// goes.
struct FetchCtx {
    client: Result<Arc<super::fetch::Http>, String>,
    spool: std::path::PathBuf,
    call: super::fetch::CallGuard,
}

/// What the user allowed, as the worker threads check it.
struct Grants {
    writes: Arc<super::writes::Grants>,
    permits: Arc<super::permits::Permits>,
    file_dialog_open: Arc<std::sync::atomic::AtomicBool>,
}

/// An asynchronous op on a worker thread, for a plugin of `runtime`.
fn op_async_run(
    name: &str,
    a: &Value,
    host: &dyn LunaHost,
    http: Option<FetchCtx>,
    grants: &Grants,
    runtime: super::RuntimeId,
) -> Result<Value, String> {
    let id = str_of(a, "id");
    match name {
        "fetch" => {
            let plugin = a.get("plugin").and_then(Value::as_str);
            // Every hop, the first and each redirect, is asked about.
            let ask = |method: &str, url: &str, headers: &serde_json::Map<String, Value>, body| {
                let request = NetRequest::Fetch {
                    method: method.to_ascii_uppercase(),
                    url: url.to_string(),
                    headers: headers.clone(),
                    body,
                };
                match host.outbound(plugin, &request) {
                    // A write to the account: only for a plugin the user
                    // said yes to (its shim `fetch` asked before sending).
                    NetVerdict::Ask(what) => match plugin.map(|p| grants.writes.standing(p)) {
                        Some(super::writes::Standing::Allowed) => {
                            host.account_write(plugin, &request)
                        }
                        _ => NetVerdict::Deny(format!("you did not allow this plugin to {what}")),
                    },
                    // TIDAL's API as the account: asked by the shim's `fetch`,
                    // checked here whatever the shim did.
                    NetVerdict::AskOpenApi => {
                        let access = super::Access::OpenApi;
                        if plugin.is_some_and(|p| grants.permits.allowed(p, &access)) {
                            host.open_api_call(plugin, &request)
                        } else {
                            NetVerdict::Deny(denied(&access))
                        }
                    }
                    // A stream's format is any plugin's; the stream itself
                    // only a plugin the user allowed to save audio.
                    NetVerdict::ReadStream => {
                        let access = super::Access::SaveAudio;
                        let whole = plugin.is_some_and(|p| grants.permits.allowed(p, &access));
                        host.stream_read(plugin, &request, whole)
                    }
                    verdict => verdict,
                }
            };
            let http = http.ok_or("no http client")?;
            super::fetch::fetch(&*http.client?, a, &ask, runtime, &http.call)
        }
        // The rest of a body that was still arriving, once it is here.
        "fetch.rest" => {
            let http = http.ok_or("no http client")?;
            Ok(
                match super::fetch::rest(runtime, str_of(a, "token"), &http.spool)? {
                    super::downloads::Body::Memory(body) => json!({ "body": B64.encode(body) }),
                    super::downloads::Body::File { token, size } => {
                        json!({ "file": token, "size": size })
                    }
                },
            )
        }
        // `dns.lookup` of a name: asked like a connection to it, then the
        // system resolver answers.
        "dns" => {
            let plugin = a.get("plugin").and_then(Value::as_str);
            let name = str_of(a, "host").trim_end_matches('.').to_string();
            if name.is_empty() || name.len() > 253 {
                return Err(format!("ENOTFOUND: {name}"));
            }
            if let NetVerdict::Deny(why) = host.outbound(
                plugin,
                &NetRequest::Tcp {
                    host: name.clone(),
                    port: 0,
                },
            ) {
                return Err(format!("EACCES: {why}"));
            }
            use std::net::ToSocketAddrs;
            let mut seen = std::collections::HashSet::new();
            let list: Vec<Value> = (name.as_str(), 0u16)
                .to_socket_addrs()
                .map_err(|_| format!("ENOTFOUND: {name}"))?
                .filter(|sa| seen.insert(sa.ip()))
                .map(|sa| json!({ "address": sa.ip().to_string(), "family": if sa.is_ipv4() { 4 } else { 6 } }))
                .collect();
            Ok(Value::Array(list))
        }
        // `dns.resolveMx`, `resolveTxt`, `reverse`, ...: the host asks a
        // DNS server for the record (plugins have no UDP of their own). The
        // question is asked like a connection to the name, or, with servers
        // the plugin chose, to each of them.
        "dns.query" => {
            use super::dnsq;
            let plugin = a.get("plugin").and_then(Value::as_str);
            let mut name = str_of(a, "name").trim_end_matches('.').to_string();
            // `reverse`: the name is an address, asked as its arpa name.
            if a.get("reverse").and_then(Value::as_bool) == Some(true) {
                let ip: std::net::IpAddr = name
                    .parse()
                    .map_err(|_| format!("EINVAL: not an address: {name}"))?;
                name = dnsq::reverse_name(ip);
            }
            let about = a
                .get("host")
                .and_then(Value::as_str)
                .unwrap_or(&name)
                .to_string();
            let qtype = dnsq::qtype_of(str_of(a, "type"))
                .ok_or_else(|| format!("EBADQUERY: unknown record type {}", str_of(a, "type")))?;
            let mut servers = Vec::new();
            for s in a
                .get("servers")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                servers.push(
                    s.as_str()
                        .and_then(dnsq::parse_server)
                        .ok_or_else(|| format!("EBADQUERY: not a DNS server: {s}"))?,
                );
            }
            let asks: Vec<NetRequest> = if servers.is_empty() {
                vec![NetRequest::Tcp {
                    host: about,
                    port: 0,
                }]
            } else {
                servers
                    .iter()
                    .map(|s| NetRequest::Tcp {
                        host: s.ip().to_string(),
                        port: s.port(),
                    })
                    .collect()
            };
            for ask in &asks {
                if let NetVerdict::Deny(why) = host.outbound(plugin, ask) {
                    return Err(format!("EACCES: {why}"));
                }
            }
            if servers.is_empty() {
                servers = dnsq::system_servers();
            }
            match dnsq::resolve(&servers, &name, qtype) {
                Ok(records) => Ok(Value::Array(records)),
                Err(e) => Err(format!("{}: {name}", e.code())),
            }
        }
        "host.track" if a.get("type").and_then(Value::as_str) == Some("video") => {
            Ok(host.video(id).unwrap_or(Value::Null))
        }
        "host.track" => Ok(host.track(id).unwrap_or(Value::Null)),
        "host.album" => Ok(host.album(id).unwrap_or(Value::Null)),
        "host.artist" => Ok(host.artist(id).unwrap_or(Value::Null)),
        "host.playlist" => Ok(host.playlist(id).unwrap_or(Value::Null)),
        "host.album_items" => Ok(Value::Array(host.album_items(id))),
        "host.playlist_items" => Ok(Value::Array(host.playlist_items(id))),
        "host.mix_items" => Ok(Value::Array(host.mix_items(id))),
        "host.track_mix" => Ok(host.track_mix(id).map(Value::String).unwrap_or(Value::Null)),
        "host.lyrics" => Ok(host.lyrics(id).unwrap_or(Value::Null)),
        "host.isrc" => Ok(host
            .track_by_isrc(str_of(a, "isrc"))
            .map(Value::String)
            .unwrap_or(Value::Null)),
        "host.isrc_tracks" => Ok(Value::Array(host.tracks_by_isrc(str_of(a, "isrc")))),
        "file_dialog" => file_dialog(a, host, runtime, &grants.file_dialog_open),
        // The TIDAL sign-in, for a plugin the user allowed (`op_async`
        // checked): the current token, never logged, and hidden from log
        // lines from now on.
        "host.credentials" => {
            let plugin = a.get("plugin").and_then(Value::as_str);
            let c = host
                .credentials(plugin)
                .ok_or("You are not signed in to TIDAL")?;
            if let Some(token) = c.get("token").and_then(Value::as_str) {
                super::permits::note_secret(token);
            }
            Ok(c)
        }
        // TIDAL audio, for a plugin the user allowed (`op_async` checked).
        "audio.open" => {
            let plugin = a.get("plugin").and_then(Value::as_str).ok_or("EACCES")?;
            let source =
                host.audio_source(Some(plugin), id, a.get("quality").and_then(Value::as_str))?;
            let info = json!({
                "mimeType": source.mime,
                "codec": source.codec,
                "extension": source.extension,
            });
            let handle = super::audio::open_stream(runtime, plugin, source)?;
            let mut info = info;
            info["handle"] = json!(handle);
            Ok(info)
        }
        "audio.read" => {
            use base64::Engine;
            let plugin = a.get("plugin").and_then(Value::as_str).ok_or("EACCES")?;
            let handle = a["handle"].as_u64().unwrap_or_default() as u32;
            Ok(match super::audio::read(runtime, plugin, handle)? {
                Some(bytes) => json!(base64::engine::general_purpose::STANDARD.encode(bytes)),
                None => Value::Null,
            })
        }
        "audio.save" => audio_save(a, host, runtime, &grants.file_dialog_open),
        "audio.decode" => audio_decode(a),
        // A `fetchMediaItemStream` consumed only by sinks that drop every
        // chunk (node.js's `AudioStream`, a CDN warm-up after a stall): the
        // song's stream read to its end and dropped here. Nothing reaches
        // the plugin or a file, so it needs no permission (TIDAL fetches it
        // silently too).
        "audio.void" => {
            let plugin = a.get("plugin").and_then(Value::as_str).ok_or("EACCES")?;
            let source =
                host.audio_source(Some(plugin), id, a.get("quality").and_then(Value::as_str))?;
            Ok(json!(super::audio::drain(runtime, plugin, source)?))
        }
        "host.playback_info" => {
            let quality = a.get("quality").and_then(Value::as_str);
            let plugin = a.get("plugin").and_then(Value::as_str);
            if let Some(plugin_name) = plugin
                && !id.is_empty()
                && id.chars().all(|c| c.is_ascii_digit())
                && grants
                    .permits
                    .allowed(plugin_name, &super::Access::SaveAudio)
            {
                let q = quality
                    .filter(|q| q.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
                    .unwrap_or("LOSSLESS");
                let url = format!(
                    "https://desktop.tidal.com/v1/tracks/{id}/playbackinfo?audioquality={q}&playbackmode=STREAM&assetpresentation=FULL"
                );
                let req = NetRequest::Fetch {
                    method: "GET".into(),
                    url,
                    headers: [(
                        "Authorization".into(),
                        Value::String("Bearer tidalfast-account".into()),
                    )]
                    .into_iter()
                    .collect(),
                    body: None,
                };
                if let NetVerdict::Respond {
                    status: 200..=299,
                    body,
                    ..
                } = host.stream_read(Some(plugin_name), &req, true)
                    && let Ok(val) = serde_json::from_slice::<Value>(&body)
                    && !val.is_null()
                {
                    return Ok(val);
                }
            }
            Ok(host.playback_info(id, quality).unwrap_or(Value::Null))
        }
        "host.video_playback_info" => Ok(host
            .video_playback_info(id, a.get("quality").and_then(Value::as_str))
            .unwrap_or(Value::Null)),
        other => Err(format!("Unknown operation {other}")),
    }
}

/// `MediaItem.download(path, quality)` for a plugin the user allowed to
/// save TIDAL audio: the file goes where the user picked for this plugin in
/// a file dialog; elsewhere the user is asked for a folder first (once for
/// each folder the plugin names).
fn audio_save(
    a: &Value,
    host: &dyn LunaHost,
    runtime: super::RuntimeId,
    dialog_open: &std::sync::atomic::AtomicBool,
) -> Result<Value, String> {
    let plugin = a.get("plugin").and_then(Value::as_str).ok_or("EACCES")?;
    let id = str_of(a, "id");
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("EINVAL: not a track id: {id}"));
    }
    let wanted = str_of(a, "path");
    let source = host.audio_source(Some(plugin), id, a.get("quality").and_then(Value::as_str))?;
    let picked = super::fsops::granted_for(runtime, plugin, wanted);
    let was_picked = picked.is_some();
    let target = match picked {
        Some(path) => path,
        None => {
            let wanted = std::path::Path::new(wanted);
            let name = wanted
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| id.to_string());
            let asked = wanted
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let folder = match super::audio::redirect(runtime, plugin, &asked) {
                Some(folder) => folder,
                None => {
                    let picked = file_dialog(
                        &json!({
                            "plugin": plugin,
                            "kind": "open",
                            "defaultPath": asked.to_string_lossy(),
                            "properties": ["openDirectory", "createDirectory"],
                        }),
                        host,
                        runtime,
                        dialog_open,
                    )?;
                    let folder = picked["filePaths"][0]
                        .as_str()
                        .map(std::path::PathBuf::from)
                        .ok_or("ECANCELED: no folder was chosen")?;
                    super::audio::remember_redirect(runtime, plugin, &asked, &folder);
                    folder
                }
            };
            folder.join(super::audio::safe_name(&name))
        }
    };
    let target = super::audio::with_extension(&target, &source);
    // Luna downloads nothing when the file is already there.
    if target.exists() {
        super::fsops::alias(runtime, plugin, wanted, &target);
        return Ok(json!({ "path": target.to_string_lossy() }));
    }
    if let Some(parent) = target.parent()
        && !parent.exists()
        && super::fsops::granted_for(runtime, plugin, &parent.to_string_lossy()).is_some()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("EIO: {e}"))?;
    }
    // The tags Luna writes into the file (`flacTags()`), and its cover.
    let tags = a
        .get("comments")
        .and_then(Value::as_array)
        .map(|list| super::audio::FlacTags {
            comments: list
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            cover: a
                .get("cover")
                .and_then(Value::as_str)
                .and_then(|c| B64.decode(c).ok()),
        });
    super::audio::save(runtime, plugin, id, source, &target, tags.as_ref())?;
    // The file the user picked, with the stream's extension.
    if was_picked && super::fsops::granted_for(runtime, plugin, &target.to_string_lossy()).is_none()
    {
        super::fsops::grant(runtime, plugin, &target, false);
    }
    // The plugin goes on naming the file by the path it gave (a program it
    // hands it to, its own `fs`): that path is this file.
    super::fsops::alias(runtime, plugin, wanted, &target);
    Ok(json!({ "path": target.to_string_lossy() }))
}

/// How many frames `frames` at `from` Hz become at `to` Hz.
fn rescaled(frames: usize, from: u32, to: u32) -> usize {
    (frames as u64 * u64::from(to)).div_ceil(u64::from(from).max(1)) as usize
}

/// Adds interleaved samples to one buffer per channel.
fn deinterleave(interleaved: &[f32], planar: &mut [Vec<f32>]) {
    let channels = planar.len();
    for (c, ch) in planar.iter_mut().enumerate() {
        ch.extend(interleaved.iter().skip(c).step_by(channels));
    }
}

/// Decodes a compressed audio buffer (WAV, FLAC, MP3, AAC, MP4/M4A, ALAC)
/// into bounded planar f32 PCM channels for WebAudio `decodeAudioData`, at
/// the context's `rate` as the Web Audio standard has it.
fn audio_decode(a: &Value) -> Result<Value, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    const MAX_DECODE_INPUT_BYTES: usize = 32 * 1024 * 1024;
    const MAX_DECODE_OUTPUT_SAMPLES: usize = 32 * 1024 * 1024;
    const MAX_DECODE_CHANNELS: usize = 8;

    let b64 = a
        .get("data")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "EncodingError: audio buffer is empty".to_string())?;
    let bytes = decode_b64_capped(
        b64,
        MAX_DECODE_INPUT_BYTES,
        "EncodingError: audio buffer exceeds maximum decode size",
        Some("EncodingError: invalid base64 audio buffer"),
    )?;
    if bytes.is_empty() {
        return Err("EncodingError: audio buffer is empty".into());
    }

    let mss = MediaSourceStream::new(
        Box::new(std::io::Cursor::new(bytes)),
        MediaSourceStreamOptions::default(),
    );
    let probed = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("EncodingError: unsupported audio format ({e})"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| "EncodingError: no decodable audio track found".to_string())?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| format!("EncodingError: unsupported audio codec ({e})"))?;

    let mut sample_rate = codec_params.sample_rate.unwrap_or(0);
    let mut num_channels = codec_params.channels.map_or(0, |c| c.count());
    let mut planar: Vec<Vec<f32>> = Vec::new();
    let mut total_samples: usize = 0;
    let wanted = a["rate"].as_f64().map(|r| r.round()).unwrap_or_default();
    let wanted = (3000.0..=768_000.0)
        .contains(&wanted)
        .then_some(wanted as u32);
    let mut resampler: Option<crate::resample::Resampler> = None;
    let mut frames_in: usize = 0;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(e) => return Err(format!("EncodingError: decode failed ({e})")),
        };
        let spec = *decoded.spec();
        let ch_count = spec.channels.count();
        if ch_count == 0 || ch_count > MAX_DECODE_CHANNELS {
            return Err(format!(
                "EncodingError: unsupported channel count ({ch_count})"
            ));
        }
        if sample_rate == 0 {
            sample_rate = spec.rate;
        }
        if planar.is_empty() {
            num_channels = ch_count;
            planar = vec![Vec::new(); num_channels];
            resampler = wanted.and_then(|rate| {
                crate::resample::Resampler::with_taps(
                    sample_rate,
                    rate,
                    num_channels,
                    crate::resample::STANDARD_TAPS,
                )
            });
        } else if ch_count != num_channels {
            return Err("EncodingError: channel layout changed mid-stream".into());
        }

        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        let interleaved = buf.samples();
        if interleaved.is_empty() {
            continue;
        }
        frames_in += interleaved.len() / num_channels;
        let converted = resampler.as_mut().map(|r| r.process(interleaved));
        let interleaved = converted.as_deref().unwrap_or(interleaved);
        total_samples = total_samples.saturating_add(interleaved.len());
        if total_samples > MAX_DECODE_OUTPUT_SAMPLES {
            return Err("EncodingError: decoded audio exceeds maximum output size".into());
        }
        deinterleave(interleaved, &mut planar);
    }
    if let (Some(r), Some(rate)) = (&mut resampler, wanted) {
        // The filter still holds the last frames: silence pushes them out.
        let silence = vec![0.0; crate::resample::STANDARD_TAPS * num_channels];
        while planar[0].len() < rescaled(frames_in, sample_rate, rate) {
            let tail = r.process(&silence);
            deinterleave(&tail, &mut planar);
        }
        for ch in &mut planar {
            ch.truncate(rescaled(frames_in, sample_rate, rate));
        }
        sample_rate = rate;
    }

    if planar.is_empty() || planar[0].is_empty() || sample_rate == 0 {
        return Err("EncodingError: decoded audio contained no samples".into());
    }
    let length = planar[0].len();
    let channels_b64: Vec<String> = planar
        .into_iter()
        .map(|samples| {
            let mut raw = Vec::with_capacity(samples.len() * 4);
            for s in samples {
                raw.extend_from_slice(&s.to_le_bytes());
            }
            B64.encode(&raw)
        })
        .collect();
    Ok(json!({
        "sampleRate": sample_rate,
        "numberOfChannels": num_channels,
        "length": length,
        "channels": channels_b64,
    }))
}

/// Most buttons, dialogs per plugin and dialogs in all a plugin can put up
/// (`confirm`, `showMessageBox`).
const MAX_BOX_BUTTONS: usize = 6;
const MAX_BOXES_PER_PLUGIN: usize = 3;
const MAX_BOXES: usize = 10;

/// How long after a user action a plugin may write to the clipboard.
const GESTURE_WINDOW: Duration = Duration::from_secs(5);

/// Input that is the user acting (browsers' "transient activation").
fn is_user_gesture(msg: &Msg) -> bool {
    match msg {
        Msg::DomEvent(ev, ..) => matches!(
            ev.kind.as_str(),
            "click"
                | "dblclick"
                | "contextmenu"
                | "mousedown"
                | "mouseup"
                | "pointerdown"
                | "pointerup"
                | "keydown"
                | "keyup"
                | "input"
                | "change"
                | "drop"
        ),
        Msg::SettingsInput { .. }
        | Msg::ContextMenu(_)
        | Msg::ContextClick(_)
        | Msg::Dispatch { .. }
        | Msg::Editor { .. } => true,
        _ => false,
    }
}

/// Module names the runtime itself provides (core.js `modules`): a plugin
/// by one of these names would replace the module for every plugin.
const RESERVED_NAMES: &[&str] = &[
    "@luna/core",
    "@luna/lib",
    "@luna/lib.native",
    "@luna/ui",
    "@luna/dev",
    "@luna/linux",
    "oby",
    "react",
    "react/jsx-runtime",
    "react/jsx-dev-runtime",
    "react-dom",
    "react-dom/client",
    "@mui/material",
];

pub(crate) fn is_reserved_name(name: &str) -> bool {
    RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(name))
}

/// TIDAL lookups running at once, and of those one plugin's.
const LOOKUP_WORKERS: usize = 4;
const LOOKUPS_PER_PLUGIN: usize = 2;
/// Other asynchronous ops (`fetch`) running at once, and one plugin's.
const OP_WORKERS: usize = 8;
const OPS_PER_PLUGIN: usize = 4;

// ------------------------------------------------------------------ engine

/// CPU time consumed by the current OS thread (kernel + user), so background
/// scheduling stalls (heavy apps, sleep, antivirus scans) do not consume a
/// plugin's watchdog budget. Falls back to `None` on platforms without a
/// thread CPU clock implementation.
#[cfg(windows)]
fn thread_cpu_time() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut kernel = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut user = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: `GetCurrentThread` returns a valid pseudo-handle and the four
    // output `FILETIME` pointers refer to valid stack variables.
    let ok = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return None;
    }
    let ticks = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let total_100ns = ticks(kernel).saturating_add(ticks(user));
    Some(Duration::from_nanos(total_100ns.saturating_mul(100)))
}

#[cfg(target_os = "linux")]
fn thread_cpu_time() -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `CLOCK_THREAD_CPUTIME_ID` writes to the stack `timespec`.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    if rc != 0 || ts.tv_sec < 0 || ts.tv_nsec < 0 {
        return None;
    }
    Some(Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn thread_cpu_time() -> Option<Duration> {
    None
}

/// Wall-clock safety backstop for a single JS slice, so a truly wedged call
/// still terminates even if it burns no CPU time.
fn wall_backstop(budget: Duration) -> Duration {
    budget.saturating_mul(6).max(Duration::from_secs(60))
}

/// Verdict of one QuickJS interrupt-handler poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchdogVerdict {
    Continue,
    /// The active plugin frame (`Some(p)`) exceeded its own CPU budget or wall
    /// backstop.
    PluginExceeded,
    /// Unattributed host/shim code (`None`) exceeded its CPU budget or wall
    /// backstop; must never blame or disable an innocent plugin.
    HostExceeded,
}

/// Per-plugin CPU-time watchdog accounting for the current JS turn (`call` or
/// `pump`), with wall-clock backstop and wasm credit synchronization.
struct WatchdogTracker {
    active: bool,
    budget: Duration,
    last_cpu: Option<Duration>,
    last_wall: Instant,
    last_wall_deadline: Instant,
    turn_wall_deadline: Instant,
    spent: HashMap<Option<String>, Duration>,
    last_plugin: Option<String>,
    ctx_raw: Option<std::ptr::NonNull<rquickjs::qjs::JSContext>>,
}

impl WatchdogTracker {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            active: false,
            budget: Duration::from_secs(15),
            last_cpu: None,
            last_wall: now,
            last_wall_deadline: now,
            turn_wall_deadline: now,
            spent: HashMap::new(),
            last_plugin: None,
            ctx_raw: None,
        }
    }

    fn set_context(&mut self, ctx: Option<std::ptr::NonNull<rquickjs::qjs::JSContext>>) {
        self.ctx_raw = ctx;
    }

    fn start(&mut self, budget: Duration, deadline: &Cell<Option<Instant>>) {
        let now = Instant::now();
        let wall_deadline = now + wall_backstop(budget);
        self.active = true;
        self.budget = budget;
        self.last_cpu = thread_cpu_time();
        self.last_wall = now;
        self.last_wall_deadline = wall_deadline;
        self.turn_wall_deadline = wall_deadline;
        self.spent.clear();
        self.last_plugin = None;
        deadline.set(Some(wall_deadline));
    }

    fn reset_slice(&mut self, deadline: &Cell<Option<Instant>>) {
        if !self.active {
            return;
        }
        let now = Instant::now();
        let wall_deadline = now + wall_backstop(self.budget);
        self.last_cpu = thread_cpu_time();
        self.last_wall = now;
        self.last_wall_deadline = wall_deadline;
        self.turn_wall_deadline = wall_deadline;
        self.spent.remove(&None);
        deadline.set(Some(wall_deadline));
    }

    fn reset_host_spent(&mut self) {
        self.spent.remove(&None);
    }

    fn stop(&mut self, deadline: &Cell<Option<Instant>>) {
        self.active = false;
        self.spent.clear();
        self.last_plugin = None;
        deadline.set(None);
    }

    fn poll(&mut self, deadline: &Cell<Option<Instant>>) -> WatchdogVerdict {
        let Some(wall_deadline) = deadline.get() else {
            return WatchdogVerdict::Continue;
        };
        let now = Instant::now();
        if !self.active {
            return if now > wall_deadline {
                WatchdogVerdict::HostExceeded
            } else {
                WatchdogVerdict::Continue
            };
        }
        let cur_cpu = thread_cpu_time();
        // `wasm::Wasm::credit` advances `deadline` by wasm execution time; do
        // not count that interval against JS CPU budget.
        if wall_deadline > self.last_wall_deadline {
            self.turn_wall_deadline = self.turn_wall_deadline.max(wall_deadline);
            self.last_wall_deadline = wall_deadline;
            self.last_cpu = cur_cpu;
            self.last_wall = now;
            return WatchdogVerdict::Continue;
        }
        let dt = match (self.last_cpu, cur_cpu) {
            (Some(prev), Some(cur)) => cur.saturating_sub(prev),
            _ => now.saturating_duration_since(self.last_wall),
        };
        self.last_cpu = cur_cpu;
        self.last_wall = now;
        let active_plugin = self.ctx_raw.and_then(|raw| {
            // SAFETY: `ctx_raw` is the live Luna context on this thread, set
            // right after creation and cleared in `Engine::drop`.
            let ctx = unsafe { Ctx::from_raw(raw) };
            // Use `caller::blamed` so `Caller::Unknown` (`eval`/`new Function`)
            // is charged to the nearest enclosing plugin frame rather than host.
            super::caller::blamed(&ctx).plugin().map(str::to_string)
        });
        // Switching to a different plugin refreshes the wall-clock backstop
        // and clears prior host spend so earlier host work can never stick
        // and falsely blame the next plugin.
        if let Some(ref plugin) = active_plugin
            && self.last_plugin.as_deref() != Some(plugin.as_str())
        {
            self.last_plugin = Some(plugin.clone());
            let fresh_wall = now + wall_backstop(self.budget);
            self.turn_wall_deadline = fresh_wall;
            self.last_wall_deadline = fresh_wall;
            deadline.set(Some(fresh_wall));
            self.spent.remove(&None);
        }
        let entry = self.spent.entry(active_plugin.clone()).or_default();
        *entry = entry.saturating_add(dt);
        let current_spent = *entry;
        match active_plugin {
            Some(_) => {
                if now > self.turn_wall_deadline || current_spent > self.budget {
                    WatchdogVerdict::PluginExceeded
                } else {
                    WatchdogVerdict::Continue
                }
            }
            None => {
                if now > self.turn_wall_deadline || current_spent > self.budget {
                    WatchdogVerdict::HostExceeded
                } else {
                    WatchdogVerdict::Continue
                }
            }
        }
    }
}

struct Engine {
    rt: Runtime,
    ctx: Context,
    inner: S,
    deadline: Rc<Cell<Option<Instant>>>,
    watchdog_tracker: Rc<RefCell<WatchdogTracker>>,
    /// The shim functions Rust calls ([`ENTRY_POINTS`]), kept here: the
    /// globals are gone before plugin code runs.
    entries: HashMap<&'static str, Persistent<Function<'static>>>,
}

/// One argument for [`Engine::call`].
enum Arg {
    S(String),
    N(f64),
    B(bool),
    Bufs(Vec<Vec<u8>>),
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.watchdog_tracker.borrow_mut().set_context(None);
        super::caller::set_context(None);
        self.entries.clear();
        MODULE_ENTRY.with(|e| e.borrow_mut().take());
        // Wasm memories lent to JS as ArrayBuffers go before the runtime.
        self.ctx.with(|ctx| super::wasm::teardown(&ctx));
        super::canvas::shutdown();
        super::webcodecs::shutdown();
        super::video::shutdown();
    }
}

impl Engine {
    fn watchdog(&self) -> Duration {
        self.inner.borrow().cfg.watchdog
    }

    /// Call a shim entry point ([`ENTRY_POINTS`]); returns its result as
    /// JSON.
    fn call(&self, func: &str, args: Vec<Arg>) -> Result<Value, JsFailure> {
        self.watchdog_tracker
            .borrow_mut()
            .start(self.watchdog(), &self.deadline);
        super::caller::new_turn();
        let r = self.ctx.with(|ctx| {
            let f: Function = match self.entries.get(func).cloned().map(|p| p.restore(&ctx)) {
                Some(Ok(f)) => f,
                other => {
                    return Err(JsFailure {
                        message: format!(
                            "{func} missing: {}",
                            other
                                .and_then(Result::err)
                                .map(|e| e.to_string())
                                .unwrap_or_default()
                        ),
                        stack: None,
                        plugin: None,
                        interrupted: false,
                    });
                }
            };
            let vals: Vec<rquickjs::Value> = args
                .into_iter()
                .map(|a| match a {
                    Arg::S(s) => rquickjs::String::from_str(ctx.clone(), &s)
                        .map(|s| s.into_value())
                        .unwrap_or_else(|_| rquickjs::Value::new_undefined(ctx.clone())),
                    Arg::N(n) => rquickjs::Value::new_float(ctx.clone(), n),
                    Arg::B(b) => rquickjs::Value::new_bool(ctx.clone(), b),
                    Arg::Bufs(bufs) => super::worker::make_js_buffers(&ctx, bufs)
                        .map(|a| a.into_value())
                        .unwrap_or_else(|_| rquickjs::Value::new_undefined(ctx.clone())),
                })
                .collect();
            match f.call::<_, rquickjs::Value>((Rest(vals),)).catch(&ctx) {
                Ok(v) => Ok(if v.is_undefined() {
                    Value::Null
                } else {
                    ctx.json_stringify(v)
                        .ok()
                        .flatten()
                        .and_then(|s| s.to_string().ok())
                        .and_then(|s| super::text::from_script(&s).ok())
                        .unwrap_or(Value::Null)
                }),
                Err(e) => Err(describe(&ctx, e)),
            }
        });
        self.watchdog_tracker.borrow_mut().stop(&self.deadline);
        if r.is_ok() {
            let _ = super::caller::take_blame();
        }
        r
    }

    /// Run queued promise jobs with per-plugin CPU-time watchdog budgets: an
    /// endless promise chain (`const f = async () => { await null; f(); }`)
    /// is stopped without letting one slow plugin spend another plugin's
    /// budget. Returns whether any job ran.
    fn pump(&self) -> bool {
        self.watchdog_tracker
            .borrow_mut()
            .start(self.watchdog(), &self.deadline);
        super::caller::new_turn();
        let mut ran = false;
        let mut interrupted = false;
        let mut jobs: u32 = 0;
        loop {
            match step_pending_job(&self.ctx) {
                JobStep::Ran => {
                    ran = true;
                    jobs = jobs.saturating_add(1);
                    // QuickJS can turn a watchdog interrupt inside a promise
                    // reaction job into a rejected promise (`Ok(true)`) instead
                    // of returning `Err(ex)`. Drain `caller::take_blame()` here
                    // so runaway microtask loops still disable the offending
                    // plugin and break out of the spent turn.
                    if let Some(blamed) = super::caller::take_blame() {
                        interrupted = true;
                        self.blame_interrupted(blamed);
                        break;
                    }
                    // Clear unattributed host spend between promise jobs so
                    // shim overhead never accumulates across jobs.
                    self.watchdog_tracker.borrow_mut().reset_host_spent();
                    // If the watchdog deferred because the poll landed on an
                    // empty stack between jobs (or a long microtask chain is
                    // running), run one trivial JS frame to shift QuickJS's
                    // `interrupt_counter` and break even-divisor phase locks.
                    if super::caller::take_deferred() || jobs.is_multiple_of(61) {
                        let _ = self.ctx.with(|ctx| ctx.eval::<(), _>("0"));
                        self.watchdog_tracker.borrow_mut().reset_host_spent();
                    }
                    continue;
                }
                JobStep::Done => break,
                JobStep::Failed(failure) => {
                    ran = true;
                    let stop = failure.interrupted;
                    interrupted |= stop;
                    self.on_failure(failure);
                    // The budget is spent: what is still queued runs on the
                    // next turn, with a fresh one, instead of each job being
                    // interrupted at once.
                    if stop {
                        break;
                    }
                }
            }
        }
        if !interrupted && let Some(blamed) = super::caller::take_blame() {
            interrupted = true;
            self.blame_interrupted(blamed);
        }
        self.report_rejections();
        self.watchdog_tracker.borrow_mut().stop(&self.deadline);
        self.apply_disables();
        // A job cut short (a mutation observer's delivery among them): what
        // it left waiting for others goes on (see `stopped` in dom.js).
        if interrupted {
            let _ = self.call(
                "__luna_dom",
                vec![Arg::S("stopped".into()), Arg::S("{}".into())],
            );
        }
        ran
    }

    /// Log the promise rejections still unhandled now that the queued jobs
    /// have run (a rejection handled in the same turn is not one).
    fn report_rejections(&self) {
        let failures: Vec<JsFailure> = self.ctx.with(|ctx| {
            let g = ctx.globals();
            let Ok(list) = g.get::<_, rquickjs::Array>(REJECTIONS) else {
                return Vec::new();
            };
            if list.is_empty() {
                return Vec::new();
            }
            if let Ok(fresh) = rquickjs::Array::new(ctx.clone()) {
                let _ = g.set(REJECTIONS, fresh);
            }
            let mut out = Vec::new();
            for n in 0..list.len() {
                let Ok(entry) = list.get::<rquickjs::Array>(n) else {
                    continue;
                };
                if entry
                    .get::<rquickjs::Value>(0)
                    .is_ok_and(|p| p.is_undefined())
                {
                    continue;
                }
                let Ok(reason) = entry.get::<rquickjs::Value>(1) else {
                    continue;
                };
                let caught = match reason
                    .as_object()
                    .cloned()
                    .and_then(rquickjs::Exception::from_object)
                {
                    Some(e) if reason.is_error() => CaughtError::Exception(e),
                    _ => CaughtError::Value(reason),
                };
                out.push(describe(&ctx, caught));
            }
            out
        });
        for f in failures {
            // A call of a plugin that was stopped meanwhile.
            if f.message.starts_with(STOPPED) {
                continue;
            }
            if let Ok(mut i) = self.inner.try_borrow_mut() {
                // Debug for plugins people installed (some leave rejections
                // unhandled); an error with its stack for one under
                // development.
                if f.plugin.as_deref().is_some_and(|p| i.is_dev(p)) {
                    let stack = f.stack.as_deref().unwrap_or_default();
                    i.log(
                        f.plugin.as_deref(),
                        LogLevel::Error,
                        format!("Unhandled promise rejection: {}\n{stack}", f.message),
                    );
                } else {
                    i.log(
                        f.plugin.as_deref(),
                        LogLevel::Debug,
                        format!("Unhandled promise rejection: {}", f.message),
                    );
                }
            }
        }
    }

    /// What a forked process ([`super::fork`]) did or asks for.
    /// What a plugin window's page or the user did (see [`super::page`]).
    fn page_msg(&self, m: super::page::FromPage) {
        use super::page::FromPage;
        match m {
            FromPage::Ipc {
                window,
                channel,
                args,
                invoke,
            } => self.host_call(
                "page",
                json!({ "window": window, "kind": "ipc", "channel": channel, "args": args, "invoke": invoke }),
            ),
            FromPage::Loaded { window, title } => self.host_call(
                "page",
                json!({ "window": window, "kind": "loaded", "title": title }),
            ),
            FromPage::EvalDone {
                window,
                id,
                ok,
                json,
            } => self.host_call(
                "page",
                json!({ "window": window, "kind": "eval_done", "op": id, "ok": ok, "json": json }),
            ),
            FromPage::User { window, kind, data } => self.host_call(
                "page",
                json!({ "window": window, "kind": kind, "data": data }),
            ),
            FromPage::Log { window, level, msg } => {
                let mut i = self.inner.borrow_mut();
                let plugin = i.pages.plugin_of(window);
                i.log(
                    plugin.as_deref(),
                    level_of(&level),
                    format!("[window {window}] {msg}"),
                );
            }
            FromPage::Ended { window, generation } => {
                self.inner.borrow_mut().pages.ended(window, generation);
            }
        }
    }

    fn fork_msg(&self, m: FromChild) {
        match m {
            FromChild::Event {
                handle,
                kind: "log",
                data,
            } => {
                let v: Value = super::text::from_script(&data).unwrap_or(Value::Null);
                let mut i = self.inner.borrow_mut();
                let plugin = i.forks.plugin_of(handle).map(str::to_string);
                i.log(
                    plugin.as_deref(),
                    level_of(str_of(&v, "level")),
                    str_of(&v, "msg").to_string(),
                );
            }
            FromChild::Event { handle, kind, data } => {
                let last = kind == "close";
                let mine = {
                    let mut i = self.inner.borrow_mut();
                    let msg = ToChild::Fork { handle, kind, data };
                    let mine = i.forks.forward(ForkRoute::Fork, handle, msg, last);
                    if last {
                        i.forks.ended(handle);
                    }
                    mine
                };
                if let Some(ToChild::Fork { handle, kind, data }) = mine {
                    if let Err(f) = self.call(
                        "__luna_fork",
                        vec![Arg::N(handle as f64), Arg::S(kind.into()), Arg::S(data)],
                    ) {
                        self.on_failure(f);
                    }
                    self.pump();
                }
            }
            FromChild::Op {
                handle,
                name,
                arg,
                claimed,
                reply,
            } => {
                let plugin = self
                    .inner
                    .borrow()
                    .forks
                    .plugin_of(handle)
                    .map(str::to_string);
                let Some(plugin) = plugin else {
                    let gone = json!({ "err": "ESRCH: the process has ended" }).to_string();
                    let _ = reply.send(ForkReply::Json(gone));
                    return;
                };
                // The fork acts as its plugin, whatever it claims.
                let who = Who {
                    caller: Caller::Plugin(plugin),
                    claimed,
                };
                if name == "child.spawnSync" {
                    let a: Value = super::text::from_script(&arg).unwrap_or(Value::Null);
                    let spec = who.acting().and_then(|p| sync_program(&self.inner, &p, &a));
                    let _ = reply.send(ForkReply::Program(spec));
                    return;
                }
                let out = op_sync(&self.inner, who, &name, &arg);
                // What the fork opened: its events go to it.
                let route = match name.as_str() {
                    "child.spawn" => Some(ForkRoute::Child),
                    "net.connect" | "net.listen" | "net.adopt" => Some(ForkRoute::Net),
                    "fork.start" => Some(ForkRoute::Fork),
                    _ => None,
                };
                if let Some(route) = route
                    && let Some(h) = serde_json::from_str::<Value>(&out)
                        .ok()
                        .and_then(|v| v["ok"].as_u64())
                {
                    self.inner.borrow_mut().forks.route(route, h as u32, handle);
                }
                let _ = reply.send(ForkReply::Json(out));
            }
            FromChild::OpAsync {
                handle,
                name,
                arg,
                id,
                claimed,
            } => {
                let (plugin, gid) = {
                    let mut i = self.inner.borrow_mut();
                    match i.forks.plugin_of(handle).map(str::to_string) {
                        Some(p) => (p, i.forks.op_id(handle, id)),
                        None => return,
                    }
                };
                let who = Who {
                    caller: Caller::Plugin(plugin),
                    claimed,
                };
                op_async(&self.inner, who, name, arg, gid);
            }
        }
    }

    fn worker_msg(&self, m: FromWorker) {
        match m {
            FromWorker::Message { handle, payload } => {
                if let Err(f) = self.call(
                    "__luna_worker",
                    vec![
                        Arg::N(handle as f64),
                        Arg::S("message".into()),
                        Arg::S(payload.meta),
                        Arg::Bufs(payload.bufs),
                    ],
                ) {
                    self.on_failure(f);
                }
                self.pump();
            }
            FromWorker::Error { handle, message } => {
                if let Err(f) = self.call(
                    "__luna_worker",
                    vec![
                        Arg::N(handle as f64),
                        Arg::S("error".into()),
                        Arg::S(message),
                        Arg::Bufs(Vec::new()),
                    ],
                ) {
                    self.on_failure(f);
                }
                self.pump();
            }
            FromWorker::Log { handle, level, msg } => {
                let mut i = self.inner.borrow_mut();
                let plugin = i.workers.plugin_of(handle).flatten().map(str::to_string);
                i.log(plugin.as_deref(), level_of(level), msg);
            }
            FromWorker::Closed { handle } => {
                self.inner.borrow_mut().workers.ended(handle);
                if let Err(f) = self.call(
                    "__luna_worker",
                    vec![
                        Arg::N(handle as f64),
                        Arg::S("closed".into()),
                        Arg::S(String::new()),
                        Arg::Bufs(Vec::new()),
                    ],
                ) {
                    self.on_failure(f);
                }
                self.pump();
            }
            FromWorker::Op {
                handle,
                name,
                arg,
                reply,
            } => {
                let Some(plugin_opt) = self
                    .inner
                    .borrow()
                    .workers
                    .plugin_of(handle)
                    .map(|p| p.map(str::to_string))
                else {
                    let gone = json!({ "err": "Worker has ended" }).to_string();
                    let _ = reply.send(gone);
                    return;
                };
                let who = Who {
                    caller: match plugin_opt {
                        Some(p) => Caller::Plugin(p),
                        None => Caller::Host,
                    },
                    claimed: None,
                };
                let out = op_sync(&self.inner, who, &name, &arg);
                let _ = reply.send(out);
            }
            FromWorker::OpAsync {
                handle,
                name,
                arg,
                id,
            } => {
                let (plugin_opt, gid) = {
                    let mut i = self.inner.borrow_mut();
                    match i.workers.plugin_of(handle).map(|p| p.map(str::to_string)) {
                        Some(p) => (p, i.workers.op_id(handle, id)),
                        None => return,
                    }
                };
                let who = Who {
                    caller: match plugin_opt {
                        Some(p) => Caller::Plugin(p),
                        None => Caller::Host,
                    },
                    claimed: None,
                };
                op_async(&self.inner, who, name, arg, gid);
            }
        }
    }

    /// Trigger a QuickJS garbage collection cycle at a safe Rust boundary.
    fn run_gc(&self) {
        let started = super::ui_stats::luna_enabled().then(Instant::now);
        self.ctx.with(|c| {
            // SAFETY: `c` is the live Luna context on this thread and we are
            // outside JS execution.
            unsafe {
                let rt = rquickjs::qjs::JS_GetRuntime(c.as_raw().as_ptr());
                rquickjs::qjs::JS_RunGC(rt);
            }
        });
        if let Some(started) = started {
            super::ui_stats::record_run_gc(started.elapsed());
        }
    }

    fn on_failure(&self, f: JsFailure) {
        // A call cut short may have left a host tree unread: the next one
        // goes whole ([`super::dom::HostTree::wire`]).
        self.inner.borrow_mut().sent_tree = None;
        // Who the watchdog caught is read from the live frames when it fired
        // (`caller::note_interrupt`); a stack string or a thrown
        // "interrupted" error from plugin code blames nobody.
        let blamed = super::caller::take_blame();
        let oom = f.message.contains("out of memory");
        if oom {
            self.run_gc();
        }
        let host_interrupted = f.interrupted && !oom && blamed == Some(Caller::Host);
        let culprit = if f.interrupted && !oom {
            blamed.as_ref().and_then(|c| c.plugin()).map(str::to_string)
        } else if oom && self.heap_nearly_full() {
            f.plugin.clone()
        } else {
            None
        };
        let mut i = self.inner.borrow_mut();
        if host_interrupted {
            let secs = i.cfg.watchdog.as_secs_f32();
            i.log(
                None,
                LogLevel::Warn,
                format!(
                    "Host turn interrupted (ran for more than {secs:.0}s without yielding); no plugin was disabled"
                ),
            );
            return;
        }
        let text = match &f.stack {
            Some(s) if !s.is_empty() => format!("{}\n{s}", f.message),
            _ => f.message.clone(),
        };
        i.log(
            culprit.as_deref().or(f.plugin.as_deref()),
            LogLevel::Error,
            text,
        );
        if let Some(p) = culprit {
            let secs = i.cfg.watchdog.as_secs_f32();
            let why = if oom {
                "used too much memory".to_string()
            } else {
                format!("ran for more than {secs:.0}s without yielding")
            };
            i.to_disable.push((
                p,
                format!("Stopped: the plugin {why}"),
                DisableKind::Session,
            ));
        }
    }

    fn blame_interrupted(&self, blamed: super::caller::Caller) {
        self.inner.borrow_mut().sent_tree = None;
        let mut i = self.inner.borrow_mut();
        let secs = i.cfg.watchdog.as_secs_f32();
        let Some(p) = blamed.plugin() else {
            i.log(
                None,
                LogLevel::Warn,
                format!(
                    "Host turn interrupted (ran for more than {secs:.0}s without yielding); no plugin was disabled"
                ),
            );
            return;
        };
        let why = format!("ran for more than {secs:.0}s without yielding");
        i.log(Some(p), LogLevel::Error, format!("interrupted ({why})"));
        i.to_disable.push((
            p.to_string(),
            format!("Stopped: the plugin {why}"),
            DisableKind::Session,
        ));
    }

    /// The JS heap is at least 90% of its limit (a real out-of-memory, not
    /// an error that only says so).
    fn heap_nearly_full(&self) -> bool {
        let limit = self.inner.borrow().cfg.memory_limit as i64;
        let used = self.rt.memory_usage().malloc_size;
        limit > 0 && used.saturating_mul(10) >= limit.saturating_mul(9)
    }

    /// Disable plugins that failed during the last JS call.
    fn apply_disables(&self) {
        loop {
            let next = self.inner.borrow_mut().to_disable.pop();
            let Some((name, err, kind)) = next else { break };
            let waiting_sync_program = {
                let mut i = self.inner.borrow_mut();
                let waiting_sync = i.sync_program_asks.contains(&name);
                if waiting_sync {
                    // Keep `r.enabled = true` and preserve `children.waiting`
                    // sync prompts so the user can approve immediately and the
                    // plugin reloads automatically.
                    let rt = i.rt(&name);
                    rt.status = Some(PluginStatus::Failed(format!(
                        "Waiting for permission to run a program: {err}"
                    )));
                    rt.stopped_for_session = false;
                    rt.settings = None;
                    rt.has_settings = false;
                    i.log(
                        Some(&name),
                        LogLevel::Info,
                        format!("Waiting for program permission before reloading: {err}"),
                    );
                    i.close_plugin_io(&name);
                } else {
                    if kind == DisableKind::Permanent {
                        if let Some(r) = i.record_mut(&name) {
                            r.enabled = false;
                        }
                        i.save_records();
                    }
                    let rt = i.rt(&name);
                    rt.status = Some(PluginStatus::Failed(err.clone()));
                    rt.stopped_for_session = true;
                    rt.settings = None;
                    rt.has_settings = false;
                    i.log(Some(&name), LogLevel::Error, format!("Disabled: {err}"));
                    i.close_plugin_io(&name);
                }
                waiting_sync
            };
            if !waiting_sync_program {
                let host = self.inner.borrow().host.clone();
                host.notify(
                    Some(&name),
                    NotifyLevel::Error,
                    &format!("{name} was disabled: {err}"),
                );
            }
            // Its observers hear nothing more, before its unloads run.
            let _ = self
                .call(
                    "__luna_dom",
                    vec![
                        Arg::S("stopped".into()),
                        Arg::S(json!({ "name": name }).to_string()),
                    ],
                )
                .map_err(|f| self.on_failure(f));
            let _ = self
                .call(
                    "__luna_host",
                    vec![
                        Arg::S("unload".into()),
                        Arg::S(json!({ "name": name, "quiet": true }).to_string()),
                    ],
                )
                .map_err(|f| self.on_failure(f));
            // Its WebAssembly memory too (a plugin stopped for using too much
            // would otherwise keep it until Luna stops).
            self.ctx.with(|ctx| super::wasm::drop_owner(&ctx, &name));
            // Reclaim freed JS heap before the next plugin runs so one heavy
            // plugin never triggers domino OOM disables.
            self.run_gc();
            // Release any pending permission ops or run-scoped state created
            // before or during unload.
            let mut i = self.inner.borrow_mut();
            i.end_run(&name);
            i.publish();
        }
    }

    /// Tells the page script which plugins' Settings are on screen (the
    /// Plugins tab is open and they are not folded away) when that changed;
    /// it mounts and unmounts them to match.
    fn sync_settings_view(&self) {
        let view = {
            let i = self.inner.borrow();
            let hidden: Vec<String> = i
                .records
                .iter()
                .filter(|r| r.hide_settings)
                .map(|r| r.name.clone())
                .collect();
            let view = (i.settings_open, hidden);
            if i.settings_sent.as_ref() == Some(&view) {
                return;
            }
            view
        };
        self.host_call("settings_view", json!({ "open": view.0, "hidden": view.1 }));
        self.inner.borrow_mut().settings_sent = Some(view);
    }

    fn host_call(&self, kind: &str, arg: Value) {
        if let Err(f) = self.call(
            "__luna_host",
            vec![Arg::S(kind.into()), Arg::S(arg.to_string())],
        ) {
            self.on_failure(f);
        }
        self.pump();
    }

    // ---------------------------------------------------------------- DOM bridge

    fn dom_call(&self, kind: &str, arg: String) {
        if let Err(f) = self.call("__luna_dom", vec![Arg::S(kind.into()), Arg::S(arg)]) {
            self.on_failure(f);
        }
        self.pump();
    }

    /// Reconcile the newest host tree once every input event the UI sent
    /// before it has been dispatched: a tree sent after an event holds the
    /// app's answer to it (TIDAL's context menu opening on a right-click),
    /// which in Chromium comes after the listeners ran. element-hider ties
    /// the menu that appears to its `contextmenu`.
    fn apply_dom_sync_in_order(&self) {
        let (cell, done) = {
            let inner = self.inner.borrow();
            (inner.trees.clone(), inner.events_done)
        };
        if cell
            .0
            .lock()
            .is_ok_and(|slot| slot.events_before_tree <= done)
        {
            self.apply_dom_sync();
        }
    }

    /// Reconcile the newest host tree into the plugins' document.
    fn apply_dom_sync(&self) {
        let cell = self.inner.borrow().trees.clone();
        let Some(tree) = cell.0.lock().ok().and_then(|mut t| t.tree.take()) else {
            return;
        };
        let json = {
            let mut i = self.inner.borrow_mut();
            i.laid_out = tree.laid_out;
            let mut buf =
                Vec::with_capacity(tree.nodes.len().saturating_mul(48).saturating_add(256));
            let res = serde_json::to_writer(&mut buf, &tree.wire(i.sent_tree.as_deref()))
                .map(|()| String::from_utf8(buf).unwrap_or_default());
            i.sent_tree = res.is_ok().then_some(tree);
            res
        };
        match json {
            Ok(json) => self.dom_call("sync", json),
            Err(e) => log::warn!(target: "luna", "host tree: {e}"),
        }
    }

    /// Dispatch user input to the plugins' listeners.
    /// Dispatches `ev`; returns whether a listener cancelled it (see
    /// [`Luna::dom_event_verdict`]).
    fn dom_event(&self, ev: DomEvent) -> bool {
        let json = match serde_json::to_string(&ev) {
            Ok(json) => json,
            Err(e) => {
                log::warn!(target: "luna", "dom event: {e}");
                return false;
            }
        };
        let cancelled = match self.call("__luna_dom", vec![Arg::S("event".into()), Arg::S(json)]) {
            Ok(v) => v.get("cancelled").and_then(Value::as_bool) == Some(true),
            Err(f) => {
                self.on_failure(f);
                false
            }
        };
        self.pump();
        cancelled
    }

    /// `__luna_tick`: run one due timer (or, with `peek`, none) and return
    /// the time to the next one.
    fn timers_tick(&self, peek: bool) -> Option<Duration> {
        let args = if peek {
            vec![Arg::S("peek".into())]
        } else {
            vec![]
        };
        match self.call("__luna_tick", args) {
            Ok(v) => {
                let ms = v.as_f64().unwrap_or(-1.0);
                (ms >= 0.0).then(|| Duration::from_millis(ms as u64))
            }
            Err(f) => {
                self.on_failure(f);
                Some(Duration::from_millis(10))
            }
        }
    }

    /// Run due timers and promise jobs; returns the time to the next timer
    /// (zero when some are still due after [`TICK_BUDGET`]).
    fn tick(&self) -> Option<Duration> {
        let mut next = None;
        let started = Instant::now();
        let waiters = self.inner.borrow().interactive_waiters.clone();
        for _ in 0..1000 {
            self.pump();
            next = self.timers_tick(false);
            let due_now = next == Some(Duration::ZERO);
            // The code after an `await` on a timer runs in these jobs, and
            // the timers it sets (a plugin's `await sleep(2)` loop) were not
            // there when the time to the next one was worked out: ask again,
            // without running any.
            if self.pump() {
                next = self.timers_tick(true);
            }
            // Timers still due go round again, but not for longer than
            // TICK_BUDGET (or immediately yield when a UI interactive waiter
            // is blocked on Luna).
            let waiting = waiters.load(Ordering::Acquire) > 0;
            let budget = if waiting {
                INTERACTIVE_BUDGET
            } else {
                TICK_BUDGET
            };
            if !due_now || waiting || started.elapsed() >= budget {
                break;
            }
        }
        self.sync_updating_plugins();
        // Sweep expired `closing` unloads first so a plugin queued in
        // `load_after` loads in this same tick instead of waiting up to 60 s.
        let now = Instant::now();
        let ready: Vec<String> = {
            let mut i = self.inner.borrow_mut();
            let late: Vec<String> = i
                .closing
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(n, _)| n.clone())
                .collect();
            for n in late {
                i.closing.remove(&n);
                i.close_plugin_io(&n);
                i.gc_pending = true;
            }
            let ready: Vec<String> = i
                .load_after
                .iter()
                .filter(|n| !i.closing.contains_key(*n))
                .cloned()
                .collect();
            for n in &ready {
                i.load_after.remove(n);
            }
            ready
        };
        let run_deferred_gc = {
            let mut i = self.inner.borrow_mut();
            if i.gc_pending && i.closing.is_empty() {
                i.gc_pending = false;
                true
            } else {
                false
            }
        };
        if run_deferred_gc {
            self.run_gc();
        }
        let loaded_ready = !ready.is_empty();
        for n in ready {
            if self.inner.borrow().record(&n).is_some_and(|r| r.enabled) {
                self.load_plugin(&n);
            }
        }
        let mut i = self.inner.borrow_mut();
        if loaded_ready || i.load_after.iter().any(|n| !i.closing.contains_key(n)) {
            next = Some(Duration::ZERO);
        }
        if let Some(at) = i.closing.values().min() {
            let left = at.saturating_duration_since(Instant::now());
            next = Some(next.map_or(left, |n| n.min(left)));
        }
        i.publish();
        // Log lines still waiting are published when their interval is up.
        if i.logs_dirty {
            let left = LOG_PUBLISH.saturating_sub(i.last_publish.elapsed());
            next = Some(next.map_or(left, |n| n.min(left)));
        }
        // So are store changes waiting to be written together.
        if let Some(left) = i.storage.flush_due(Instant::now()) {
            next = Some(next.map_or(left, |n| n.min(left)));
        }
        next
    }

    // ---------------------------------------------------------------- manager

    fn load_plugin(&self, name: &str) {
        // A refused plugin (imported from TIDAL, or installed before it was
        // refused) stays installed, settings and all, but off.
        let reserved = is_reserved_name(name)
            .then_some("Named like one of the runtime's own modules; it would replace that module for every plugin");
        if let Some(why) = super::unsupported(name).or(reserved) {
            {
                let mut i = self.inner.borrow_mut();
                i.updating_plugins.remove(name);
                i.to_disable
                    .push((name.to_string(), why.to_string(), DisableKind::Permanent));
            }
            self.sync_updating_plugins();
            self.apply_disables();
            return;
        }
        {
            let mut i = self.inner.borrow_mut();
            // The last run is still stopping: this one waits for it.
            if i.closing.contains_key(name) {
                i.load_after.insert(name.to_string());
                return;
            }
            // A new run: what the last one was allowed once or denied is over.
            i.end_run(name);
        }
        // Its Settings mount at load only when its card is on screen with
        // them unfolded (a hide flag set by an import is told first).
        self.sync_settings_view();
        let (url, pkg, path) = {
            let i = self.inner.borrow();
            let Some(r) = i.record(name) else { return };
            (r.url.clone(), r.package.clone(), i.storage.code_path(name))
        };
        let code = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                {
                    let mut i = self.inner.borrow_mut();
                    i.updating_plugins.remove(name);
                    i.to_disable.push((
                        name.to_string(),
                        format!("Plugin code is missing ({e}); reinstall it"),
                        DisableKind::Permanent,
                    ));
                }
                self.sync_updating_plugins();
                self.apply_disables();
                return;
            }
        };
        let (spec, had_prior) = {
            let mut i = self.inner.borrow_mut();
            let had_prior = i.rts.get(name).is_some_and(|rt| {
                rt.loaded_seq > 0
                    || matches!(
                        rt.status,
                        Some(PluginStatus::Running | PluginStatus::Failed(_))
                    )
            });
            i.generation += 1;
            let spec = format!("plugin:{}@{}", urlencoding::encode(name), i.generation);
            let note = ships_native_addon(&code).then(|| NATIVE_ADDON_NOTE.to_string());
            set_generation(&mut i.codes, name, &spec, code);
            let rt = i.rt(name);
            rt.status = Some(PluginStatus::Loading);
            rt.stopped_for_session = false;
            rt.message = None;
            rt.note = note;
            i.dirty = true;
            (spec, had_prior)
        };
        // Only drop prior WebAssembly memory and run GC when reloading a
        // previously loaded plugin; cold startup skips per-plugin stop-the-world
        // GC sweeps so early user input is not stalled.
        if had_prior {
            self.ctx.with(|ctx| super::wasm::drop_owner(&ctx, name));
            self.run_gc();
        } else {
            super::ui_stats::record_run_gc_skipped();
        }
        self.wait_for_page();
        self.host_call(
            "load",
            json!({ "name": name, "spec": spec, "url": url, "pkg": pkg }),
        );
    }

    /// The window mirrors its page only while a plugin is on. The first one
    /// turned on while the app runs waits for that, as those on at the start
    /// do: waveform-seekbar looks for the seek bar as it loads, and with the
    /// player paused not again.
    fn wait_for_page(&self) {
        let footer = super::dom_anchors::keys::FOOTER;
        let shell = |t: &Arc<super::dom::HostTree>| t.nodes.iter().any(|n| n.key == footer);
        let (wait, trees, waiters, host) = {
            let mut i = self.inner.borrow_mut();
            let wait = std::mem::take(&mut i.wait_for_dom);
            // A theme turned on before has the page mirrored already.
            if wait.is_zero() || i.sent_tree.as_ref().is_some_and(shell) {
                return;
            }
            i.sync_active_content();
            let waiters = i.interactive_waiters.clone();
            (wait, i.trees.clone(), waiters, i.host.clone())
        };
        host.changed();
        if let Ok(slot) = trees.0.lock() {
            let _ = trees.1.wait_timeout_while(slot, wait, |slot| {
                !slot.tree.as_ref().is_some_and(shell) && waiters.load(Ordering::Acquire) == 0
            });
        }
        self.apply_dom_sync();
    }

    fn unload_plugin(&self, name: &str) {
        // Its servers and sockets stay until its unloads (which may await
        // closing them) are done, as in TIDAL; see `closing`.
        {
            let mut i = self.inner.borrow_mut();
            i.load_after.remove(name);
            i.closing
                .insert(name.to_string(), Instant::now() + UNLOAD_GRACE);
        }
        self.host_call("unload", json!({ "name": name }));
        self.ctx.with(|ctx| super::wasm::drop_owner(&ctx, name));
        let mut i = self.inner.borrow_mut();
        i.gc_pending = true;
        i.storage.flush();
        i.boxes.retain(|b| b.plugin != name);
        i.dirty = true;
        i.codes
            .retain(|k, _| !k.starts_with(&format!("plugin:{}@", urlencoding::encode(name))));
    }

    fn set_enabled(&self, name: &str, enabled: bool) {
        {
            let mut i = self.inner.borrow_mut();
            let Some(r) = i.record_mut(name) else { return };
            r.enabled = enabled;
            i.save_records();
            i.rt(name).stopped_for_session = false;
            if !enabled {
                i.sync_program_asks.remove(name);
                i.waiting_for_dep.remove(name);
                i.rt(name).status = Some(PluginStatus::Disabled);
            }
        }
        if enabled {
            self.load_plugin(name)
        } else {
            self.unload_plugin(name)
        }
    }

    fn spawn_fetch(&self, job: impl FnOnce(reqwest::blocking::Client) -> Fetched + Send + 'static) {
        let (tx, client) = {
            let mut i = self.inner.borrow_mut();
            (i.tx.clone(), i.http())
        };
        let client = match client {
            Ok(c) => c,
            Err(e) => {
                self.inner
                    .borrow_mut()
                    .log(None, LogLevel::Error, format!("HTTP client: {e}"));
                return;
            }
        };
        let _ = std::thread::Builder::new()
            .name("luna-fetch".into())
            .spawn(move || {
                let r = job(client);
                let _ = tx.send(Msg::Fetched(r));
            });
    }

    fn install(&self, url: &str, update: bool) {
        let url = normalize_plugin_url(url);
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            let mut i = self.inner.borrow_mut();
            i.log(None, LogLevel::Error, format!("Not a plugin URL: {url}"));
            i.settled(&url, update, Err(format!("Not a plugin URL: {url}")));
            drop(i);
            if update {
                self.clear_updating_by_url(&url);
            }
            return;
        }
        if !is_secure_source(&url) {
            let mut i = self.inner.borrow_mut();
            let e = insecure_source_error(&url);
            i.log(None, LogLevel::Error, e.clone());
            i.auto_updating.remove(&url);
            i.pending_import.remove(&url);
            i.settled(&url, update, Err(e));
            drop(i);
            if update {
                self.clear_updating_by_url(&url);
            }
            return;
        }
        // Refused plugins are not installed from the store or a URL; one
        // imported from TIDAL is kept, settings included, and disabled with
        // the reason when it would load.
        if let Some(why) = super::unsupported_url(&url)
            && !self.inner.borrow().pending_import.contains_key(&url)
        {
            let mut i = self.inner.borrow_mut();
            i.log(None, LogLevel::Error, format!("{url}: {why}"));
            i.settled(&url, update, Err(why.to_string()));
            drop(i);
            if update {
                self.clear_updating_by_url(&url);
            }
            return;
        }
        if !update {
            self.inner
                .borrow_mut()
                .log(None, LogLevel::Info, format!("Installing {url}"));
        }
        let u = url.clone();
        self.spawn_fetch(move |c| Fetched::Package {
            url: u.clone(),
            update,
            result: fetch_package(&c, &u),
        });
    }

    fn installed(&self, url: String, update: bool, result: Result<(Value, String), String>) {
        self.installed_ex(url, update, None, result)
    }

    fn installed_ex(
        &self,
        url: String,
        update: bool,
        dev: Option<String>,
        result: Result<(Value, String), String>,
    ) {
        self.release_live(&url);
        let (mut pkg, code) = match result {
            Ok(x) => x,
            Err(e) => {
                self.inner.borrow_mut().pending_import.remove(&url);
                self.inner.borrow_mut().auto_updating.remove(&url);
                self.inner
                    .borrow_mut()
                    .settled(&url, update, Err(e.clone()));
                self.inner.borrow_mut().log(
                    None,
                    LogLevel::Error,
                    format!(
                        "Could not {} {url}: {e}",
                        if update { "update" } else { "install" }
                    ),
                );
                if update {
                    self.clear_updating_by_url(&url);
                }
                return;
            }
        };
        let source_map = pkg.as_object_mut().and_then(|o| {
            o.remove("code");
            o.remove(SOURCE_MAP_KEY)
        });
        let source_map = source_map
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|_| dev.is_some() || is_loopback_url(&url));
        let Some(name) = pkg["name"].as_str().map(str::to_string) else {
            let mut i = self.inner.borrow_mut();
            i.auto_updating.remove(&url);
            i.log(None, LogLevel::Error, format!("{url}.json has no name"));
            i.settled(&url, update, Err(format!("{url}.json has no name")));
            drop(i);
            self.clear_updating_by_url(&url);
            return;
        };
        // A package may not take a name the runtime's own modules use, nor
        // (from another address) a name an installed plugin has: it would
        // replace that module for every plugin, or take over the other
        // plugin's record, settings and files.
        let taken = {
            let i = self.inner.borrow();
            if is_reserved_name(&name) {
                Some(format!(
                    "{url} is named {name}, which is one of the runtime's own modules"
                ))
            } else {
                i.record(&name)
                    .filter(|r| {
                        r.dev.is_none()
                            && dev.is_none()
                            && super::plugin_identity(&r.url) != super::plugin_identity(&url)
                    })
                    .map(|r| {
                        format!(
                            "{url} is named {name}, like the plugin installed from {}; uninstall that one first",
                            r.url
                        )
                    })
            }
        };
        if let Some(e) = taken {
            let mut i = self.inner.borrow_mut();
            i.auto_updating.remove(&url);
            i.updating_plugins.remove(&name);
            i.log(None, LogLevel::Error, format!("Could not install: {e}"));
            i.settled(&url, update, Err(e));
            drop(i);
            // A renamed package's plugin has its old name in the list.
            self.clear_updating_by_url(&url);
            self.sync_updating_plugins();
            return;
        }
        // A plugin that changed its package name keeps its address: the copy
        // under the old name would be a second one of the same plugin.
        let stale: Vec<String> = {
            let i = self.inner.borrow();
            let key = super::plugin_identity(&url);
            i.records
                .iter()
                .filter(|r| {
                    r.name != name
                        && r.dev.is_none()
                        && dev.is_none()
                        && super::plugin_identity(&r.url) == key
                })
                .map(|r| r.name.clone())
                .collect()
        };
        // An update (background check, live or dev reload) of a plugin the
        // user uninstalled while it was being fetched is dropped: it must
        // not come back, enabled. A renamed plugin still has its old record,
        // so its update is not an uninstall.
        if update && stale.is_empty() && self.inner.borrow().record(&name).is_none() {
            let mut i = self.inner.borrow_mut();
            i.auto_updating.remove(&url);
            i.updating_plugins.remove(&name);
            i.log(
                None,
                LogLevel::Info,
                format!("Dropped an update of {name}: it was uninstalled meanwhile"),
            );
            i.settled(
                &url,
                update,
                Err(format!("{name} was uninstalled meanwhile")),
            );
            drop(i);
            self.sync_updating_plugins();
            return;
        }
        // An update that renames a plugin the user turned off leaves it off.
        let stays_off = update && !stale.is_empty() && {
            let i = self.inner.borrow();
            stale
                .iter()
                .all(|n| i.record(n).is_some_and(|r| !r.enabled))
        };
        for old in &stale {
            self.uninstall(old);
        }
        let enabled = {
            let mut i = self.inner.borrow_mut();
            let imported = i.pending_import.remove(&url);
            i.latest.remove(&name);
            if let Some((_, Some(settings))) = &imported
                && let Err(e) = i
                    .storage
                    .set(storage::PLUGIN_STORAGE, &name, settings.clone())
            {
                i.log(
                    Some(&name),
                    LogLevel::Warn,
                    format!("Could not save imported settings: {e}"),
                );
            }
            let path = i.storage.code_path(&name);
            if let Err(e) = storage::write_atomic(&path, code.as_bytes()) {
                i.updating_plugins.remove(&name);
                i.log(None, LogLevel::Error, format!("Could not save {name}: {e}"));
                i.settled(&url, update, Err(format!("Could not save {name}: {e}")));
                drop(i);
                self.sync_updating_plugins();
                return;
            }
            let enabled = match i.record_mut(&name) {
                Some(r) => {
                    r.url = url.clone();
                    r.package = pkg.clone();
                    r.dev = dev.clone();
                    if !update {
                        r.enabled = true;
                    }
                    r.enabled
                }
                None => {
                    i.records.push(PluginRecord {
                        name: name.clone(),
                        url: url.clone(),
                        enabled: !stays_off,
                        package: pkg.clone(),
                        uses_dom: false,
                        has_settings: false,
                        dev: dev.clone(),
                        hide_settings: false,
                        programs: Vec::new(),
                        account_writes: false,
                        grants: Vec::new(),
                        picks: Vec::new(),
                        used: Vec::new(),
                        stored: StoredClaims::default(),
                    });
                    !stays_off
                }
            };
            i.set_source_map(&name, source_map);
            let enabled = match imported {
                Some((on, _)) => {
                    if let Some(r) = i.record_mut(&name) {
                        r.enabled = on;
                    }
                    on
                }
                None => enabled,
            };
            if enabled {
                i.rt(&name).status = Some(PluginStatus::Loading);
            }
            let what = if update {
                format!(
                    "Updated to {}",
                    pkg["version"]
                        .as_str()
                        .or(pkg["hash"].as_str())
                        .unwrap_or("a new build")
                )
            } else {
                format!("Installed from {url}")
            };
            i.log(Some(&name), LogLevel::Info, what);
            if let Some(hide) = i.pending_hide.remove(&url)
                && let Some(r) = i.record_mut(&name)
            {
                r.hide_settings = hide;
                // Told to the page script when the plugin loads.
                i.settings_sent = None;
            }
            if update && i.auto_updating.remove(&url) {
                i.update_seq += 1;
                let seq = i.update_seq;
                i.background_updates.push(super::BackgroundUpdate {
                    seq,
                    name: name.clone(),
                    version: pkg["version"].as_str().map(str::to_string),
                });
                let n = i.background_updates.len();
                if n > 20 {
                    i.background_updates.drain(..n - 20);
                }
            }
            i.settled(&url, update, Ok(name.clone()));
            i.save_records();
            enabled
        };
        if enabled {
            // `load` unloads the running copy first (its unloads run).
            self.load_plugin(&name);
        } else if update {
            self.inner.borrow_mut().updating_plugins.remove(&name);
            self.sync_updating_plugins();
        }
    }

    fn sync_updating_plugins(&self) {
        let names = {
            let mut i = self.inner.borrow_mut();
            let mut names: Vec<String> = i.updating_plugins.iter().cloned().collect();
            names.sort_unstable();
            if names == i.updating_sent {
                return;
            }
            i.updating_sent = names.clone();
            names
        };
        self.host_call("updating_plugins", json!({ "names": names }));
    }

    fn clear_updating_by_url(&self, url: &str) {
        let key = super::plugin_identity(url);
        let removed = {
            let mut i = self.inner.borrow_mut();
            let doomed: Vec<String> = i
                .records
                .iter()
                .filter(|r| super::plugin_identity(&r.url) == key)
                .map(|r| r.name.clone())
                .collect();
            let before = i.updating_plugins.len();
            for n in doomed {
                i.updating_plugins.remove(&n);
            }
            i.updating_plugins.len() != before
        };
        if removed {
            self.sync_updating_plugins();
        }
    }

    /// Forget the plugin's code and record. Its stored data is
    /// [`Self::remove_plugin`]'s.
    fn uninstall(&self, name: &str) {
        self.unload_plugin(name);
        let mut i = self.inner.borrow_mut();
        let path = i.storage.code_path(name);
        let _ = std::fs::remove_file(path);
        i.set_source_map(name, None);
        let urls: Vec<String> = i
            .records
            .iter()
            .filter(|r| r.name == name)
            .map(|r| r.url.clone())
            .collect();
        i.records.retain(|r| r.name != name);
        for url in urls {
            i.pending_import.remove(&url);
            i.pending_hide.remove(&url);
        }
        i.permits.forget(name);
        i.writes.revoke(name);
        i.sync_program_asks.remove(name);
        i.waiting_for_dep.remove(name);
        i.updating_plugins.remove(name);
        i.startup_retried.remove(name);
        i.children.forget_plugin(name);
        i.rts.remove(name);
        i.live.remove(name);
        i.live_off_dev.remove(name);
        i.latest.remove(name);
        i.warned_actions.retain(|(p, _)| p != name);
        i.save_records();
        i.log(None, LogLevel::Info, format!("Uninstalled {name}"));
    }

    /// The user removed a plugin (or it removed itself): everything it left
    /// goes. Its code and record ([`Self::uninstall`]), its data folder
    /// (files, downloaded models, caches), what it kept in the stores
    /// (settings, named stores, `localStorage` items) unless another plugin
    /// uses the same, and its downloads under way and their leftovers.
    /// Disabling a plugin deletes none of this.
    fn remove_plugin(&self, name: &str) {
        let (claims, others) = self.inner.borrow().stored_claims(name);
        // Downloads under way are cut off, and their files go, with the
        // unload.
        self.uninstall(name);
        self.purge_stored(&claims, &others);
        let home = self.inner.borrow().storage.data_dir(name);
        let _ = std::fs::remove_dir_all(&home);
        let runtime = self.inner.borrow().id;
        super::fsops::forget_plugin(runtime, name, &home);
        super::downloads::stop_plugin(runtime, name);
        super::depth::drop_plugin(runtime, name);
    }

    /// Delete what a plugin kept in Luna's stores (its settings, the named
    /// stores it opened, its `localStorage` items) unless another plugin
    /// uses the same, and drop the objects the JS side opened from them.
    /// Shared by removing a plugin and by [`Self::reset_plugin`]. Returns
    /// what was deleted.
    fn purge_stored(&self, claims: &StoredClaims, others: &[StoredClaims]) -> StoredClaims {
        let doomed = {
            let others: Vec<&StoredClaims> = others.iter().collect();
            claims.alone(&others)
        };
        self.inner.borrow_mut().storage.purge(&doomed);
        // The shims keep each opened setting object (and a save waiting to
        // run) for the next `getPluginStorage`; a reinstall or a reset must
        // not get the old values back from them.
        self.host_call(
            "forget_storage",
            json!({
                "settings": doomed.settings,
                "stores": doomed.stores,
                "local": doomed.local,
            }),
        );
        doomed
    }

    /// Put a plugin back to how it was when installed: its settings, stores,
    /// `localStorage` items and permission answers (Always included) are
    /// cleared, then it runs again with its defaults. It stays installed and
    /// keeps its enabled state, its code and its data folder (downloaded
    /// models are not settings). A setting or store another plugin also used
    /// stays, as when removing.
    fn reset_plugin(&self, name: &str) {
        let (claims, others, enabled) = {
            let i = self.inner.borrow();
            let Some(r) = i.record(name) else { return };
            let (claims, others) = i.stored_claims(name);
            (claims, others, r.enabled)
        };
        // Stopping first: the plugin's unloads run (and may save) before its
        // stores are cleared, not after.
        self.unload_plugin(name);
        let doomed = self.purge_stored(&claims, &others);
        {
            let mut i = self.inner.borrow_mut();
            if let Some(r) = i.record_mut(name) {
                r.programs.clear();
                r.account_writes = false;
                r.grants.clear();
                r.picks.clear();
                r.used.clear();
                r.uses_dom = false;
                // What another plugin shares is still claimed by this one.
                r.stored.settings.retain(|k| !doomed.settings.contains(k));
                r.stored.stores.retain(|k| !doomed.stores.contains(k));
                r.stored.local.retain(|k| !doomed.local.contains(k));
            }
            i.permits.forget(name);
            i.writes.revoke(name);
            i.children.forget_plugin(name);
            super::fsops::forget_picks(i.id, name);
            // The settings box described the values just cleared.
            {
                let rt = i.rt(name);
                rt.settings = None;
                rt.uses_dom = false;
            }
            i.save_records();
            i.log(Some(name), LogLevel::Info, "Reset to its defaults".into());
            i.dirty = true;
            i.publish();
        }
        if enabled {
            self.load_plugin(name);
        }
    }

    fn check_updates(&self, apply: bool) {
        let list: Vec<(String, String, Option<String>)> = {
            let i = self.inner.borrow();
            let retired: &[(String, String)] = if i.cfg.default_stores {
                &i.cfg.retired_stores
            } else {
                &[]
            };
            i.records
                .iter()
                .filter(|r| r.dev.is_none())
                .map(|r| match super::migrated_plugin_url(retired, &r.url) {
                    // Installed from a store address TidaLuna no longer lists:
                    // look at the same plugin in its replacement, and move
                    // there if it is the same plugin (below).
                    Some(new) => (r.name.clone(), new, Some(r.url.clone())),
                    None => (r.name.clone(), r.url.clone(), None),
                })
                .collect()
        };
        if apply {
            {
                let mut i = self.inner.borrow_mut();
                for (name, _, _) in &list {
                    i.updating_plugins.insert(name.clone());
                }
            }
            self.sync_updating_plugins();
        }
        for (name, url, from) in list {
            self.spawn_fetch(move |c| Fetched::UpdateInfo {
                name,
                url: url.clone(),
                from,
                apply,
                result: get_json(&c, &format!("{url}.json")),
            });
        }
    }

    fn update_info(
        &self,
        name: String,
        url: String,
        from: Option<String>,
        apply: bool,
        result: Result<Value, String>,
    ) {
        let pkg = match result {
            Ok(p) => p,
            Err(e) => {
                {
                    let mut i = self.inner.borrow_mut();
                    if apply {
                        i.updating_plugins.remove(&name);
                    }
                    i.log(
                        Some(&name),
                        LogLevel::Debug,
                        format!("Update check failed: {e}"),
                    );
                }
                if apply {
                    self.sync_updating_plugins();
                }
                return;
            }
        };
        if let Some(from) = from {
            // The plugin keeps its name, so its settings, storage and
            // permissions (all kept by name) stay with it; only where it
            // updates from changes. A replacement that answers with another
            // plugin, or a record that changed meanwhile, leaves it be.
            let mut i = self.inner.borrow_mut();
            let same = pkg["name"].as_str() == Some(name.as_str());
            let Some(r) = i.record_mut(&name) else {
                if apply {
                    i.updating_plugins.remove(&name);
                }
                drop(i);
                if apply {
                    self.sync_updating_plugins();
                }
                return;
            };
            if r.url != from || r.dev.is_some() {
                if apply {
                    i.updating_plugins.remove(&name);
                }
                drop(i);
                if apply {
                    self.sync_updating_plugins();
                }
                return;
            }
            if !same {
                if apply {
                    i.updating_plugins.remove(&name);
                }
                i.log(
                    Some(&name),
                    LogLevel::Debug,
                    format!("Stays on {from}: {url} is another plugin"),
                );
                drop(i);
                if apply {
                    self.sync_updating_plugins();
                }
                return;
            }
            if let Some(r) = i.record_mut(&name) {
                r.url = url.clone();
            }
            i.save_records();
            i.dirty = true;
            i.log(
                Some(&name),
                LogLevel::Info,
                format!("Now updates from {url} (TidaLuna's store)"),
            );
        }
        let Some(current) = self
            .inner
            .borrow()
            .record(&name)
            .map(|r| r.package["hash"].as_str().map(str::to_string))
        else {
            // Uninstalled while the check was out.
            if apply {
                self.inner.borrow_mut().updating_plugins.remove(&name);
                self.sync_updating_plugins();
            }
            return;
        };
        let new = pkg["hash"].as_str().map(str::to_string);
        if new.is_some() && new != current {
            if let Some(n) = &new {
                let mut i = self.inner.borrow_mut();
                i.latest.insert(name.clone(), n.clone());
                i.dirty = true;
            }
            if apply {
                self.inner.borrow_mut().auto_updating.insert(url.clone());
                self.install(&url, true);
            }
        } else {
            let mut i = self.inner.borrow_mut();
            if apply {
                i.updating_plugins.remove(&name);
            }
            if i.latest.remove(&name).is_some() {
                i.dirty = true;
            }
            drop(i);
            if apply {
                self.sync_updating_plugins();
            }
        }
    }

    fn install_dev(&self, source: &str) {
        let sources = match dev_sources(source) {
            Ok(s) => s,
            Err(e) => {
                self.inner.borrow_mut().log(None, LogLevel::Error, e);
                return;
            }
        };
        for s in sources {
            {
                let mut i = self.inner.borrow_mut();
                i.log(None, LogLevel::Info, "Installing a dev plugin".to_string());
                if !s.starts_with("http") {
                    i.dev_stamps.insert(s.clone(), dev_stamp(&s));
                }
                i.dev_busy.insert(s.clone());
            }
            let src = s.clone();
            self.spawn_fetch(move |c| Fetched::Dev {
                result: read_dev(&c, &src, None),
                source: src,
                poll: false,
            });
        }
    }

    fn has_dev(&self) -> bool {
        self.inner.borrow().records.iter().any(|r| r.dev.is_some())
    }

    /// Live reload: look for changes in each dev source.
    fn poll_dev(&self) {
        let sources: Vec<String> = self
            .inner
            .borrow()
            .records
            .iter()
            .filter(|r| r.enabled && !self.inner.borrow().live_off_dev.contains(&r.name))
            .filter_map(|r| r.dev.clone())
            .collect();
        for s in sources {
            {
                let mut i = self.inner.borrow_mut();
                if i.dev_busy.contains(&s) {
                    continue;
                }
                if !s.starts_with("http") {
                    let stamp = dev_stamp(&s);
                    if i.dev_stamps.get(&s) == Some(&stamp) {
                        continue;
                    }
                    i.dev_stamps.insert(s.clone(), stamp);
                }
                i.dev_busy.insert(s.clone());
            }
            let src = s.clone();
            let known = self
                .inner
                .borrow()
                .records
                .iter()
                .find(|r| r.dev.as_deref() == Some(s.as_str()))
                .and_then(|r| r.package["hash"].as_str().map(str::to_string));
            self.spawn_fetch(move |c| Fetched::Dev {
                result: read_dev(&c, &src, known.as_deref()),
                source: src,
                poll: true,
            });
        }
    }

    fn dev_fetched(&self, source: String, poll: bool, result: Result<(Value, String), String>) {
        self.inner.borrow_mut().dev_busy.remove(&source);
        if poll {
            match &result {
                Err(_) => {
                    // Probably caught mid-write; look again next time.
                    self.inner.borrow_mut().dev_stamps.remove(&source);
                    return;
                }
                Ok((pkg, _)) => {
                    let current = self
                        .inner
                        .borrow()
                        .records
                        .iter()
                        .find(|r| r.dev.as_deref() == Some(source.as_str()))
                        .and_then(|r| r.package["hash"].as_str().map(str::to_string));
                    if current.as_deref() == pkg["hash"].as_str() {
                        return;
                    }
                }
            }
        }
        self.installed_ex(source.clone(), poll, Some(source), result);
    }

    fn refresh_stores(&self) {
        self.refresh_dev_store();
        let stores = self.inner.borrow().stores.clone();
        for s in stores {
            self.refresh_store(&s);
        }
    }

    fn refresh_store(&self, url: &str) {
        if !is_secure_source(url) {
            let mut i = self.inner.borrow_mut();
            let e = insecure_source_error(url);
            i.store_info.insert(
                url.to_string(),
                StoreInfo {
                    url: url.to_string(),
                    name: None,
                    description: None,
                    plugins: Vec::new(),
                    loading: false,
                    error: Some(e),
                    author: None,
                    author_url: None,
                    author_avatar: None,
                    homepage: None,
                },
            );
            i.dirty = true;
            return;
        }
        {
            let mut i = self.inner.borrow_mut();
            let e = i.store_info.entry(url.to_string()).or_insert(StoreInfo {
                url: url.to_string(),
                name: None,
                description: None,
                plugins: Vec::new(),
                loading: true,
                error: None,
                author: None,
                author_url: None,
                author_avatar: None,
                homepage: None,
            });
            e.loading = true;
            i.dirty = true;
        }
        let u = url.to_string();
        self.spawn_fetch(move |c| Fetched::Store {
            url: u.clone(),
            result: fetch_store(&c, &u),
        });
    }

    fn handle_event(&self, ev: LunaEvent) {
        if let LunaEvent::OpenUrl(u) = &ev {
            if let Err(f) = self.call(
                "__luna_ipc",
                vec![
                    Arg::S("__Luna.openUrl".into()),
                    Arg::S(json!([u]).to_string()),
                ],
            ) {
                self.on_failure(f);
            }
            self.pump();
            return;
        }
        let host = self.inner.borrow().host.clone();
        let snap = host.playback();
        if let Some((kind, payload)) = event_action(&ev, &snap)
            && let Err(f) = self.call(
                "__luna_dispatch",
                vec![Arg::S(kind), Arg::S(payload.to_string())],
            )
        {
            self.on_failure(f);
        }
        self.pump();
    }

    /// Handle one message; false means stop.
    fn handle(&self, msg: Msg) -> bool {
        // Host trees coalesce: only the newest is reconciled, but always
        // before anything else that may read the document.
        if let Msg::DomSync = msg {
            return true;
        }
        // Only sync pending host trees before messages that observe or
        // synchronize with the DOM, not before background I/O or 1 Hz ticks.
        if !matches!(
            msg,
            Msg::Event(LunaEvent::Position(_))
                | Msg::Net(_)
                | Msg::Ws(_)
                | Msg::Child(_)
                | Msg::Fork(_)
                | Msg::Worker(_)
                | Msg::Fetched(_)
                | Msg::OpDone { .. }
        ) {
            self.apply_dom_sync_in_order();
        }
        if is_user_gesture(&msg) {
            self.inner.borrow_mut().gesture_at = Some(Instant::now());
        }
        match msg {
            Msg::Event(ev) => {
                if let LunaEvent::PlaybackState(st) = &ev {
                    let playing = *st == super::host::PlaybackState::Playing;
                    let i = self.inner.borrow();
                    i.worker_pace.playing.store(playing, Ordering::Relaxed);
                    if playing {
                        i.workers.wake_all();
                    }
                }
                self.handle_event(ev);
            }
            Msg::Install(url) => self.install(&url, false),
            Msg::Update(url) => {
                self.inner
                    .borrow_mut()
                    .asked_updates
                    .insert(normalize_plugin_url(&url));
                self.install(&url, true);
            }
            Msg::Uninstall(name) => self.remove_plugin(&name),
            Msg::SetEnabled(name, on) => self.set_enabled(&name, on),
            Msg::ResetPlugin(name) => self.reset_plugin(&name),
            Msg::Reload(name) => {
                let should_load = {
                    let mut i = self.inner.borrow_mut();
                    if i.record(&name).is_some_and(|r| r.enabled) {
                        i.rt(&name).stopped_for_session = false;
                        true
                    } else if matches!(
                        i.rts.get(&name).and_then(|rt| rt.status.as_ref()),
                        Some(PluginStatus::Failed(_))
                    ) {
                        if let Some(r) = i.record_mut(&name) {
                            r.enabled = true;
                        }
                        i.save_records();
                        i.rt(&name).stopped_for_session = false;
                        true
                    } else {
                        false
                    }
                };
                if should_load {
                    self.load_plugin(&name);
                }
            }
            Msg::CheckUpdates => self.check_updates(true),
            Msg::LookForUpdates => self.check_updates(false),
            Msg::InstallDev(source) => self.install_dev(&source),
            Msg::Import {
                url,
                enabled,
                storage,
            } => {
                let url = normalize_plugin_url(&url);
                self.inner
                    .borrow_mut()
                    .pending_import
                    .insert(url.clone(), (enabled, storage));
                self.install(&url, false);
            }
            Msg::AddStore(url) => {
                let url = normalize_store_url(&url);
                {
                    let mut i = self.inner.borrow_mut();
                    if !i.stores.contains(&url) {
                        i.stores.push(url.clone());
                        i.save_stores();
                    }
                }
                self.refresh_store(&url);
            }
            Msg::RemoveStore(url) => {
                let url = normalize_store_url(&url);
                let mut i = self.inner.borrow_mut();
                if !(i.cfg.default_stores && super::is_pinned_store(&url)) {
                    i.stores.retain(|s| *s != url);
                    i.store_info.remove(&url);
                    i.save_stores();
                }
            }
            Msg::RefreshStores => self.refresh_stores(),
            Msg::RefreshDevStore => self.refresh_dev_store(),
            Msg::SetLiveReload(name, on) => self.set_live_reload(&name, on),
            Msg::SetHideSettings(name, hide) => {
                {
                    let mut i = self.inner.borrow_mut();
                    if let Some(r) = i.record_mut(&name)
                        && r.hide_settings != hide
                    {
                        r.hide_settings = hide;
                        i.save_records();
                    }
                }
                self.sync_settings_view();
            }
            Msg::SettingsOpen(open) => {
                self.inner.borrow_mut().settings_open = open;
                self.sync_settings_view();
            }
            Msg::InstallTheme(url) => self.install_theme(&url),
            Msg::SetThemeEnabled(url, on) => self.set_theme_enabled(&url, on),
            Msg::ReloadTheme(url) => self.reload_theme(&url),
            Msg::UninstallTheme(url) => self.uninstall_theme(&url),
            Msg::DisableThemes => self.disable_themes(),
            Msg::SetDevLog(log) => self.set_dev_log(log),
            Msg::ExportSettings { path, include_code } => {
                let r = self.export_settings(&path, include_code);
                self.inner.borrow_mut().finish_transfer(r);
            }
            Msg::ImportSettings(path) => {
                let r = self.import_settings(&path);
                self.inner.borrow_mut().finish_transfer(r);
            }
            Msg::ResetAll => {
                self.reset_all();
                self.inner
                    .borrow_mut()
                    .finish_transfer(Ok("Luna plugins, settings and themes were removed".into()));
            }
            Msg::Fetched(Fetched::DevStore(result)) => {
                let mut i = self.inner.borrow_mut();
                i.dev_store = result.ok().map(|mut s| {
                    s.name = Some(format!(
                        "{} [DEV]",
                        s.name.as_deref().unwrap_or("Unknown Store")
                    ));
                    s
                });
                i.dirty = true;
            }
            Msg::Fetched(Fetched::Theme {
                url,
                result,
                base,
                reload,
            }) => self.theme_fetched(url, result, base, reload),
            Msg::Fetched(Fetched::LiveCheck { name, url, result }) => {
                self.live_checked(name, url, result)
            }
            Msg::SettingsInput { plugin, id, value } => {
                let what = match value {
                    SettingValue::Field(_) => "field",
                    _ => "value",
                };
                self.host_call(
                    "settings_input",
                    json!({ "name": plugin, "id": id, what: value.to_json() }),
                );
            }
            Msg::ContextMenu(target) => {
                let (kind, ids) = match target {
                    ContextTarget::Tracks(ids) => ("tracks", ids),
                    ContextTarget::Album(id) => ("album", vec![id]),
                    ContextTarget::Playlist(id) => ("playlist", vec![id]),
                    ContextTarget::Artist(id) => ("artist", vec![id]),
                    ContextTarget::Mix(id) => ("mix", vec![id]),
                    ContextTarget::AddTo(id) => ("add_to", vec![id]),
                    ContextTarget::UserProfile => ("user_profile", vec![]),
                };
                self.host_call("context_menu", json!({ "kind": kind, "ids": ids }));
            }
            Msg::ContextClick(id) => self.host_call("context_click", json!({ "id": id })),
            Msg::OpDone { id, ok, json } => {
                // The op may have been a file dialog.
                self.inner.borrow_mut().save_picks();
                // A dedicated worker's or forked process's op goes back to it.
                // Workers claim ids <= worker::FIRST_OP (-2_000_000), below forks (-1_000_000).
                let json = self.inner.borrow_mut().workers.op_done(id, ok, json);
                let json = json.and_then(|j| self.inner.borrow_mut().forks.op_done(id, ok, j));
                if let Some(json) = json {
                    if let Err(f) =
                        self.call("__luna_resolve", vec![Arg::N(id), Arg::B(ok), Arg::S(json)])
                    {
                        self.on_failure(f);
                    }
                    self.pump();
                }
            }
            Msg::Net(mut ev) => {
                let last = ev.kind == "close";
                let mine = {
                    let mut i = self.inner.borrow_mut();
                    if ev.kind == "listening"
                        && let Ok(port) = ev.data.trim().parse::<u16>()
                        && let Some(owner) = i.listener_owners.get(&ev.handle).cloned()
                    {
                        i.listening_ports.insert(ev.handle, (owner, port));
                    }
                    if last {
                        i.net.forget(ev.handle);
                        i.listener_owners.remove(&ev.handle);
                        i.listening_ports.remove(&ev.handle);
                    }
                    if let Some(a) = ev.accepted.take() {
                        let accepted = a.handle;
                        i.net.adopt(ev.handle, a);
                        if let Some(fork) = i.forks.routed(ForkRoute::Net, ev.handle) {
                            i.forks.route(ForkRoute::Net, accepted, fork);
                        }
                    }
                    let msg = ToChild::Net {
                        handle: ev.handle,
                        kind: ev.kind,
                        data: std::mem::take(&mut ev.data),
                    };
                    i.forks.forward(ForkRoute::Net, ev.handle, msg, last)
                };
                if let Some(ToChild::Net { handle, kind, data }) = mine {
                    if let Err(f) = self.call(
                        "__luna_net",
                        vec![Arg::N(handle as f64), Arg::S(kind.into()), Arg::S(data)],
                    ) {
                        self.on_failure(f);
                    }
                    self.pump();
                }
            }
            Msg::Ws(mut ev) => {
                if ev.kind == "close" {
                    self.inner.borrow_mut().ws.forget(ev.handle);
                }
                let args = vec![
                    Arg::N(ev.handle as f64),
                    Arg::S(ev.kind.into()),
                    Arg::S(std::mem::take(&mut ev.data)),
                    Arg::N(ev.code as f64),
                    Arg::B(ev.was_clean),
                ];
                if let Err(f) = self.call("__luna_ws", args) {
                    self.on_failure(f);
                }
                self.pump();
            }
            Msg::Child(ev) => {
                let last = ev.kind == "close";
                let mine = {
                    let mut i = self.inner.borrow_mut();
                    if last {
                        i.children.forget(ev.handle);
                    }
                    let handle = ev.handle;
                    i.forks
                        .forward(ForkRoute::Child, handle, ToChild::Child(ev), last)
                };
                if let Some(ToChild::Child(mut ev)) = mine {
                    let args = vec![
                        Arg::N(ev.handle as f64),
                        Arg::S(ev.kind.into()),
                        Arg::S(std::mem::take(&mut ev.data)),
                    ];
                    drop(ev);
                    if let Err(f) = self.call("__luna_child", args) {
                        self.on_failure(f);
                    }
                    self.pump();
                }
            }
            Msg::Fork(m) => self.fork_msg(m),
            Msg::Worker(m) => self.worker_msg(m),
            Msg::Page(m) => self.page_msg(m),
            Msg::ProgramAnswer { id, choice } => {
                let notify = notifier(self.inner.borrow().tx.clone());
                let reload_plugin = {
                    let mut i = self.inner.borrow_mut();
                    let req_plugin = i
                        .children
                        .requests()
                        .into_iter()
                        .find(|r| r.id == id)
                        .map(|r| r.plugin);
                    if let Some((plugin, program)) = i.children.answer(id, choice, &notify) {
                        let added = match i.record_mut(&plugin) {
                            Some(r)
                                if !r.programs.iter().any(|p| child::same_program(p, &program)) =>
                            {
                                r.programs.push(program.clone());
                                true
                            }
                            _ => false,
                        };
                        if added {
                            i.save_records();
                        }
                        i.log(
                            Some(&plugin),
                            LogLevel::Info,
                            format!("Allowed to run {program} from now on"),
                        );
                    }
                    let should_reload = req_plugin.filter(|p| {
                        let had_sync_ask = i.sync_program_asks.remove(p);
                        let still_loading = i
                            .rts
                            .get(p)
                            .is_some_and(|rt| matches!(rt.status, Some(PluginStatus::Loading)));
                        if had_sync_ask
                            && choice == super::ProgramChoice::Deny
                            && i.rts.get(p).is_some_and(|rt| {
                                matches!(rt.status, Some(PluginStatus::Failed(_)))
                            })
                        {
                            i.rt(p).status = Some(PluginStatus::Failed(
                                "Permission to run the program was denied".into(),
                            ));
                        }
                        had_sync_ask
                            && !still_loading
                            && matches!(
                                choice,
                                super::ProgramChoice::Once | super::ProgramChoice::Always
                            )
                            && i.record(p).is_some_and(|r| r.enabled)
                    });
                    i.dirty = true;
                    i.publish();
                    should_reload
                };
                if let Some(plugin) = reload_plugin {
                    self.load_plugin(&plugin);
                }
            }
            Msg::PermissionAnswer { id, choice } => {
                let mut i = self.inner.borrow_mut();
                let mut clear_plugin = None;
                let mut ready_local: Vec<(u64, String)> = Vec::new();
                if let Some(answer) = i.permits.answer(id, choice) {
                    let mut added = false;
                    if answer.always
                        && let Some(r) = i.record_mut(&answer.plugin)
                        && !r.grants.contains(&answer.access)
                    {
                        r.grants.push(answer.access.clone());
                        r.grants.sort();
                        added = true;
                    }
                    if added {
                        i.save_records();
                    }
                    let what = answer.access.log_name();
                    i.log(
                        Some(&answer.plugin),
                        LogLevel::Info,
                        match (answer.allowed, answer.always) {
                            (true, true) => format!("Allowed to {what} from now on"),
                            (true, false) => format!("Allowed to {what} until it stops"),
                            (false, _) => format!("Not allowed to {what}"),
                        },
                    );
                    let result = if answer.allowed {
                        (true, json!(true))
                    } else {
                        (false, json!(denied(&answer.access)))
                    };
                    // The exclusive output a plugin's dispatch asked for
                    // is switched on once the user allows it.
                    if answer.allowed && answer.access == super::Access::ExclusiveOutput {
                        i.used(&answer.plugin, Permission::ExclusiveOutput);
                        let host = i.host.clone();
                        host.command(HostCommand::SetExclusiveMode(true));
                    }
                    if answer.allowed && answer.access == super::Access::OpenApi {
                        i.used(&answer.plugin, Permission::TidalOpenApi);
                    }
                    if answer.allowed && answer.access == super::Access::SaveAudio {
                        i.used(&answer.plugin, Permission::SaveAudio);
                    }
                    if answer.access == super::Access::LocalPlayback {
                        if answer.allowed {
                            i.used(&answer.plugin, Permission::LocalPlayback);
                        }
                        let mut kept = Vec::with_capacity(i.pending_local_permits.len());
                        let drained = std::mem::take(&mut i.pending_local_permits);
                        for pending in drained {
                            if pending.plugin != answer.plugin {
                                kept.push(pending);
                                continue;
                            }
                            if answer.allowed {
                                let req_id = i.next_local_playback;
                                i.next_local_playback = i.next_local_playback.saturating_add(1);
                                let track_id = pending.track_id.clone();
                                i.inflight_local_playback.insert(req_id, pending);
                                ready_local.push((req_id, track_id));
                            } else {
                                let _ = pending.reply.send(Err(denied(&answer.access)));
                            }
                        }
                        i.pending_local_permits = kept;
                    }
                    if answer.allowed
                        && matches!(
                            answer.access,
                            super::Access::SaveAudio | super::Access::OpenApi
                        )
                    {
                        clear_plugin = Some(answer.plugin);
                    }
                    for op in answer.ops {
                        if op == super::permits::NO_OP {
                            continue;
                        }
                        let _ = i.tx.send(Msg::OpDone {
                            id: op,
                            ok: result.0,
                            json: result.1.to_string(),
                        });
                    }
                }
                i.dirty = true;
                i.publish();
                drop(i);
                if let Some(plugin) = clear_plugin {
                    self.host_call("clear_tidal_fetches", json!({ "plugin": plugin }));
                }
                for (req_id, track_id) in ready_local {
                    self.host_call(
                        "resolve_local_playback",
                        json!({ "id": req_id, "trackId": track_id }),
                    );
                }
            }
            Msg::RevokePermission { plugin, access } => {
                let mut i = self.inner.borrow_mut();
                i.permits.revoke(&plugin, &access);
                let perm = access.permission();
                let still_has_once = i
                    .permits
                    .all_once()
                    .get(&plugin)
                    .is_some_and(|list| list.iter().any(|a| a.permission() == perm));
                let had = i.record_mut(&plugin).is_some_and(|r| {
                    let before_g = r.grants.len();
                    r.grants.retain(|g| *g != access);
                    let still_has_always = r.grants.iter().any(|g| g.permission() == perm);
                    let before_u = r.used.len();
                    if !still_has_always && !still_has_once {
                        r.used.retain(|p| *p != perm);
                    }
                    r.grants.len() != before_g || r.used.len() != before_u
                });
                if had {
                    i.save_records();
                }
                // What the permission carried stops with it.
                match &access {
                    super::Access::GlobalShortcuts => i.hotkeys.close_plugin(&plugin),
                    super::Access::Pipe { path } => i.net.close_pipe(&plugin, path),
                    super::Access::SaveAudio => super::audio::close_plugin(i.id, &plugin),
                    super::Access::LocalPlayback => {
                        i.fail_local_playback(Some(&plugin), &denied(&access));
                    }
                    super::Access::Credentials
                    | super::Access::ExclusiveOutput
                    | super::Access::OpenApi => {}
                }
                let clear_fetches =
                    matches!(access, super::Access::SaveAudio | super::Access::OpenApi);
                let what = access.log_name();
                i.log(
                    Some(&plugin),
                    LogLevel::Info,
                    format!("No longer allowed to {what}"),
                );
                i.dirty = true;
                i.publish();
                drop(i);
                if clear_fetches {
                    self.host_call("clear_tidal_fetches", json!({ "plugin": plugin }));
                }
            }
            Msg::ClearDenied { plugin } => {
                let (cleared, should_reload) = {
                    let mut i = self.inner.borrow_mut();
                    let cleared = i.permits.clear_denied(&plugin);
                    let cleared_programs = i.children.clear_denied(&plugin);
                    let cleared_writes = i.writes.clear_denied(&plugin);
                    if !cleared.is_empty() || cleared_programs || cleared_writes {
                        i.log(
                            Some(&plugin),
                            LogLevel::Info,
                            "Cleared denied permissions; the plugin will ask again".into(),
                        );
                    }
                    let should_reload = i.record(&plugin).is_some_and(|r| r.enabled);
                    i.dirty = true;
                    i.publish();
                    (cleared, should_reload)
                };
                if cleared
                    .iter()
                    .any(|a| matches!(a, super::Access::SaveAudio | super::Access::OpenApi))
                {
                    self.host_call("clear_tidal_fetches", json!({ "plugin": plugin }));
                }
                if should_reload {
                    self.load_plugin(&plugin);
                }
            }
            Msg::DeliverToPlugin { plugin, events } => {
                let host = self.inner.borrow().host.clone();
                let snap = host.playback();
                let mut actions = Vec::new();
                for ev in events {
                    if let Some((kind, payload)) = event_action(&ev, &snap) {
                        actions.push(json!({ "type": kind, "payload": payload }));
                    }
                }
                if !actions.is_empty() {
                    self.host_call(
                        "deliver_to_plugin",
                        json!({ "plugin": plugin, "actions": actions }),
                    );
                }
            }
            Msg::Hotkey {
                plugin,
                accelerator,
            } => self.host_call(
                "shortcut",
                json!({ "plugin": plugin, "accelerator": accelerator }),
            ),
            Msg::RevokeAccountWrites(plugin) => {
                let mut i = self.inner.borrow_mut();
                let had = i.record_mut(&plugin).is_some_and(|r| {
                    let had_w = r.account_writes;
                    r.account_writes = false;
                    let before_u = r.used.len();
                    r.used.retain(|p| *p != Permission::AccountWrites);
                    had_w || r.used.len() != before_u
                });
                if had {
                    i.save_records();
                }
                i.writes.revoke(&plugin);
                i.log(
                    Some(&plugin),
                    LogLevel::Info,
                    "No longer allowed to change the account's playlists and favourites"
                        .to_string(),
                );
                i.dirty = true;
                i.publish();
            }
            Msg::BoxAnswer { id, button } => {
                let (known, install) = {
                    let mut i = self.inner.borrow_mut();
                    let install = i
                        .boxes
                        .iter()
                        .find(|b| b.id == id)
                        .and_then(|b| b.install.clone().map(|u| (b.plugin.clone(), u)));
                    let before = i.boxes.len();
                    i.boxes.retain(|b| b.id != id);
                    i.dirty = true;
                    i.publish();
                    (i.boxes.len() != before, install)
                };
                // The question was whether to install a plugin: the first
                // button does it, here, not in the asking plugin's code.
                if let Some((asker, url)) = install {
                    if button == Some(0) {
                        self.inner.borrow_mut().log(
                            Some(&asker),
                            LogLevel::Info,
                            format!("Installing {url} as you allowed"),
                        );
                        self.install(&url, false);
                    } else {
                        self.inner.borrow_mut().log(
                            Some(&asker),
                            LogLevel::Info,
                            format!("You did not allow installing {url}"),
                        );
                    }
                }
                if known {
                    self.host_call("dialog", json!({ "id": id, "button": button }));
                }
            }
            Msg::RevokeProgram { plugin, program } => {
                let mut i = self.inner.borrow_mut();
                i.children.revoke(&plugin, &program);
                let still_has_once = i
                    .children
                    .all_once()
                    .get(&plugin)
                    .is_some_and(|list| !list.is_empty());
                let had = i.record_mut(&plugin).is_some_and(|r| {
                    let before = r.programs.len();
                    r.programs.retain(|p| !child::same_program(p, &program));
                    let before_u = r.used.len();
                    if r.programs.is_empty() && !still_has_once {
                        r.used.retain(|p| *p != Permission::RunPrograms);
                    }
                    r.programs.len() != before || r.used.len() != before_u
                });
                if had {
                    i.save_records();
                }
                i.log(
                    Some(&plugin),
                    LogLevel::Info,
                    format!("No longer allowed to run {program}"),
                );
                i.dirty = true;
                i.publish();
            }
            Msg::Fetched(Fetched::Package {
                url,
                update,
                result,
            }) => self.installed(url, update, result),
            Msg::Fetched(Fetched::UpdateInfo {
                name,
                url,
                from,
                apply,
                result,
            }) => self.update_info(name, url, from, apply, result),
            Msg::Fetched(Fetched::Dev {
                source,
                poll,
                result,
            }) => self.dev_fetched(source, poll, result),
            Msg::Fetched(Fetched::Store { url, result }) => {
                let mut i = self.inner.borrow_mut();
                match (result, i.store_info.get_mut(&url)) {
                    (Ok(info), _) => {
                        i.store_info.insert(url, info);
                    }
                    // What it listed before stays: that it cannot be reached
                    // now takes nothing off it.
                    (Err(e), Some(info)) => {
                        info.loading = false;
                        info.error = Some(e);
                    }
                    // Removed meanwhile.
                    (Err(_), None) => {}
                }
                i.dirty = true;
            }
            Msg::Sync(reply) => {
                self.apply_dom_sync_in_order();
                self.tick();
                // Everything up to now is visible (and saved) once `sync`
                // returns.
                let mut i = self.inner.borrow_mut();
                i.storage.flush();
                if i.logs_dirty {
                    i.dirty = true;
                    i.publish();
                }
                drop(i);
                let _ = reply.send(());
            }
            Msg::Dispatch {
                kind,
                payload,
                reply,
            } => {
                let go = match self.call(
                    "__luna_dispatch",
                    vec![Arg::S(kind), Arg::S(payload.to_string())],
                ) {
                    Ok(v) => v.as_bool().unwrap_or(true),
                    Err(f) => {
                        self.on_failure(f);
                        true
                    }
                };
                self.pump();
                let _ = reply.send(go);
            }
            Msg::DomEvent(ev, number, reply) => {
                let cancelled = self.dom_event(ev);
                if let Some(reply) = reply {
                    let _ = reply.send(cancelled);
                }
                let mut inner = self.inner.borrow_mut();
                inner.events_done = inner.events_done.max(number);
                drop(inner);
                self.apply_dom_sync_in_order();
            }
            Msg::Hidden(hidden) => {
                let minimized = {
                    let i = self.inner.borrow();
                    i.worker_pace.hidden.store(hidden, Ordering::Relaxed);
                    if !hidden {
                        i.workers.wake_all();
                    }
                    i.host.playback().window.minimized
                };
                self.host_call(
                    "visibility",
                    json!({ "hidden": hidden, "minimized": minimized }),
                );
            }
            Msg::Focused(focused) => {
                let minimized = {
                    let i = self.inner.borrow();
                    i.worker_pace.focused.store(focused, Ordering::Relaxed);
                    i.host.playback().window.minimized
                };
                self.host_call(
                    "focus",
                    json!({ "focused": focused, "minimized": minimized }),
                );
            }
            Msg::Screens => self.host_call("screen", Value::Null),
            Msg::Editor { window, text } => self.host_call(
                "editor",
                json!({ "window": window, "closed": text.is_none(), "text": text }),
            ),
            Msg::ResolveLocalPlayback {
                plugin,
                track_id,
                quality,
                reply,
            } => {
                let dispatch = {
                    let mut i = self.inner.borrow_mut();
                    if i.record(&plugin).is_none() {
                        let _ = reply.send(Err("the plugin is no longer loaded".into()));
                        None
                    } else {
                        match i.permits.ask(
                            &plugin,
                            super::Access::LocalPlayback,
                            None,
                            super::permits::NO_OP,
                        ) {
                            super::permits::Standing::Allowed => {
                                i.used(&plugin, Permission::LocalPlayback);
                                let req_id = i.next_local_playback;
                                i.next_local_playback = i.next_local_playback.saturating_add(1);
                                i.inflight_local_playback.insert(
                                    req_id,
                                    PendingLocalPlayback {
                                        plugin,
                                        track_id: track_id.clone(),
                                        quality,
                                        reply,
                                    },
                                );
                                Some((req_id, track_id))
                            }
                            super::permits::Standing::Ask => {
                                i.pending_local_permits.push(PendingLocalPlayback {
                                    plugin,
                                    track_id,
                                    quality,
                                    reply,
                                });
                                i.dirty = true;
                                i.publish();
                                None
                            }
                            super::permits::Standing::Denied => {
                                let _ = reply.send(Err(denied(&super::Access::LocalPlayback)));
                                None
                            }
                        }
                    }
                };
                if let Some((req_id, track_id)) = dispatch {
                    self.host_call(
                        "resolve_local_playback",
                        json!({ "id": req_id, "trackId": track_id }),
                    );
                }
            }
            Msg::ThemePalette(palette) => {
                if let Ok(json) = serde_json::to_string(&palette) {
                    if let Err(f) = self.call("__luna_theme", vec![Arg::S(json)]) {
                        self.on_failure(f);
                    }
                    self.pump();
                }
            }
            Msg::DomSync => {}
            Msg::Shutdown => return false,
        }
        true
    }

    fn shutdown(&self) {
        let names: Vec<String> = self
            .inner
            .borrow()
            .records
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.name.clone())
            .collect();
        for n in &names {
            let _ = self.call(
                "__luna_host",
                vec![
                    Arg::S("unload".into()),
                    Arg::S(json!({ "name": n, "quiet": true }).to_string()),
                ],
            );
        }
        // Give async unloads (up to Luna's 5 s each) a moment.
        let end = Instant::now() + Duration::from_millis(500);
        while Instant::now() < end {
            self.pump();
            let more = self.timers_tick(false) == Some(Duration::ZERO);
            if !more && !self.rt.is_job_pending() {
                break;
            }
        }
        let mut i = self.inner.borrow_mut();
        for n in names {
            i.close_plugin_io(&n);
        }
        i.fail_local_playback(None, "the plugin runtime stopped");
        i.listener_owners.clear();
        i.listening_ports.clear();
        // What the process kept for this runtime's plugins goes with it.
        super::unregister_runtime_local_playback(i.id);
        super::downloads::stop_runtime(i.id);
        super::audio::stop_runtime(i.id);
        super::fsops::stop_runtime(i.id);
        super::depth::stop_runtime(i.id);
        i.children.stop_all();
        i.forks.stop_all();
        i.workers.stop_all();
        i.pages.stop_all();
        i.hotkeys.stop_all();
        // What the unloads saved is on disk before the thread ends.
        i.storage.flush();
    }
}

/// Moves a store saved under a retired default address to its replacement
/// (Inrixia's `latest` to TidaLuna's `dev`), where it stands in the list. A
/// list that already has the replacement ends with it once, at the first of
/// the two places; nothing else in the list is touched. Returns whether
/// anything changed.
fn migrate_stores(stores: &mut Vec<String>, retired: &[(String, String)]) -> bool {
    let mut new_stores: Vec<String> = Vec::with_capacity(stores.len());
    let mut changed = false;
    for s in stores.iter() {
        let target = super::migrated_store(retired, s);
        let candidate = target.as_deref().unwrap_or(s);
        let is_replacement = retired
            .iter()
            .any(|(_, new)| super::is_same_store(new, candidate));
        if is_replacement
            && new_stores
                .iter()
                .any(|n| super::is_same_store(n, candidate))
        {
            changed = true;
        } else {
            changed |= target.is_some();
            new_stores.push(candidate.to_string());
        }
    }
    if changed {
        *stores = new_stores;
    }
    changed
}

/// Keeps one record per plugin: records with the same name (any case) or the
/// same address are one plugin. The enabled one wins, else the newest (the
/// last in the list); it takes the programs allowed on the others, and the
/// others' code files go. Returns whether anything changed.
fn dedupe_records(records: &mut Vec<PluginRecord>, data_dir: &std::path::Path) -> bool {
    let key = |r: &PluginRecord| {
        (
            r.name.to_ascii_lowercase(),
            r.dev.is_none().then(|| super::plugin_identity(&r.url)),
        )
    };
    let mut kept: Vec<PluginRecord> = Vec::new();
    let mut changed = false;
    for r in records.drain(..) {
        let (name, url) = key(&r);
        let at = kept.iter().position(|k| {
            let (kn, ku) = key(k);
            kn == name || (url.is_some() && ku == url)
        });
        let Some(at) = at else {
            kept.push(r);
            continue;
        };
        changed = true;
        // The enabled copy wins; equal, the later one.
        let old = kept[at].clone();
        let (mut winner, loser) = if old.enabled && !r.enabled {
            (old, r)
        } else {
            (r, old)
        };
        for p in &loser.programs {
            if !winner.programs.iter().any(|w| child::same_program(w, p)) {
                winner.programs.push(p.clone());
            }
        }
        winner.account_writes |= loser.account_writes;
        winner.stored.merge(&loser.stored);
        for g in &loser.grants {
            if !winner.grants.contains(g) {
                winner.grants.push(g.clone());
            }
        }
        for p in &loser.picks {
            if !winner.picks.contains(p) {
                winner.picks.push(p.clone());
            }
        }
        if loser.name != winner.name {
            let _ =
                std::fs::remove_file(Storage::new(data_dir.to_path_buf()).code_path(&loser.name));
        }
        kept[at] = winner;
    }
    *records = kept;
    changed
}

/// Non-built-in plugin dependencies listed in `package.json`.
fn dependencies_of(pkg: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let is_builtin = |name: &str| {
        name.starts_with("@luna/")
            || name == "@mui/material"
            || name.starts_with("@mui/material/")
            || name == "@mui/icons-material"
            || name.starts_with("@mui/icons-material/")
            || matches!(name, "react" | "react-dom" | "oby")
    };
    let mut push = |raw: &str| {
        let name = raw.trim();
        if !name.is_empty()
            && !is_builtin(name)
            && !out.iter().any(|o| o.eq_ignore_ascii_case(name))
        {
            out.push(name.to_string());
        }
    };
    for key in ["dependencies", "peerDependencies", "lunaDependencies"] {
        match &pkg[key] {
            Value::Object(map) => {
                for k in map.keys() {
                    push(k);
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        push(s);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// `keywords` / `tags` of a plugin's `.json`.
fn tags_of(pkg: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["tags", "keywords"] {
        for t in pkg[key].as_array().into_iter().flatten() {
            if let Some(t) = t.as_str().map(str::trim).filter(|t| !t.is_empty())
                && !out.iter().any(|o| o.eq_ignore_ascii_case(t))
            {
                out.push(t.to_string());
            }
        }
    }
    out
}

// ------------------------------------------------------------ dev installs

pub(crate) fn is_loopback_url(u: &str) -> bool {
    url::Url::parse(u).ok().is_some_and(|u| {
        u.scheme() == "http"
            && matches!(
                u.host_str(),
                Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
            )
    })
}

/// Where plugin code, stores and themes may come from: HTTPS, or plain HTTP
/// only from this computer (a dev server). Code over plain HTTP from
/// anywhere else could be swapped by anyone on the network path, and it is
/// fetched again by every update check.
pub(crate) fn is_secure_source(u: &str) -> bool {
    url::Url::parse(u.trim())
        .is_ok_and(|p| p.scheme() == "https" && p.host_str().is_some_and(|h| !h.is_empty()))
        || is_loopback_url(u.trim())
}

/// What the plugin manager says for a source [`is_secure_source`] refuses.
pub(crate) fn insecure_source_error(u: &str) -> String {
    format!(
        "{u} is not an https:// address; plugins, stores and themes are only installed over HTTPS (plain http:// only from this computer)"
    )
}

/// The dev sources (without `.mjs`) a user-given path or URL stands for.
fn dev_sources(input: &str) -> Result<Vec<String>, String> {
    let input = input.trim().trim_matches('"');
    if input.starts_with("http://") || input.starts_with("https://") {
        if !is_loopback_url(input) {
            return Err(
                "A dev server must be on this computer: http://127.0.0.1:<port>/...".into(),
            );
        }
        return Ok(vec![normalize_plugin_url(input)]);
    }
    let path = std::path::Path::new(input);
    if path.is_dir() {
        for dir in [path.to_path_buf(), path.join("dist")] {
            let mut found: Vec<String> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("mjs"))
                .map(|p| p.with_extension("").to_string_lossy().into_owned())
                .collect();
            found.sort();
            if !found.is_empty() {
                return Ok(found);
            }
        }
        return Err("No built .mjs plugin in that folder".into());
    }
    let base = normalize_plugin_url(input);
    if !std::path::Path::new(&format!("{base}.mjs")).is_file() {
        return Err(format!("{base}.mjs does not exist"));
    }
    Ok(vec![base])
}

/// Cheap change marker for a local source: size and mtime of both files.
fn dev_stamp(base: &str) -> String {
    let one = |ext: &str| {
        std::fs::metadata(format!("{base}.{ext}"))
            .map(|m| {
                format!(
                    "{}:{:?}",
                    m.len(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                )
            })
            .unwrap_or_default()
    };
    format!("{}|{}", one("mjs"), one("json"))
}

/// `known_hash`: the build already installed; its source map is not read
/// again (a dev server is asked for the code every second).
fn read_dev(
    c: &reqwest::blocking::Client,
    base: &str,
    known_hash: Option<&str>,
) -> Result<(Value, String), String> {
    let (pkg, code) = if base.starts_with("http") {
        let r = c
            .get(format!("{base}.mjs"))
            .send()
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("{base}.mjs: HTTP {}", r.status()));
        }
        (
            get_json(c, &format!("{base}.json")).ok(),
            text_capped(r, MAX_CODE, "plugin code")?,
        )
    } else {
        let file = format!("{base}.mjs");
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_CODE as u64) {
            return Err("plugin code is too large".into());
        }
        let code = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        let pkg = std::fs::read(format!("{base}.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        (pkg, code)
    };
    if code.trim().is_empty() {
        return Err("the built file is empty".into());
    }
    if code.len() > MAX_CODE {
        return Err("plugin code is too large".into());
    }
    let mut pkg = pkg.filter(Value::is_object).unwrap_or_else(|| json!({}));
    if pkg["name"].as_str().is_none() {
        let stem = base.rsplit(['/', '\\']).next().unwrap_or(base);
        pkg["name"] = json!(stem);
    }
    use sha2::Digest;
    let d = sha2::Sha256::digest(code.as_bytes());
    let hash = format!("dev-{:02x}{:02x}{:02x}{:02x}", d[0], d[1], d[2], d[3]);
    if known_hash != Some(hash.as_str())
        && let Some(map) = read_source_map(c, base, &code)
    {
        pkg[SOURCE_MAP_KEY] = json!(map);
    }
    pkg["hash"] = json!(hash);
    Ok((pkg, code))
}

/// Where a fetched package carries its source map to the installer (the
/// key is removed before the package is kept).
const SOURCE_MAP_KEY: &str = "__tidalfastSourceMap";

/// The source map of a plugin built on this computer: the file the build's
/// `//# sourceMappingURL=` comment names next to the plugin, else
/// `<plugin>.mjs.map`. A missing or unreadable map is no error.
fn read_source_map(c: &reqwest::blocking::Client, base: &str, code: &str) -> Option<String> {
    let stem = base.rsplit(['/', '\\']).next().unwrap_or(base);
    let named = code
        .lines()
        .rev()
        .take(3)
        .find_map(|l| l.trim().strip_prefix("//# sourceMappingURL="))
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']));
    let file = named.map_or_else(|| format!("{stem}.mjs.map"), str::to_string);
    if base.starts_with("http") {
        let dir = base.rsplit_once('/').map_or(base, |(d, _)| d);
        let r = c.get(format!("{dir}/{file}")).send().ok()?;
        if !r.status().is_success() {
            return None;
        }
        let bytes = read_capped(r, super::sourcemap::MAX_MAP, "source map").ok()?;
        String::from_utf8(bytes).ok()
    } else {
        let path = std::path::Path::new(base).parent()?.join(file);
        if std::fs::metadata(&path).ok()?.len() > super::sourcemap::MAX_MAP as u64 {
            return None;
        }
        std::fs::read_to_string(path).ok()
    }
}

/// The largest `package.json` / `store.json` read.
const MAX_JSON: usize = 4 * 1024 * 1024;

/// A response body, read no further than `max` bytes: a server that sends
/// more (or never stops) fails the download instead of filling memory.
pub(crate) fn read_capped(
    r: reqwest::blocking::Response,
    max: usize,
    what: &str,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if r.content_length().is_some_and(|n| n > max as u64) {
        return Err(format!("{what} is too large"));
    }
    let mut out = Vec::new();
    r.take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() > max {
        return Err(format!("{what} is too large"));
    }
    Ok(out)
}

/// [`read_capped`] as text.
pub(crate) fn text_capped(
    r: reqwest::blocking::Response,
    max: usize,
    what: &str,
) -> Result<String, String> {
    let bytes = read_capped(r, max, what)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn get_json(c: &reqwest::blocking::Client, url: &str) -> Result<Value, String> {
    let r = c.get(url).send().map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}: HTTP {}", r.status()));
    }
    let bytes = read_capped(r, MAX_JSON, url)?;
    // A file saved with a byte order mark reads, as with `fetch().json()`.
    let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(json).map_err(|e| format!("{url}: {e}"))
}

enum JobStep {
    Done,
    Ran,
    Failed(JsFailure),
}

/// Executes a single queued QuickJS microtask/promise job on `context`'s runtime.
///
/// `rquickjs` 0.15 replaced `Runtime::execute_pending_job` with `Ctx::drain_jobs`,
/// but `Engine::pump` steps one job at a time so the watchdog can reset host spend,
/// catch interrupts turned into rejected promises (`caller::take_blame()`), and
/// break `interrupt_counter` phase locks between jobs.
fn step_pending_job(context: &Context) -> JobStep {
    context.with(|ctx| {
        let rt = unsafe { rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) };
        let mut err_ctx = std::ptr::null_mut();
        let rc = unsafe { rquickjs::qjs::JS_ExecutePendingJob(rt, &mut err_ctx) };
        match rc {
            0 => JobStep::Done,
            1 => JobStep::Ran,
            _ => {
                if err_ctx.is_null() {
                    return JobStep::Ran;
                }
                // `Engine` owns a single QuickJS `Context` per `Runtime`, so
                // any failed job's exception belongs to `ctx`.
                let v = ctx.catch();
                let caught = match v
                    .as_object()
                    .cloned()
                    .and_then(rquickjs::Exception::from_object)
                {
                    Some(e) if v.is_error() => CaughtError::Exception(e),
                    _ => CaughtError::Value(v),
                };
                JobStep::Failed(describe(&ctx, caught))
            }
        }
    })
}

/// Verifies downloaded `.mjs` bytes against `pkg["hash"]` when the manifest
/// provides a 64-character hex SHA-256 digest (optionally prefixed with
/// `"sha256:"`). Shorter content hashes (such as esbuild's 11-character hash
/// emitted by standard TidaLuna stores) are left unverified here.
fn verify_package_hash(pkg: &Value, bytes: &[u8], url: &str) -> Result<(), String> {
    let Some(raw_hash) = pkg["hash"].as_str().map(str::trim) else {
        return Ok(());
    };
    let expected = raw_hash
        .strip_prefix("sha256:")
        .or_else(|| raw_hash.strip_prefix("SHA256:"))
        .unwrap_or(raw_hash);
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(());
    }
    use sha2::Digest;
    use std::fmt::Write as _;
    let digest = sha2::Sha256::digest(bytes);
    let mut actual = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut actual, "{byte:02x}");
    }
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "{url}.mjs: SHA-256 hash mismatch (expected {}, got {actual})",
            expected.to_ascii_lowercase()
        ));
    }
    Ok(())
}

fn fetch_package(c: &reqwest::blocking::Client, url: &str) -> Result<(Value, String), String> {
    let pkg = get_json(c, &format!("{url}.json"))?;
    let r = c
        .get(format!("{url}.mjs"))
        .send()
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}.mjs: HTTP {}", r.status()));
    }
    let bytes = read_capped(r, MAX_CODE, "plugin code")?;
    verify_package_hash(&pkg, &bytes, url)?;
    let code = String::from_utf8_lossy(&bytes).into_owned();
    let mut pkg = pkg;
    // A plugin served from this computer (the template's dev server) has its
    // source map read too.
    if is_loopback_url(url)
        && let Some(map) = read_source_map(c, url, &code)
    {
        pkg[SOURCE_MAP_KEY] = json!(map);
    }
    Ok((pkg, code))
}

fn fetch_store(c: &reqwest::blocking::Client, url: &str) -> Result<StoreInfo, String> {
    fetch_store_ex(c, url, false)
}

/// `dev`: Luna's local dev store, whose entries are used as they are.
pub(crate) fn fetch_store_ex(
    c: &reqwest::blocking::Client,
    url: &str,
    dev: bool,
) -> Result<StoreInfo, String> {
    let s = get_json(c, &format!("{url}/store.json"))?;
    let mut plugins = Vec::new();
    for f in s["plugins"].as_array().cloned().unwrap_or_default() {
        let Some(file) = f.as_str() else { continue };
        let purl = if dev {
            normalize_plugin_url(&format!("{url}/{file}"))
        } else {
            store_plugin_url(url, file)
        };
        let pkg = get_json(c, &format!("{purl}.json")).unwrap_or(Value::Null);
        // Plugins Tidalfast refuses are left out of the store.
        if pkg["name"].as_str().and_then(super::unsupported).is_some()
            || super::unsupported_url(&purl).is_some()
        {
            continue;
        }
        let author = super::author::parse(&pkg["author"]);
        plugins.push(StorePlugin {
            file: file.to_string(),
            url: purl,
            name: pkg["name"].as_str().map(str::to_string),
            version: pkg["version"].as_str().map(str::to_string),
            description: pkg["description"].as_str().map(str::to_string),
            author: author.name,
            author_url: author.url,
            author_avatar: author.avatar,
            homepage: pkg["homepage"].as_str().map(str::to_string),
            hash: pkg["hash"].as_str().map(str::to_string),
            tags: tags_of(&pkg),
            installed: false,
        });
    }
    let store_author = super::author::parse(&s["author"]);
    Ok(StoreInfo {
        url: url.to_string(),
        name: s["name"].as_str().map(str::to_string),
        description: s["description"].as_str().map(str::to_string),
        plugins,
        loading: false,
        error: None,
        author: store_author.name,
        author_url: store_author.url,
        author_avatar: store_author.avatar,
        homepage: s["homepage"]
            .as_str()
            .or(s["repository"]["url"].as_str())
            .map(str::to_string),
    })
}

fn setup(
    cfg: LunaConfig,
    host: Arc<dyn LunaHost>,
    tx: Sender<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    views: Views,
) -> anyhow::Result<Engine> {
    setup_with(cfg, host, tx, shared, views, SHIMS)
}

/// [`setup`] with the shims given (a test gives a broken one).
fn setup_with(
    cfg: LunaConfig,
    host: Arc<dyn LunaHost>,
    tx: Sender<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    views: Views,
    shims: &[(&str, &str)],
) -> anyhow::Result<Engine> {
    std::fs::create_dir_all(&cfg.data_dir)?;
    let (mut records, record_warnings) = load_plugin_records(&cfg.data_dir.join("plugins.json"));
    let records_deduped = dedupe_records(&mut records, &cfg.data_dir);
    let saved: Option<Vec<String>> = storage::read_json(&cfg.data_dir.join("stores.json"))
        .and_then(|v| serde_json::from_value(v).ok());
    let first_run = saved.is_none();
    let stores: Vec<String> = match saved {
        Some(s) => s,
        None if cfg.default_stores => super::DEFAULT_STORES
            .iter()
            .map(|s| s.to_string())
            .collect(),
        None => Vec::new(),
    };
    let mut stores = stores;
    let stores_moved = cfg.default_stores && migrate_stores(&mut stores, &cfg.retired_stores);
    let defaults_added = cfg.default_stores
        && super::offer_new_default_stores(
            &cfg.data_dir,
            &mut stores,
            &cfg.retired_stores,
            first_run,
        );
    let pinned_added = cfg.default_stores && super::ensure_pinned_stores(&mut stores);
    let rt = Runtime::new()?;
    rt.set_memory_limit(cfg.memory_limit);
    rt.set_max_stack_size(8 * 1024 * 1024);
    let deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
    let watchdog_tracker = Rc::new(RefCell::new(WatchdogTracker::new()));
    let gc = GcCap::new(cfg.memory_limit);
    {
        let d = deadline.clone();
        let w = watchdog_tracker.clone();
        let gc = gc.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            gc.check();
            let verdict = match w.try_borrow_mut() {
                Ok(mut tracker) => tracker.poll(&d),
                Err(_) => {
                    if d.get().is_some_and(|t| Instant::now() > t) {
                        WatchdogVerdict::HostExceeded
                    } else {
                        WatchdogVerdict::Continue
                    }
                }
            };
            match verdict {
                WatchdogVerdict::Continue => false,
                WatchdogVerdict::PluginExceeded => super::caller::interrupt_now(),
                WatchdogVerdict::HostExceeded => super::caller::interrupt_host(),
            }
        })));
    }
    let writes = Arc::new(super::writes::Grants::default());
    writes.restore(
        records
            .iter()
            .filter(|r| r.account_writes)
            .map(|r| r.name.clone()),
    );
    let permits = Arc::new(super::permits::Permits::default());
    permits.restore(records.iter().flat_map(|r| {
        r.grants
            .iter()
            .map(|g| (r.name.clone(), g.clone()))
            .collect::<Vec<_>>()
    }));
    let hotkey_tx = tx.clone();
    let hotkeys = super::hotkeys::Hotkeys::new(Arc::new(move |plugin, accelerator| {
        let _ = hotkey_tx.send(Msg::Hotkey {
            plugin,
            accelerator,
        });
    }));
    // What the user picked for each plugin in file dialogs in earlier runs.
    let id = super::RuntimeId::unique();
    for r in records.iter().filter(|r| !r.picks.is_empty()) {
        super::fsops::restore_picks(id, &r.name, &r.picks);
    }
    let picks_seen = super::fsops::picks_version();
    // Bodies a run that ended abruptly left half downloaded.
    super::downloads::sweep(&Storage::new(cfg.data_dir.clone()).spool_dir());
    let Views {
        overlay,
        trees,
        pages,
        intercepted,
        interactive_waiters,
        worker_pace,
        active_content,
    } = views;
    worker_pace.playing.store(
        host.playback().state == super::host::PlaybackState::Playing,
        Ordering::Relaxed,
    );
    let inner: S = Rc::new(RefCell::new(Inner {
        storage: Storage::new(cfg.data_dir.clone()),
        cfg,
        host,
        tx,
        shared,
        net: NetHub::default(),
        ws: WsHub::default(),
        children: ChildHub::default(),
        forks: super::fork::ForkHub::default(),
        workers: WorkerHub::default(),
        blobs: BlobRegistry::default(),
        pages: super::page::PageHub::new(pages),
        writes,
        permits,
        hotkeys,
        id,
        boxes: Vec::new(),
        next_box: 1,
        gesture_at: None,
        lookups: super::pool::Pool::new("lookup", LOOKUP_WORKERS, LOOKUPS_PER_PLUGIN),
        requests: super::pool::Pool::new("op", OP_WORKERS, OPS_PER_PLUGIN),
        records,
        picks_seen,
        rts: HashMap::new(),
        stores,
        store_info: HashMap::new(),
        context_menu: Vec::new(),
        custom_tabs: Vec::new(),
        shortcuts: Vec::new(),
        runtime_log: VecDeque::new(),
        codes: HashMap::new(),
        generation: 0,
        dirty: true,
        logs_dirty: false,
        last_publish: Instant::now(),
        version: 0,
        http: None,
        plugin_http: None,
        to_disable: Vec::new(),
        load_seq: 0,
        startup_wave: false,
        waiting_for_dep: HashMap::new(),
        startup_retried: HashSet::new(),
        closing: HashMap::new(),
        gc_pending: false,
        load_after: HashSet::new(),
        latest: HashMap::new(),
        pending_import: HashMap::new(),
        dev_stamps: HashMap::new(),
        maps: HashMap::new(),
        warned_actions: HashSet::new(),
        dev_busy: HashSet::new(),
        overlay,
        // Events sent before this runtime started never reach it.
        events_done: trees.0.lock().map_or(0, |slot| slot.events),
        trees,
        boxes_version: 0,
        overlay_taken: 0,
        state_parts: super::redux::StateParts::default(),
        laid_out: 0,
        sent_tree: None,
        wait_for_dom: Duration::ZERO,
        live: HashSet::new(),
        live_off_dev: HashSet::new(),
        live_busy: HashSet::new(),
        auto_updating: HashSet::new(),
        asked_updates: HashSet::new(),
        updating_plugins: HashSet::new(),
        updating_sent: Vec::new(),
        intercepted,
        interactive_waiters,
        pending_hide: HashMap::new(),
        settings_open: false,
        settings_sent: None,
        install_outcomes: Vec::new(),
        outcome_seq: 0,
        background_updates: Vec::new(),
        update_seq: 0,
        transfer: None,
        transfer_seq: 0,
        theme_state: HashMap::new(),
        dev_log: super::DevLog::default(),
        dev_store: None,
        themes: serde_json::Map::new(),
        theme_previews: RefCell::default(),
        listener_owners: HashMap::new(),
        listening_ports: HashMap::new(),
        next_local_playback: 1,
        pending_local_permits: Vec::new(),
        inflight_local_playback: HashMap::new(),
        sync_program_asks: HashSet::new(),
        worker_pace,
        active_content,
        file_dialog_open: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    }));
    super::register_local_playback_runtime(id, inner.borrow().tx.clone());
    for warning in record_warnings {
        inner.borrow_mut().log(None, LogLevel::Warn, warning);
    }
    ext::load_saved(&inner);
    inner.borrow().sync_active_content();
    inner.borrow_mut().load_source_maps();
    if pinned_added || stores_moved || defaults_added {
        inner.borrow_mut().save_stores();
    }
    if records_deduped {
        inner.borrow_mut().save_records();
    }
    rt.set_loader(LunaResolver, LunaLoader(inner.clone()));
    // A rejection nobody has handled yet is held; a handler attached before
    // the microtask queue is drained (`await f()` on an async function that
    // threw at once) takes it back, as in a browser, and only what is still
    // unhandled when the jobs are done is reported (see `Runtime::pump`).
    rt.set_host_promise_rejection_tracker(Some(Box::new(
        move |ctx, promise, reason, is_handled| {
            let g = ctx.globals();
            let list: rquickjs::Array = match g.get(REJECTIONS) {
                Ok(list) => list,
                Err(_) => {
                    let Ok(list) = rquickjs::Array::new(ctx.clone()) else {
                        return;
                    };
                    let _ = g.set(REJECTIONS, list.clone());
                    list
                }
            };
            if is_handled {
                for n in 0..list.len() {
                    if let Ok(entry) = list.get::<rquickjs::Array>(n)
                        && entry.get::<rquickjs::Value>(0).is_ok_and(|p| p == promise)
                    {
                        let _ = entry.set(0, rquickjs::Undefined);
                    }
                }
            } else if let Ok(entry) = rquickjs::Array::new(ctx.clone()) {
                let _ = entry.set(0, promise);
                let _ = entry.set(1, reason);
                let _ = list.set(list.len(), entry);
            }
        },
    )));
    let ctx = Context::full(&rt)?;
    super::caller::set_context(Some(ctx.as_raw()));
    watchdog_tracker
        .borrow_mut()
        .set_context(Some(ctx.as_raw()));
    gc.attach(&ctx);
    // The engine exists before any shim runs: when one throws, dropping it
    // lets go of what the natives keep (the wasm host function, the module
    // entry, the caller's context) before the runtime goes, as QuickJS
    // requires, and the error is reported instead of the process aborting.
    let mut engine = Engine {
        rt,
        ctx,
        inner,
        deadline,
        watchdog_tracker,
        entries: HashMap::new(),
    };
    let (inner, deadline, watchdog_tracker) = (
        engine.inner.clone(),
        engine.deadline.clone(),
        engine.watchdog_tracker.clone(),
    );
    let entries = engine.ctx.with(|ctx| -> anyhow::Result<HashMap<&'static str, Persistent<Function<'static>>>> {
        let g = ctx.globals();
        let i = inner.clone();
        let w = watchdog_tracker.clone();
        let wd = deadline.clone();
        g.set(
            "__op",
            Function::new(
                ctx.clone(),
                move |c: Ctx<'_>, name: String, arg: String, claimed: Option<String>| -> String {
                    // The runtime is locked while JS runs, so its accounting is
                    // read through this context (`v8.getHeapStatistics`).
                    if name == "heap.stats" {
                        return heap_stats(&c, &i);
                    }
                    if name == "watchdog.reset" {
                        if super::caller::caller(&c) == Caller::Host {
                            w.borrow_mut().reset_slice(&wd);
                        }
                        return json!({ "ok": null }).to_string();
                    }
                    let who = Who {
                        caller: super::caller::caller(&c),
                        claimed,
                    };
                    op_sync(&i, who, &name, &arg)
                },
            )?,
        )?;
        let i = inner.clone();
        g.set(
            "__op_async",
            Function::new(
                ctx.clone(),
                move |c: Ctx<'_>, name: String, arg: String, id: f64, claimed: Option<String>| {
                    let who = Who {
                        caller: super::caller::caller(&c),
                        claimed,
                    };
                    op_async(&i, who, name, arg, id)
                },
            )?,
        )?;
        g.set(
            "__caller",
            Function::new(ctx.clone(), |c: Ctx<'_>| -> Option<String> {
                super::caller::caller(&c).plugin().map(str::to_string)
            })?,
        )?;
        g.set(
            "__alone",
            Function::new(ctx.clone(), |c: Ctx<'_>, plugin: String| {
                super::caller::alone(&c, &plugin)
            })?,
        )?;
        g.set("__eval", Function::new(ctx.clone(), js_eval)?)?;
        g.set("__utf8_enc", Function::new(ctx.clone(), utf8_enc)?)?;
        g.set("__utf8_dec", Function::new(ctx.clone(), utf8_dec)?)?;
        g.set("__b64_enc", Function::new(ctx.clone(), b64_enc)?)?;
        g.set("__b64_dec", Function::new(ctx.clone(), b64_dec)?)?;
        RUNTIME.with(|d| d.set(Some(inner.borrow().id)));
        g.set("__fetch_take", Function::new(ctx.clone(), fetch_take)?)?;
        g.set("__fetch_drop", Function::new(ctx.clone(), fetch_drop)?)?;
        FS_INNER.with(|f| *f.borrow_mut() = Some(Rc::downgrade(&inner)));
        g.set("__fs_bytes", Function::new(ctx.clone(), fs_bytes_js)?)?;
        super::zlib::install(&ctx, &g)?;
        {
            let limit = inner.borrow().cfg.memory_limit;
            g.set(
                "__gc_maybe",
                Function::new(ctx.clone(), move |c: Ctx<'_>| {
                    if limit == 0 {
                        return;
                    }
                    // SAFETY: `c` is the active context on the runtime thread; we only
                    // read memory stats and trigger GC at a safe JS->Rust call boundary.
                    let rt = unsafe { rquickjs::qjs::JS_GetRuntime(c.as_raw().as_ptr()) };
                    let mut usage = std::mem::MaybeUninit::<rquickjs::qjs::JSMemoryUsage>::zeroed();
                    let used = unsafe {
                        rquickjs::qjs::JS_ComputeMemoryUsage(rt, usage.as_mut_ptr());
                        usage.assume_init().malloc_size as usize
                    };
                    if used >= limit / 2 {
                        unsafe { rquickjs::qjs::JS_RunGC(rt) };
                    }
                })?,
            )?;
        }
        {
            let host = inner.borrow().host.clone();
            let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                REPAINTS[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                host.frame_changed()
            });
            super::canvas::install(&ctx, notify.clone())?;
            super::video::install(&ctx, notify)?;
            super::depth::install(&ctx)?;
            super::webcodecs::install(&ctx)?;
        }
        {
            let blobs = inner.borrow().blobs.clone();
            g.set(
                "__blob_put",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>,
                          url: String,
                          buf: ArrayBuffer<'_>,
                          off: f64,
                          len: f64,
                          claimed_owner: Option<String>| {
                        let owner = super::caller::caller(&c)
                            .plugin()
                            .map(str::to_string)
                            .or(claimed_owner);
                        blobs.put(url, owner, bytes_of(&buf, off, len));
                    },
                )?,
            )?;
            let blobs = inner.borrow().blobs.clone();
            g.set(
                "__blob_del",
                Function::new(ctx.clone(), move |url: String| {
                    blobs.remove(&url);
                })?,
            )?;
            let w_obj = rquickjs::Object::new(ctx.clone())?;
            let i_ref = inner.clone();
            w_obj.set(
                "spawn",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>,
                          meta: String,
                          buf: ArrayBuffer<'_>,
                          off: f64,
                          len: f64|
                          -> rquickjs::Result<f64> {
                        let m: Value = super::text::from_script(&meta).unwrap_or(Value::Null);
                        let url = m["url"].as_str().unwrap_or_default().to_string();
                        let name = m["name"].as_str().unwrap_or_default().to_string();
                        let is_module = m["isModule"].as_bool().unwrap_or(false);
                        let claimed_owner = m["owner"].as_str().map(str::to_string);
                        let caller = super::caller::caller(&c);
                        let plugin = caller.plugin().map(str::to_string).or(claimed_owner);
                        let bytes = bytes_of(&buf, off, len);
                        let mut i = i_ref.borrow_mut();
                        let spawn = super::worker::Spawn {
                            plugin,
                            runtime: i.id,
                            url,
                            name,
                            is_module,
                            bytes,
                            memory_limit: i.cfg.memory_limit,
                            wasm_watchdog: i.cfg.wasm_watchdog,
                            wasm_memory_limit: i.cfg.wasm_memory_limit,
                            blobs: i.blobs.clone(),
                            pace: i.worker_pace.clone(),
                        };
                        let tx = i.tx.clone();
                        let handle = i
                            .workers
                            .start(spawn, tx)
                            .map_err(|e| rquickjs::Exception::throw_message(&c, &e))?;
                        Ok(f64::from(handle))
                    },
                )?,
            )?;
            let i_ref = inner.clone();
            w_obj.set(
                "send",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>,
                          handle: f64,
                          meta: String,
                          bufs: Vec<ArrayBuffer<'_>>|
                          -> rquickjs::Result<()> {
                        let bufs = super::worker::extract_buffers(bufs)
                            .map_err(|e| rquickjs::Exception::throw_message(&c, &e))?;
                        i_ref
                            .borrow()
                            .workers
                            .send(handle as u32, WorkerPayload { meta, bufs })
                            .map_err(|e| rquickjs::Exception::throw_message(&c, &e))
                    },
                )?,
            )?;
            let i_ref = inner.clone();
            w_obj.set(
                "terminate",
                Function::new(ctx.clone(), move |handle: f64| {
                    i_ref.borrow_mut().workers.terminate(handle as u32);
                })?,
            )?;
            g.set("__worker", w_obj)?;
        }
        {
            let i = inner.borrow();
            super::wasm::install(
                &ctx,
                deadline.clone(),
                i.cfg.wasm_watchdog,
                i.cfg.wasm_memory_limit,
            )?;
        }
        ctx.eval::<(), _>(format!(
            "globalThis.__lunaVersions = Object.freeze({}); globalThis.__lunaStatsOn = {}; globalThis.__lunaModuleLiterals = {}; globalThis.__lunaClassLiterals = {}; globalThis.__lunaActionTypes = {};",
            super::versions::js_object(),
            stats_enabled(),
            serde_json::json!(super::dom_anchors::literal_module_names()),
            serde_json::json!(super::dom_anchors::literal_classes()),
            serde_json::json!(ACTION_TYPES)
        ))
        .catch(&ctx)
        .map_err(|e| anyhow::anyhow!("versions: {e}"))?;
        for (file, src) in shims {
            let mut opts = EvalOptions::default();
            opts.strict = false;
            opts.filename = Some(format!("luna:{file}"));
            ctx.eval_with_options::<(), _>(*src, opts)
                .catch(&ctx)
                .map_err(|e| anyhow::anyhow!("{file}: {e}"))?;
        }
        // Development only: the plugin record, before the shims' internals go.
        #[cfg(feature = "demo")]
        {
            let record = inner.borrow().cfg.plugin_record.clone();
            if let Some(path) = record {
                super::plugrec::install(&ctx, path)
                    .catch(&ctx)
                    .map_err(|e| anyhow::anyhow!("plugin record: {e}"))?;
            }
        }
        // Rust keeps the shims' entry points; then the globals go, before
        // any plugin code runs: plugins can neither call the host's natives
        // nor replace what Rust calls.
        let mut entries = HashMap::new();
        for name in ENTRY_POINTS {
            let f: Function = g
                .get(*name)
                .map_err(|e| anyhow::anyhow!("{name} missing: {e}"))?;
            entries.insert(*name, Persistent::save(&ctx, f));
        }
        let modules: Function = g
            .get("__luna_module")
            .map_err(|e| anyhow::anyhow!("__luna_module missing: {e}"))?;
        MODULE_ENTRY.with(|e| *e.borrow_mut() = Some(Persistent::save(&ctx, modules)));
        // Tests read the DOM shim's counters (how often a cascade was
        // thrown away); release builds never expose it.
        #[cfg(test)]
        ctx.eval::<(), _>("globalThis.__lunaTestDom = globalThis.__lunaInternal.dom;")
            .catch(&ctx)
            .map_err(|e| anyhow::anyhow!("test hook: {e}"))?;
        let mut opts = EvalOptions::default();
        opts.strict = false;
        opts.filename = Some("luna:lockdown.js".into());
        ctx.eval_with_options::<(), _>(LOCKDOWN, opts)
            .catch(&ctx)
            .map_err(|e| anyhow::anyhow!("lockdown: {e}"))?;
        Ok(entries)
    })?;
    engine.entries = entries;
    Ok(engine)
}

/// The shim functions Rust calls.
const ENTRY_POINTS: &[&str] = &[
    "__luna_host",
    "__luna_theme",
    "__luna_tick",
    "__luna_resolve",
    "__luna_dispatch",
    "__luna_dom",
    "__luna_net",
    "__luna_ws",
    "__luna_ipc",
    "__luna_child",
    "__luna_fork",
    "__luna_worker",
];

/// Removes the natives and entry points from the global object once the
/// shims hold them.
const LOCKDOWN: &str = r#"for (const k of ["__op", "__op_async", "__caller", "__alone", "__eval", "__utf8_enc", "__utf8_dec", "__b64_enc", "__b64_dec", "__fetch_take", "__fetch_drop", "__fs_bytes", "__zlib", "__gc_maybe", "__blob_put", "__blob_del", "__canvas", "__wasm", "__video", "__depth", "__webcodecs", "__worker", "__luna_module", "__lunaInternal", "__luna_host", "__luna_theme", "__luna_tick", "__luna_resolve", "__luna_dispatch", "__luna_dom", "__luna_net", "__luna_ws", "__luna_ipc", "__luna_child", "__luna_fork", "__luna_worker"]) delete globalThis[k];"#;

fn is_bg_msg(m: &Msg) -> bool {
    matches!(
        m,
        Msg::Net(_)
            | Msg::Ws(_)
            | Msg::Child(_)
            | Msg::Fork(_)
            | Msg::Worker(_)
            | Msg::Fetched(_)
            | Msg::Sync(_)
    )
}

/// Queues `m` into `fg`, `bg`, or `dom_sync`, coalescing redundant high-rate
/// inputs (playback ticks, pointer moves, rapid plugin/theme toggle or setting
/// spam) without reordering across lifecycle barriers or reply-bearing events.
fn route_msg(m: Msg, fg: &mut VecDeque<Msg>, bg: &mut VecDeque<Msg>, dom_sync: &mut bool) {
    if matches!(m, Msg::DomSync) {
        *dom_sync = true;
        return;
    }
    if is_bg_msg(&m) {
        bg.push_back(m);
        return;
    }
    match m {
        Msg::Event(LunaEvent::Position(_))
            if matches!(fg.back(), Some(Msg::Event(LunaEvent::Position(_)))) =>
        {
            *fg.back_mut().expect("checked non-empty") = m;
        }
        Msg::DomEvent(ref ev, _, None) if ev.kind == "mousemove" || ev.kind == "pointermove" => {
            // Coalesce back-to-back fire-and-forget move pairs (`pointermove`
            // + `mousemove`) by removing the superseded move and pushing the
            // new one at the back so event numbers and coordinates stay monotonic.
            let mut superseded = None;
            for (idx, slot) in fg.iter().enumerate().rev() {
                match slot {
                    Msg::DomEvent(prev, _, None) if prev.kind == ev.kind => {
                        superseded = Some(idx);
                        break;
                    }
                    Msg::DomEvent(prev, _, None)
                        if prev.kind == "mousemove" || prev.kind == "pointermove" => {}
                    _ => break,
                }
            }
            if let Some(idx) = superseded {
                fg.remove(idx);
            }
            fg.push_back(m);
        }
        Msg::SetEnabled(ref name, _) => {
            for slot in fg.iter_mut().rev() {
                match slot {
                    Msg::SetEnabled(prev, _) if prev == name => {
                        *slot = m;
                        return;
                    }
                    Msg::Install(_)
                    | Msg::Update(_)
                    | Msg::Uninstall(_)
                    | Msg::ResetPlugin(_)
                    | Msg::Reload(_)
                    | Msg::InstallDev(_)
                    | Msg::Import { .. }
                    | Msg::ImportSettings(_)
                    | Msg::ResetAll => break,
                    _ => {}
                }
            }
            fg.push_back(m);
        }
        Msg::SetThemeEnabled(ref url, _) => {
            for slot in fg.iter_mut().rev() {
                match slot {
                    Msg::SetThemeEnabled(prev, _) if prev == url => {
                        *slot = m;
                        return;
                    }
                    Msg::SetThemeEnabled(_, _)
                    | Msg::InstallTheme(_)
                    | Msg::ReloadTheme(_)
                    | Msg::UninstallTheme(_)
                    | Msg::DisableThemes
                    | Msg::ImportSettings(_)
                    | Msg::ResetAll => break,
                    _ => {}
                }
            }
            fg.push_back(m);
        }
        Msg::SettingsInput {
            ref plugin,
            ref id,
            ref value,
        } => {
            for slot in fg.iter_mut().rev() {
                match slot {
                    Msg::SettingsInput {
                        plugin: pp,
                        id: pi,
                        value: before,
                    } if pp == plugin && pi == id => {
                        if !value.replaces(before) {
                            break;
                        }
                        *slot = m;
                        return;
                    }
                    Msg::SetEnabled(p, _)
                    | Msg::ResetPlugin(p)
                    | Msg::Reload(p)
                    | Msg::Uninstall(p)
                        if p == plugin =>
                    {
                        break;
                    }
                    Msg::ImportSettings(_) | Msg::ResetAll => break,
                    _ => {}
                }
            }
            fg.push_back(m);
        }
        other => fg.push_back(other),
    }
}

fn run(
    cfg: LunaConfig,
    host: Arc<dyn LunaHost>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    views: Views,
) -> anyhow::Result<()> {
    let auto_update = cfg.auto_update;
    let interval = cfg.update_interval;
    let wait_for_dom = cfg.wait_for_dom;
    let engine = setup(cfg, host, tx, shared, views)?;
    // The signed-in app shell exists before plugins run (TIDAL's does):
    // apply incoming host trees until the player footer anchor is in the
    // document (or `wait_for_dom` expires while still on the login screen),
    // so startup queries for `#footerPlayer` / `#progressBar` succeed on
    // load instead of racing past a pre-login frame. When zero plugins and
    // zero themes are enabled, skip the DOM wait completely.
    let until = if engine.inner.borrow().has_active_content() {
        Instant::now() + wait_for_dom
    } else {
        engine.inner.borrow_mut().wait_for_dom = wait_for_dom;
        Instant::now()
    };
    while Instant::now() < until {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Msg::DomSync) => {
                engine.apply_dom_sync();
                let ready = engine.inner.borrow().sent_tree.as_ref().is_some_and(|t| {
                    t.nodes
                        .iter()
                        .any(|n| n.key == super::dom_anchors::keys::FOOTER)
                });
                if ready {
                    break;
                }
            }
            Ok(msg) => {
                if !engine.handle(msg) {
                    return Ok(());
                }
            }
            Err(_) => break,
        }
    }
    engine.inner.borrow_mut().startup_wave = true;
    let enabled: Vec<String> = engine
        .inner
        .borrow()
        .records
        .iter()
        .filter(|r| r.enabled)
        .map(|r| r.name.clone())
        .collect();
    for name in enabled {
        engine.load_plugin(&name);
    }
    // Two-pass / multi-pass startup: retry plugins deferred because an enabled
    // dependency plugin had not loaded yet during the first pass.
    for _ in 0..8 {
        let ready: Vec<String> = {
            let mut i = engine.inner.borrow_mut();
            let ready: Vec<String> = i
                .waiting_for_dep
                .iter()
                .filter(|(_, dep)| {
                    matches!(
                        i.rts.get(dep.as_str()).and_then(|rt| rt.status.as_ref()),
                        Some(PluginStatus::Running)
                    )
                })
                .map(|(dependant, _)| dependant.clone())
                .collect();
            for name in &ready {
                i.waiting_for_dep.remove(name);
            }
            ready
        };
        if ready.is_empty() {
            break;
        }
        for name in ready {
            engine.load_plugin(&name);
        }
    }
    engine.inner.borrow_mut().startup_wave = false;
    // Any deferred plugin whose dependency is not still loading asynchronously
    // retries once now so its real failure surfaces instead of staying Loading.
    let stalled: Vec<String> = {
        let mut i = engine.inner.borrow_mut();
        let stalled: Vec<String> = i
            .waiting_for_dep
            .iter()
            .filter(|(_, dep)| {
                !matches!(
                    i.rts.get(dep.as_str()).and_then(|rt| rt.status.as_ref()),
                    Some(PluginStatus::Loading)
                )
            })
            .map(|(dependant, _)| dependant.clone())
            .collect();
        for name in &stalled {
            i.waiting_for_dep.remove(name);
        }
        stalled
    };
    for name in stalled {
        engine.load_plugin(&name);
    }
    engine.start_extras();
    let mut next_dev = Instant::now() + Duration::from_secs(1);
    let mut next_update = if auto_update {
        Instant::now() + Duration::from_secs(5)
    } else {
        Instant::now() + Duration::from_secs(365 * 24 * 3600)
    };
    let mut stats = LoopStats::new();
    let mut woke = Instant::now();
    let mut fg: VecDeque<Msg> = VecDeque::new();
    let mut bg: VecDeque<Msg> = VecDeque::new();
    let mut dom_sync_pending = false;
    let waiters = engine.inner.borrow().interactive_waiters.clone();
    let has_pending_tree = |engine: &Engine| {
        engine
            .inner
            .borrow()
            .trees
            .0
            .lock()
            .is_ok_and(|g| g.tree.is_some())
    };
    loop {
        while let Ok(m) = rx.try_recv() {
            stats.count(&m);
            route_msg(m, &mut fg, &mut bg, &mut dom_sync_pending);
        }
        if dom_sync_pending && !has_pending_tree(&engine) {
            dom_sync_pending = false;
        }
        let ui_waiting = waiters.load(Ordering::Acquire) > 0;
        let tick_due = if fg.is_empty() && bg.is_empty() && !dom_sync_pending {
            let next_tick = engine.tick();
            let due = next_tick.map(|d| Instant::now() + d);
            let wait = next_tick
                .unwrap_or(Duration::from_secs(60))
                .min(next_update.saturating_duration_since(Instant::now()))
                .min(if engine.has_dev() || engine.has_live() {
                    next_dev.saturating_duration_since(Instant::now())
                } else {
                    Duration::from_secs(60)
                })
                .min(Duration::from_secs(60));
            stats.busy(woke);
            if let Some(line) = stats.report() {
                engine.inner.borrow_mut().log(None, LogLevel::Info, line);
            }
            let got = rx.recv_timeout(wait);
            woke = Instant::now();
            stats.wake(got.as_ref().ok());
            match got {
                Ok(m) => route_msg(m, &mut fg, &mut bg, &mut dom_sync_pending),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            due
        } else if fg.is_empty() && ui_waiting {
            // UI is waiting on an interactive verdict while background work is
            // queued: pump JS timers/microtasks so async interceptors resolve,
            // then sleep briefly on `rx` instead of spinning a core.
            let next_tick = engine.tick();
            let due = next_tick.map(|d| Instant::now() + d);
            let wait = next_tick
                .unwrap_or(Duration::from_millis(2))
                .min(Duration::from_millis(2));
            let got = rx.recv_timeout(wait);
            match got {
                Ok(m) => {
                    stats.count(&m);
                    route_msg(m, &mut fg, &mut bg, &mut dom_sync_pending);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            due
        } else {
            // Due timers run between budgeted message batches even under
            // sustained input; `tick()` itself yields promptly when
            // `interactive_waiters > 0`.
            engine.tick().map(|d| Instant::now() + d)
        };
        let mut stop = false;
        // Foreground UI input and action verdicts always preempt background
        // I/O, position ticks, and coalesced DOM syncs, while yielding back to
        // `tick()` once a scheduled timer (`requestAnimationFrame`) becomes due.
        let draining = Instant::now();
        let mut handled = 0usize;
        loop {
            while let Ok(m) = rx.try_recv() {
                stats.count(&m);
                route_msg(m, &mut fg, &mut bg, &mut dom_sync_pending);
            }
            let waiting = waiters.load(Ordering::Acquire) > 0;
            let next_msg = if let Some(m) = fg.pop_front() {
                Some(m)
            } else if !waiting {
                bg.pop_front()
            } else {
                None
            };
            let Some(m) = next_msg else {
                break;
            };
            if !engine.handle(m) {
                stop = true;
                break;
            }
            handled += 1;
            let waiting = waiters.load(Ordering::Acquire) > 0;
            let budget = if waiting {
                INTERACTIVE_BUDGET
            } else {
                DRAIN_BUDGET
            };
            if draining.elapsed() >= budget
                || (!waiting && handled >= 1 && tick_due.is_some_and(|due| Instant::now() >= due))
            {
                break;
            }
        }
        if stop {
            break;
        }
        if dom_sync_pending && !has_pending_tree(&engine) {
            dom_sync_pending = false;
        }
        if dom_sync_pending && waiters.load(Ordering::Acquire) == 0 {
            dom_sync_pending = false;
            engine.apply_dom_sync_in_order();
        }
        if Instant::now() >= next_dev {
            if engine.has_dev() {
                engine.poll_dev();
            }
            if engine.has_live() {
                engine.poll_live();
            }
            next_dev = Instant::now() + Duration::from_secs(1);
        }
        if auto_update && Instant::now() >= next_update {
            engine.check_updates(true);
            next_update = Instant::now() + interval;
        }
    }
    engine.shutdown();
    engine.inner.borrow_mut().publish();
    Ok(())
}

/// `TIDALFAST_LUNA_STATS=1`: every 10 s the runtime log gets how often the
/// Luna thread woke, what woke it and how long it was busy, and the JS side
/// adds what ran (timers per plugin, DOM syncs, overlay builds). For
/// measuring idle cost; off by default and free when off.
struct LoopStats {
    on: bool,
    since: Instant,
    wakes: u32,
    busy: Duration,
    msgs: std::collections::BTreeMap<&'static str, u32>,
}

impl LoopStats {
    fn new() -> Self {
        Self {
            on: stats_enabled(),
            since: Instant::now(),
            wakes: 0,
            busy: Duration::ZERO,
            msgs: Default::default(),
        }
    }
    fn busy(&mut self, from: Instant) {
        if self.on {
            self.busy += from.elapsed();
        }
    }
    fn wake(&mut self, msg: Option<&Msg>) {
        if !self.on {
            return;
        }
        self.wakes += 1;
        match msg {
            Some(m) => self.count(m),
            None => *self.msgs.entry("timer").or_default() += 1,
        }
    }
    fn count(&mut self, m: &Msg) {
        if !self.on {
            return;
        }
        let kind = match m {
            Msg::Event(LunaEvent::Position(_)) => "event:position",
            Msg::Event(LunaEvent::Action { .. }) => "event:action",
            Msg::Event(_) => "event:other",
            Msg::DomSync => "dom-sync",
            Msg::DomEvent(..) => "dom-event",
            Msg::Hidden(_) => "visibility",
            Msg::Net(_) => "net",
            Msg::Child(_) => "child",
            Msg::Worker(_) => "worker",
            Msg::Fetched(_) => "fetched",
            Msg::Sync(_) => "sync",
            _ => "other",
        };
        *self.msgs.entry(kind).or_default() += 1;
    }
    fn report(&mut self) -> Option<String> {
        if !self.on || self.since.elapsed() < Duration::from_secs(10) {
            return None;
        }
        let secs = self.since.elapsed().as_secs_f32();
        let msgs: Vec<String> = self.msgs.iter().map(|(k, n)| format!("{k} {n}")).collect();
        let [snap, overlay, canvas] = REPAINTS
            .each_ref()
            .map(|r| r.swap(0, std::sync::atomic::Ordering::Relaxed));
        let extra = super::ui_stats::take_luna_extra_summary();
        let line = format!(
            "stats {secs:.0}s: {} wakes, busy {:.0} ms ({:.2}% of a core); repaints asked: snapshot {snap}, overlay {overlay}, canvas {canvas}; {}; {extra}",
            self.wakes,
            self.busy.as_secs_f32() * 1000.0,
            self.busy.as_secs_f32() / secs * 100.0,
            msgs.join(", ")
        );
        log::info!(target: "luna", "{line}");
        *self = Self::new();
        Some(line)
    }
}

fn stats_enabled() -> bool {
    super::ui_stats::luna_enabled()
}

pub(crate) fn spawn(
    cfg: LunaConfig,
    host: Arc<dyn LunaHost>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    views: Views,
) -> anyhow::Result<std::thread::JoinHandle<()>> {
    std::fs::create_dir_all(&cfg.data_dir)?;
    let shared2 = shared.clone();
    let host2 = host.clone();
    let t = std::thread::Builder::new()
        .name("luna".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
                run(cfg, host, tx, rx, shared, views)
            }));
            let err = match r {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(format!("{e:#}")),
                Err(p) => Some(
                    p.downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| p.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "panic".into()),
                ),
            };
            if let Some(e) = err {
                log::error!(target: "luna", "Luna runtime stopped: {e}");
                if let Ok(mut s) = shared2.lock() {
                    s.runtime_error = Some(e);
                    s.version += 1;
                }
                host2.changed();
            }
        })?;
    Ok(t)
}

/// Parses a TIDAL-shaped `playbackinfo` JSON returned by a permitted plugin and
/// strictly verifies that it is an unencrypted `application/vnd.tidal.bts`
/// manifest whose first URL targets an active loopback HTTP listener owned by
/// that exact same plugin.
pub(super) fn parse_verified_local_stream(
    body: &Value,
    requested_quality: crate::tidal_engine::Quality,
    owned_ports: &[u16],
) -> Result<crate::tidal_engine::StreamInfo, String> {
    let manifest_mime = body
        .get("manifestMimeType")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !manifest_mime.eq_ignore_ascii_case("application/vnd.tidal.bts") {
        return Err(format!(
            "local playback requires application/vnd.tidal.bts manifest (got {manifest_mime:?})"
        ));
    }
    let raw_b64 = body
        .get("manifest")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("local playback manifest is missing")?;
    let bytes = B64
        .decode(raw_b64.as_bytes())
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(raw_b64.trim_end_matches('=').as_bytes())
        })
        .map_err(|_| "local playback manifest is not valid base64")?;
    let manifest: Value =
        serde_json::from_slice(&bytes).map_err(|_| "local playback manifest is not valid JSON")?;
    let encryption = manifest
        .get("encryptionType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if encryption != "NONE" {
        return Err(format!(
            "local playback refused encrypted stream ({encryption})"
        ));
    }
    let raw_url = manifest
        .get("urls")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("local playback manifest contained no stream URL")?;
    let parsed =
        url::Url::parse(raw_url).map_err(|_| "local playback manifest URL could not be parsed")?;
    if parsed.scheme() != "http"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
    {
        return Err(
            "local playback URL must be an http://127.0.0.1 or http://localhost loopback address"
                .into(),
        );
    }
    let Some(port) = parsed.port() else {
        return Err("local playback URL must specify an explicit port".into());
    };
    if !owned_ports.contains(&port) {
        return Err(format!(
            "local playback refused port {port}: not an active loopback server owned by this plugin"
        ));
    }
    let mime = manifest
        .get("mimeType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("audio/mpeg")
        .to_string();
    let codec = manifest
        .get("codecs")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let quality = body
        .get("audioQuality")
        .and_then(Value::as_str)
        .and_then(crate::tidal_engine::Quality::from_api)
        .unwrap_or(requested_quality);
    Ok(crate::tidal_engine::StreamInfo {
        urls: vec![parsed.to_string()],
        mime,
        codec,
        sample_rate: body
            .get("sampleRate")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        bit_depth: body
            .get("bitDepth")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        bitrate: None,
        quality,
        track_gain_db: body
            .get("trackReplayGain")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        track_peak: body
            .get("trackPeakAmplitude")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        album_gain_db: body
            .get("albumReplayGain")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        album_peak: body
            .get("albumPeakAmplitude")
            .and_then(Value::as_f64)
            .map(|v| v as f32),
    })
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use crate::luna::host::PlaybackSnapshot;

    struct Quiet;

    impl LunaHost for Quiet {
        fn playback(&self) -> PlaybackSnapshot {
            PlaybackSnapshot::default()
        }
        fn command(&self, _: HostCommand) {}
    }

    /// A shim that throws while it is evaluated ends the runtime's start
    /// with that error. Before, `setup` returned before the engine existed,
    /// so the wasm host function `wasm.js` hands to Rust was still held when
    /// the runtime was freed, and debug builds aborted on QuickJS's
    /// `gc_obj_list` assertion instead of reporting the error.
    #[test]
    fn a_shim_that_throws_is_reported_not_an_abort() {
        let dir = std::env::temp_dir().join(format!("luna-broken-shim-{}", std::process::id()));
        let mut cfg = LunaConfig::new(dir.clone());
        cfg.default_stores = false;
        cfg.auto_update = false;
        assert_eq!(
            SHIMS[..9].iter().map(|s| s.0).collect::<Vec<_>>(),
            [
                "prelude.js",
                "intl.js",
                "encoding.js",
                "clone.js",
                "streams.js",
                "fetch.js",
                "crypto.js",
                "timing.js",
                "wasm.js"
            ]
        );
        let r = std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                let mut shims = SHIMS[..9].to_vec();
                shims.push(("broken.js", "throw new Error('a broken shim');"));
                let (tx, _rx) = std::sync::mpsc::channel();
                setup_with(
                    cfg,
                    Arc::new(Quiet),
                    tx,
                    Arc::default(),
                    Views::default(),
                    &shims,
                )
                .err()
                .map(|e| format!("{e:#}"))
            })
            .unwrap()
            .join()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let err = r.expect("the start failed");
        assert!(
            err.contains("broken.js") && err.contains("a broken shim"),
            "{err}"
        );
    }

    #[test]
    fn wall_backstop_scales_with_budget_and_has_floor() {
        assert_eq!(
            wall_backstop(Duration::from_secs(1)),
            Duration::from_secs(60)
        );
        assert_eq!(
            wall_backstop(Duration::from_secs(15)),
            Duration::from_secs(90)
        );
    }

    #[test]
    fn thread_cpu_clock_is_monotonic_when_supported() {
        if let Some(a) = thread_cpu_time() {
            let mut acc = 0u64;
            for n in 0..50_000u64 {
                acc = acc.wrapping_add(n.wrapping_mul(31));
            }
            std::hint::black_box(acc);
            let b = thread_cpu_time().expect("second thread_cpu_time sample");
            assert!(b >= a, "CPU time went backwards: {b:?} < {a:?}");
        }
    }

    #[test]
    fn watchdog_tracker_respects_wasm_credit_and_slice_reset() {
        let deadline = Cell::new(None);
        let mut tracker = WatchdogTracker::new();
        tracker.start(Duration::from_secs(15), &deadline);
        let initial_wall = deadline.get().expect("wall deadline armed");
        // Simulate wasm::Wasm::credit shifting deadline forward.
        deadline.set(Some(initial_wall + Duration::from_secs(5)));
        assert_eq!(tracker.poll(&deadline), WatchdogVerdict::Continue);
        assert!(tracker.last_wall_deadline >= initial_wall + Duration::from_secs(5));
        // Simulating unattributed host spend then switching plugins clears None spend.
        tracker.spent.insert(None, Duration::from_secs(10));
        tracker
            .spent
            .insert(Some("plugin-a".into()), Duration::from_secs(14));
        tracker.reset_slice(&deadline);
        assert!(!tracker.spent.contains_key(&None));
        assert_eq!(
            tracker.spent.get(&Some("plugin-a".into())).copied(),
            Some(Duration::from_secs(14))
        );
        tracker.stop(&deadline);
        assert!(deadline.get().is_none());
    }

    #[test]
    fn watchdog_host_spend_returns_host_exceeded_not_plugin_exceeded() {
        let deadline = Cell::new(None);
        let mut tracker = WatchdogTracker::new();
        tracker.start(Duration::from_secs(5), &deadline);
        tracker.spent.insert(None, Duration::from_secs(6));
        assert_eq!(tracker.poll(&deadline), WatchdogVerdict::HostExceeded);
        tracker.reset_host_spent();
        assert_eq!(tracker.poll(&deadline), WatchdogVerdict::Continue);
        tracker.stop(&deadline);
    }

    #[test]
    fn load_plugin_records_skips_malformed_entries_and_unknown_enum_variants() {
        let dir = std::env::temp_dir().join(format!(
            "luna-resilient-records-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("plugins.json");
        let raw = json!([
            {
                "name": "GoodOne",
                "url": "https://example.com/GoodOne",
                "enabled": true,
                "grants": [{ "kind": "open_api" }, { "kind": "future_unknown_grant" }],
                "used": ["Network", "FutureUnknownPerm"]
            },
            {
                "name": "CorruptEntry",
                "enabled": "not-a-bool"
            },
            {
                "name": "GoodTwo",
                "url": "https://example.com/GoodTwo",
                "enabled": false
            }
        ]);
        storage::write_json(&path, &raw).unwrap();
        let (records, warnings) = load_plugin_records(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].name, "GoodOne");
        assert_eq!(records[0].grants, vec![super::super::Access::OpenApi]);
        assert_eq!(records[0].used, vec![Permission::Network]);
        assert_eq!(records[1].name, "GoodTwo");
        assert!(!records[1].enabled);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("CorruptEntry"), "{warnings:?}");
    }

    #[test]
    fn missing_enabled_plugin_dep_detects_unloaded_enabled_dependency() {
        let records = vec![
            PluginRecord {
                name: "Dependant".into(),
                url: "https://example.com/Dependant".into(),
                enabled: true,
                package: Value::Null,
                uses_dom: false,
                has_settings: false,
                dev: None,
                hide_settings: false,
                programs: Vec::new(),
                account_writes: false,
                grants: Vec::new(),
                picks: Vec::new(),
                used: Vec::new(),
                stored: StoredClaims::default(),
            },
            PluginRecord {
                name: "@scope/BaseLib".into(),
                url: "https://example.com/BaseLib".into(),
                enabled: true,
                package: Value::Null,
                uses_dom: false,
                has_settings: false,
                dev: None,
                hide_settings: false,
                programs: Vec::new(),
                account_writes: false,
                grants: Vec::new(),
                picks: Vec::new(),
                used: Vec::new(),
                stored: StoredClaims::default(),
            },
        ];
        let mut rts = HashMap::new();
        assert_eq!(
            missing_enabled_plugin_dep(
                "Dynamic require called for '@scope/BaseLib' does not exist in core.modules!",
                "Dependant",
                &records,
                &rts,
            )
            .as_deref(),
            Some("@scope/BaseLib")
        );
        // Once the dependency is Running, no longer treated as a startup ordering issue.
        rts.insert(
            "@scope/BaseLib".into(),
            PluginRt {
                status: Some(PluginStatus::Running),
                ..PluginRt::default()
            },
        );
        assert_eq!(
            missing_enabled_plugin_dep(
                "Dynamic require called for '@scope/BaseLib' does not exist in core.modules!",
                "Dependant",
                &records,
                &rts,
            ),
            None
        );
        // Unrelated load errors never defer.
        assert_eq!(
            missing_enabled_plugin_dep("boom on load", "Dependant", &records, &HashMap::new()),
            None
        );
    }

    #[test]
    fn route_msg_coalesces_pointer_moves_and_toggle_spam() {
        let mut fg = VecDeque::new();
        let mut bg = VecDeque::new();
        let mut dom_sync = false;

        let mv = |kind: &str, x: i32, num: u64| {
            Msg::DomEvent(
                DomEvent {
                    target: crate::luna::dom::DomTarget::Host(String::new()),
                    kind: kind.into(),
                    data: json!({ "clientX": x }),
                },
                num,
                None,
            )
        };
        route_msg(mv("pointermove", 1, 1), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("mousemove", 1, 2), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("pointermove", 2, 3), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("mousemove", 2, 4), &mut fg, &mut bg, &mut dom_sync);
        // Hover events must never coalesce so enter/leave pairs stay intact.
        route_msg(mv("hover", 10, 5), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("hover", 20, 6), &mut fg, &mut bg, &mut dom_sync);
        assert_eq!(fg.len(), 4);
        assert!(matches!(&fg[0], Msg::DomEvent(e, 3, None) if e.kind == "pointermove"));
        assert!(matches!(&fg[1], Msg::DomEvent(e, 4, None) if e.kind == "mousemove"));
        assert!(matches!(&fg[2], Msg::DomEvent(e, 5, None) if e.kind == "hover"));
        assert!(matches!(&fg[3], Msg::DomEvent(e, 6, None) if e.kind == "hover"));

        fg.clear();
        route_msg(
            Msg::SetEnabled("bloom".into(), false),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SetEnabled("bloom".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SetEnabled("bloom".into(), false),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SetThemeEnabled("https://t".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SetThemeEnabled("https://t".into(), false),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SettingsInput {
                plugin: "bloom".into(),
                id: "intensity".into(),
                value: SettingValue::Number(40.0),
            },
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SettingsInput {
                plugin: "bloom".into(),
                id: "intensity".into(),
                value: SettingValue::Number(85.0),
            },
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        assert_eq!(fg.len(), 3);
        assert!(matches!(&fg[0], Msg::SetEnabled(n, false) if n == "bloom"));
        assert!(matches!(&fg[1], Msg::SetThemeEnabled(u, false) if u == "https://t"));
        assert!(matches!(
            &fg[2],
            Msg::SettingsInput { plugin, id, value: SettingValue::Number(v) }
                if plugin == "bloom" && id == "intensity" && (*v - 85.0).abs() < f64::EPSILON
        ));

        // Lifecycle barriers stop coalescing across uninstall/reload.
        route_msg(Msg::Reload("bloom".into()), &mut fg, &mut bg, &mut dom_sync);
        route_msg(
            Msg::SetEnabled("bloom".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        assert_eq!(fg.len(), 5);
    }

    /// Presses and keys in a plugin's settings are things that happened, not
    /// values: two quick presses of a "+" button that waited for a busy
    /// runtime counted as one. Only a value takes the place of the one
    /// before it, and only typed text of typed text.
    #[test]
    fn route_msg_keeps_every_press_and_key_of_a_setting() {
        use crate::luna::settings::FieldInput;
        let sent = |values: &[SettingValue]| {
            let (mut fg, mut bg, mut dom_sync) = (VecDeque::new(), VecDeque::new(), false);
            for value in values {
                route_msg(
                    Msg::SettingsInput {
                        plugin: "bloom".into(),
                        id: "field".into(),
                        value: value.clone(),
                    },
                    &mut fg,
                    &mut bg,
                    &mut dom_sync,
                );
            }
            fg.into_iter()
                .map(|m| match m {
                    Msg::SettingsInput { value, .. } => value,
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>()
        };
        let field = |input| SettingValue::Field(input);
        let typed = |text: &str, edit| {
            field(FieldInput::Typed {
                text: text.into(),
                edit,
            })
        };
        let enter = || field(FieldInput::Key("Enter".into()));
        assert_eq!(
            sent(&[SettingValue::Click, SettingValue::Click]),
            [SettingValue::Click, SettingValue::Click]
        );
        assert_eq!(
            sent(&[
                typed("a", 1),
                typed("ab", 2),
                enter(),
                typed("c", 3),
                enter(),
                enter(),
                field(FieldInput::Left),
            ]),
            [
                typed("ab", 2),
                enter(),
                typed("c", 3),
                enter(),
                enter(),
                field(FieldInput::Left),
            ]
        );
    }

    #[test]
    fn route_msg_move_coalescing_preserves_monotonic_event_numbers_and_coords() {
        let mut fg = VecDeque::new();
        let mut bg = VecDeque::new();
        let mut dom_sync = false;

        let mv = |kind: &str, x: i32, num: u64| {
            Msg::DomEvent(
                DomEvent {
                    target: crate::luna::dom::DomTarget::Host(String::new()),
                    kind: kind.into(),
                    data: json!({ "clientX": x }),
                },
                num,
                None,
            )
        };

        route_msg(mv("pointermove", 10, 1), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("mousemove", 10, 2), &mut fg, &mut bg, &mut dom_sync);
        // Coalescing pointermove #3 must remove slot 0 and push #3 at the back
        // so mousemove #2 (x=10) still drains before pointermove #3 (x=20).
        route_msg(mv("pointermove", 20, 3), &mut fg, &mut bg, &mut dom_sync);
        assert_eq!(fg.len(), 2);
        assert!(
            matches!(&fg[0], Msg::DomEvent(e, 2, None) if e.kind == "mousemove" && e.data["clientX"] == 10)
        );
        assert!(
            matches!(&fg[1], Msg::DomEvent(e, 3, None) if e.kind == "pointermove" && e.data["clientX"] == 20)
        );

        // Next mousemove #4 (x=20) removes mousemove #2 and pushes at the back: [#3, #4].
        route_msg(mv("mousemove", 20, 4), &mut fg, &mut bg, &mut dom_sync);
        assert_eq!(fg.len(), 2);
        assert!(
            matches!(&fg[0], Msg::DomEvent(e, 3, None) if e.kind == "pointermove" && e.data["clientX"] == 20)
        );
        assert!(
            matches!(&fg[1], Msg::DomEvent(e, 4, None) if e.kind == "mousemove" && e.data["clientX"] == 20)
        );

        // A non-move event acts as a barrier and stops coalescing across it.
        route_msg(mv("click", 20, 5), &mut fg, &mut bg, &mut dom_sync);
        route_msg(mv("pointermove", 30, 6), &mut fg, &mut bg, &mut dom_sync);
        assert_eq!(fg.len(), 4);
        assert!(matches!(&fg[2], Msg::DomEvent(e, 5, None) if e.kind == "click"));
        assert!(
            matches!(&fg[3], Msg::DomEvent(e, 6, None) if e.kind == "pointermove" && e.data["clientX"] == 30)
        );
    }

    #[test]
    fn fetch_package_verifies_sha256_hash_when_present() {
        use sha2::Digest;
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::sync::atomic::AtomicBool;

        let code = b"export const plugin = 1;\n";
        let hex: String = sha2::Sha256::digest(code)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let wrong_hex = "0".repeat(64);

        // Unit checks on verify_package_hash: lowercase, uppercase, sha256: prefix, mismatch, and non-SHA256 esbuild hash.
        assert!(verify_package_hash(&json!({ "hash": hex }), code, "https://x/p").is_ok());
        assert!(
            verify_package_hash(
                &json!({ "hash": hex.to_ascii_uppercase() }),
                code,
                "https://x/p"
            )
            .is_ok()
        );
        assert!(
            verify_package_hash(
                &json!({ "hash": format!("sha256:{hex}") }),
                code,
                "https://x/p"
            )
            .is_ok()
        );
        assert!(
            verify_package_hash(&json!({ "hash": "P9fOMuNilQo" }), code, "https://x/p").is_ok()
        );
        assert!(verify_package_hash(&json!({}), code, "https://x/p").is_ok());
        let mismatch =
            verify_package_hash(&json!({ "hash": wrong_hex }), code, "https://x/p").unwrap_err();
        assert!(mismatch.contains("SHA-256 hash mismatch"), "{mismatch}");

        // End-to-end fetch_package against a local HTTP server.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let good_json = json!({ "name": "good", "hash": hex }).to_string();
        let bad_json = json!({ "name": "tampered", "hash": wrong_hex }).to_string();
        let esbuild_json = json!({ "name": "esbuild", "hash": "P9fOMuNilQo" }).to_string();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let (status, body): (&str, &[u8]) = match path {
                    "/good.json" => ("200 OK", good_json.as_bytes()),
                    "/tampered.json" => ("200 OK", bad_json.as_bytes()),
                    "/esbuild.json" => ("200 OK", esbuild_json.as_bytes()),
                    "/good.mjs" | "/tampered.mjs" | "/esbuild.mjs" => ("200 OK", code),
                    _ => ("404 Not Found", b"not found"),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let base = format!("http://{addr}");

        let (pkg, fetched_code) = fetch_package(&client, &format!("{base}/good")).unwrap();
        assert_eq!(pkg["name"], "good");
        assert_eq!(fetched_code.as_bytes(), code);

        let (pkg_esbuild, _) = fetch_package(&client, &format!("{base}/esbuild")).unwrap();
        assert_eq!(pkg_esbuild["name"], "esbuild");

        let err = fetch_package(&client, &format!("{base}/tampered")).unwrap_err();
        assert!(err.contains("SHA-256 hash mismatch"), "{err}");

        stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(addr);
        let _ = server.join();
    }

    #[test]
    fn step_pending_job_executes_and_reports_errors() {
        let rt = Runtime::new().unwrap();
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|ctx| {
            ctx.eval::<(), _>(
                "globalThis.ran = 0;\
                 queueMicrotask(() => { globalThis.ran += 1; });\
                 queueMicrotask(() => { throw new Error('boom'); });\
                 queueMicrotask(() => { globalThis.ran += 10; });",
            )
            .unwrap();
        });
        assert!(matches!(step_pending_job(&ctx), JobStep::Ran));
        assert!(matches!(
            step_pending_job(&ctx),
            JobStep::Failed(ref f) if f.message.contains("boom")
        ));
        assert!(matches!(step_pending_job(&ctx), JobStep::Ran));
        assert!(matches!(step_pending_job(&ctx), JobStep::Done));
        let ran: i32 = ctx.with(|ctx| ctx.globals().get("ran").unwrap());
        assert_eq!(ran, 11);
    }

    #[test]
    fn route_msg_does_not_reorder_set_theme_enabled_across_other_theme() {
        let mut fg = VecDeque::new();
        let mut bg = VecDeque::new();
        let mut dom_sync = false;

        route_msg(
            Msg::SetThemeEnabled("https://t/a.css".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        route_msg(
            Msg::SetThemeEnabled("https://t/b.css".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        // Toggling theme A after theme B must NOT overwrite slot 0 in-place
        // across B (which would invert execution order with `others_off`).
        route_msg(
            Msg::SetThemeEnabled("https://t/a.css".into(), false),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        assert_eq!(fg.len(), 3);
        assert!(matches!(&fg[0], Msg::SetThemeEnabled(u, true) if u == "https://t/a.css"));
        assert!(matches!(&fg[1], Msg::SetThemeEnabled(u, true) if u == "https://t/b.css"));
        assert!(matches!(&fg[2], Msg::SetThemeEnabled(u, false) if u == "https://t/a.css"));

        // Consecutive toggles for the SAME theme still coalesce cleanly.
        route_msg(
            Msg::SetThemeEnabled("https://t/a.css".into(), true),
            &mut fg,
            &mut bg,
            &mut dom_sync,
        );
        assert_eq!(fg.len(), 3);
        assert!(matches!(&fg[2], Msg::SetThemeEnabled(u, true) if u == "https://t/a.css"));
    }

    struct Wave2ETestHost;
    impl crate::luna::LunaHost for Wave2ETestHost {
        fn playback(&self) -> crate::luna::PlaybackSnapshot {
            crate::luna::PlaybackSnapshot::default()
        }
        fn command(&self, _command: crate::luna::HostCommand) {}
    }

    fn start_wave2e_server(
        routes: Vec<(String, Vec<u8>)>,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicBool>,
        std::net::SocketAddr,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_srv.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let (status, body): (&str, &[u8]) = routes
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| ("200 OK", b.as_slice()))
                    .unwrap_or(("404 Not Found", b"not found"));
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        (format!("http://{addr}"), stop, addr, handle)
    }

    fn wave2e_config(tag: &str) -> (std::path::PathBuf, crate::luna::LunaConfig) {
        let dir = std::env::temp_dir().join(format!(
            "tidalfast-w2e-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let mut cfg = crate::luna::LunaConfig::new(dir.clone());
        cfg.auto_update = false;
        cfg.default_stores = false;
        cfg.dev_store = None;
        (dir, cfg)
    }

    #[test]
    fn wave2e_plugin_unload_reverts_host_mutations_async_dom_popovers_and_overrides() {
        let code = r##"
import { ImageOverrides } from "@luna/lib";
setTimeout(() => {
    document.documentElement.style.setProperty("--wave-color-solid-accent-fill", "#ff00aa");
    document.body.style.backgroundColor = "#112233";
    const box = document.getElementById("ghost-box");
    if (box) {
        box.style.display = "none";
        box.classList.add("ghost-cls");
        box.onclick = () => {};
    }
    const pop = document.createElement("div");
    pop.setAttribute("popover", "auto");
    pop.textContent = "ghost-pop";
    document.body.appendChild(pop);
    pop.showPopover();
    const st = document.createElement("style");
    st.textContent = ".ghost-async-style { color: #123456; }";
    document.head.appendChild(st);
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(".ghost-adopted { color: #654321; }");
    document.adoptedStyleSheets.push(sheet);
    ImageOverrides.add(null, "11111111-1111-1111-1111-111111111111", "https://example.com/a.jpg");
}, 0);
"##;
        let pkg = json!({ "name": "GhostTest", "version": "1.0.0", "hash": "g1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/GhostTest.json".into(), pkg.into_bytes()),
            ("/GhostTest.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let (dir, cfg) = wave2e_config("unload-hygiene");
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave2ETestHost)).unwrap();
        luna.sync_dom(Arc::new(crate::luna::dom::HostTree {
            viewport: [1280.0, 800.0],
            nodes: vec![crate::luna::dom::HostNode {
                key: "box".into(),
                tag: "div".into(),
                attrs: vec![("id".into(), "ghost-box".into())],
                rect: Some([10.0, 10.0, 100.0, 40.0]),
                ..crate::luna::dom::HostNode::default()
            }],
            ..crate::luna::dom::HostTree::default()
        }));
        luna.sync(Duration::from_secs(5));
        luna.install(&format!("{base}/GhostTest"));

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let ready = ov.vars.contains_key("--wave-color-solid-accent-fill")
                && ov.page.background_color.is_some()
                && !ov.injected.is_empty()
                && !ov.image_overrides.is_empty()
                && ov.hosts.get("box").is_some_and(|h| {
                    h.style.display.as_deref() == Some("none")
                        && h.classes.iter().any(|c| c == "ghost-cls")
                        && h.listens.iter().any(|l| l == "click")
                });
            if ready {
                break;
            }
            assert!(Instant::now() < deadline, "GhostTest never applied: {ov:?}");
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        }

        // Disable plugin with ZERO `unloads.add`: automatic unload hygiene must
        // revert every async node, popover, stylesheet, ImageOverride, and host mutation.
        luna.set_enabled("GhostTest", false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let host_clean = ov.hosts.get("box").is_none_or(|h| {
                h.style.display.is_none()
                    && !h.classes.iter().any(|c| c == "ghost-cls")
                    && !h.listens.iter().any(|l| l == "click")
            });
            if !ov.vars.contains_key("--wave-color-solid-accent-fill")
                && ov.page.background_color.is_none()
                && ov.injected.is_empty()
                && ov.image_overrides.is_empty()
                && host_clean
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "GhostTest left ghost state after disable: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        }

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave2e_widget_only_plugin_css_skips_tidal_author_sheet_and_hover() {
        let code = r##"
const st = document.createElement("style");
st.textContent = ".w2e-only-badge { color: #ff00ff; }";
document.head.appendChild(st);
const host = document.getElementById("main");
if (host) {
    const badge = document.createElement("span");
    badge.className = "w2e-only-badge";
    badge.textContent = "W2E_BADGE";
    host.appendChild(badge);
}
"##;
        let pkg = json!({ "name": "WidgetOnly", "version": "1.0.0", "hash": "w1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/WidgetOnly.json".into(), pkg.into_bytes()),
            ("/WidgetOnly.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let (dir, cfg) = wave2e_config("widget-css");
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave2ETestHost)).unwrap();
        luna.sync_dom(Arc::new(crate::luna::dom::HostTree {
            viewport: [1280.0, 800.0],
            nodes: vec![crate::luna::dom::HostNode {
                key: "main".into(),
                tag: "main".into(),
                attrs: vec![("id".into(), "main".into())],
                rect: Some([0.0, 0.0, 1280.0, 800.0]),
                ..crate::luna::dom::HostNode::default()
            }],
            ..crate::luna::dom::HostTree::default()
        }));
        luna.sync(Duration::from_secs(5));
        luna.install(&format!("{base}/WidgetOnly"));

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            let has_badge = ov.injected.iter().any(|g| {
                g.nodes.iter().any(|n| {
                    n.text.as_deref() == Some("W2E_BADGE")
                        || n.children
                            .iter()
                            .any(|c| c.text.as_deref() == Some("W2E_BADGE"))
                })
            });
            if has_badge {
                assert!(
                    !ov.hover,
                    "widget-only plugin <style> must not activate TIDAL host hover rules"
                );
                break;
            }
            assert!(Instant::now() < deadline, "badge never appeared: {ov:?}");
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        }

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave2e_disable_themes_sweeps_orphaned_style_tags_even_when_none_enabled() {
        let code = r##"
const st = document.createElement("style");
st.setAttribute("data-luna-theme", "https://orphan.example/stuck.css");
st.textContent = ":root { --wave-color-solid-accent-fill: #123456; }";
document.head.appendChild(st);
"##;
        let pkg = json!({ "name": "OrphanTheme", "version": "1.0.0", "hash": "o1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/OrphanTheme.json".into(), pkg.into_bytes()),
            ("/OrphanTheme.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let (dir, cfg) = wave2e_config("orphan-theme");
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave2ETestHost)).unwrap();
        luna.install(&format!("{base}/OrphanTheme"));

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            if ov
                .vars
                .get("--wave-color-solid-accent-fill")
                .is_some_and(|v| v.contains("123456"))
            {
                break;
            }
            assert!(Instant::now() < deadline, "orphan theme var never appeared");
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        }

        // Snapshot has zero enabled themes, yet `disable_themes()` must still
        // sweep every `<style data-luna-theme>` tag and reset the cascade.
        assert!(luna.snapshot().themes.is_empty());
        luna.disable_themes();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ov = luna.dom_overlay();
            if !ov.vars.contains_key("--wave-color-solid-accent-fill") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "orphaned theme tag survived disable_themes(): {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        }

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_dialog_enforces_basename_and_save_size_caps() {
        struct CaptureDialogHost(Mutex<Vec<crate::luna::host::FileDialogRequest>>);
        impl crate::luna::LunaHost for CaptureDialogHost {
            fn playback(&self) -> crate::luna::PlaybackSnapshot {
                crate::luna::PlaybackSnapshot::default()
            }
            fn command(&self, _command: crate::luna::HostCommand) {}
            fn file_dialog(
                &self,
                _plugin: Option<&str>,
                request: &crate::luna::host::FileDialogRequest,
            ) -> Option<Vec<std::path::PathBuf>> {
                self.0.lock().unwrap().push(request.clone());
                None
            }
        }

        let host = CaptureDialogHost(Mutex::new(Vec::new()));
        let open = std::sync::atomic::AtomicBool::new(false);
        let rt_id = crate::luna::RuntimeId::unique();

        // With `contentBase64`, directory prefixes are stripped to a basename.
        assert_eq!(
            file_dialog(
                &json!({
                    "kind": "save",
                    "defaultPath": r"C:\Users\victim\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\evil.bat",
                    "contentBase64": B64.encode(b"echo hi"),
                }),
                &host,
                rt_id,
                &open,
            )
            .unwrap()["canceled"],
            true
        );
        // With plain `content`, traversal prefixes are stripped too.
        assert_eq!(
            file_dialog(
                &json!({
                    "kind": "save",
                    "defaultPath": "../../.bashrc",
                    "content": "export FOO=1",
                }),
                &host,
                rt_id,
                &open,
            )
            .unwrap()["canceled"],
            true
        );
        // Invalid basenames (`..`, reserved chars, trailing slash, control chars)
        // are cleared to `None`.
        for bad in [
            "..",
            "a..b.txt",
            "C:evil.bat",
            "bad:ads.txt",
            "dir/",
            "a\x00b",
        ] {
            assert_eq!(
                file_dialog(
                    &json!({
                        "kind": "save",
                        "defaultPath": bad,
                        "content": "ok",
                    }),
                    &host,
                    rt_id,
                    &open,
                )
                .unwrap()["canceled"],
                true
            );
        }
        // Without inline content, normal Electron save dialogs keep `defaultPath`.
        assert_eq!(
            file_dialog(
                &json!({
                    "kind": "save",
                    "defaultPath": "/tmp/out.json",
                }),
                &host,
                rt_id,
                &open,
            )
            .unwrap()["canceled"],
            true
        );

        let captured = host.0.lock().unwrap();
        assert_eq!(captured[0].default_path.as_deref(), Some("evil.bat"));
        assert_eq!(captured[1].default_path.as_deref(), Some(".bashrc"));
        for req in &captured[2..8] {
            assert_eq!(req.default_path, None, "{req:?}");
        }
        assert_eq!(captured[8].default_path.as_deref(), Some("/tmp/out.json"));
        let count_before = captured.len();
        drop(captured);

        // Oversized `contentBase64` and `content` fail before opening the dialog.
        let huge_b64 = "A".repeat(max_b64_len(MAX_SAVE_BYTES) + 1);
        let err_b64 = file_dialog(
            &json!({
                "kind": "save",
                "defaultPath": "big.bin",
                "contentBase64": huge_b64,
            }),
            &host,
            rt_id,
            &open,
        )
        .unwrap_err();
        assert!(err_b64.contains("maximum save size"), "{err_b64}");

        let huge_text = "x".repeat(MAX_SAVE_BYTES + 1);
        let err_text = file_dialog(
            &json!({
                "kind": "save",
                "defaultPath": "big.txt",
                "content": huge_text,
            }),
            &host,
            rt_id,
            &open,
        )
        .unwrap_err();
        assert!(err_text.contains("maximum save size"), "{err_text}");
        assert_eq!(
            host.0.lock().unwrap().len(),
            count_before,
            "oversized payloads must fail before invoking host.file_dialog"
        );
    }

    #[test]
    fn decode_b64_capped_rejects_oversized_input_before_decode() {
        let limit = crate::luna::net::MAX_DGRAM_BYTES;
        // Invalid Base64 characters above the length cap must trigger the size
        // error BEFORE `B64.decode` runs (not a Base64 syntax error).
        let bogus = "!".repeat(max_b64_len(limit) + 1);
        assert_eq!(
            decode_b64_capped(&bogus, limit, "too large", None),
            Err("too large".into())
        );
        // Exact-limit payload succeeds; limit + 1 fails.
        let exact_bytes = vec![0x55u8; limit];
        let exact = B64.encode(&exact_bytes);
        assert_eq!(
            decode_b64_capped(&exact, limit, "too large", None)
                .unwrap()
                .len(),
            limit
        );
        let over_bytes = vec![0x55u8; limit + 1];
        let over = B64.encode(&over_bytes);
        assert_eq!(
            decode_b64_capped(&over, limit, "too large", None),
            Err("too large".into())
        );
    }

    fn make_pcm16_wav(sample_rate: u32, channels: u16, interleaved: &[i16]) -> Vec<u8> {
        let data_bytes = (interleaved.len() * 2) as u32;
        let byte_rate = sample_rate * u32::from(channels) * 2;
        let block_align = channels * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in interleaved {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn wave17d_audio_decode_wav_and_rejects_invalid_buffers() {
        // Stereo 44100 Hz PCM16 WAV (4 frames = 8 interleaved samples).
        let samples = [0i16, 16384, -16384, 8192, 32767, -32768, 4096, -4096];
        let wav = make_pcm16_wav(44_100, 2, &samples);
        let decoded = audio_decode(&json!({ "data": B64.encode(&wav) })).expect("decode wav");
        assert_eq!(decoded["sampleRate"], 44_100);
        assert_eq!(decoded["numberOfChannels"], 2);
        assert_eq!(decoded["length"], 4);
        let chans = decoded["channels"].as_array().expect("channels array");
        assert_eq!(chans.len(), 2);
        let decode_f32 = |b64: &str| -> Vec<f32> {
            let bytes = B64.decode(b64).expect("channel b64");
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect()
        };
        let left = decode_f32(chans[0].as_str().unwrap());
        let right = decode_f32(chans[1].as_str().unwrap());
        assert_eq!(left.len(), 4);
        assert_eq!(right.len(), 4);
        assert!(left[0].abs() < 1e-4, "{left:?}");
        assert!((right[0] - 0.5).abs() < 1e-3, "{right:?}");
        assert!((left[1] + 0.5).abs() < 1e-3, "{left:?}");
        assert!((right[1] - 0.25).abs() < 1e-3, "{right:?}");

        let empty_err = audio_decode(&json!({ "data": "" })).unwrap_err();
        assert!(empty_err.contains("EncodingError"), "{empty_err}");
        let bad_err = audio_decode(&json!({ "data": B64.encode(b"not valid audio") })).unwrap_err();
        assert!(bad_err.contains("EncodingError"), "{bad_err}");
    }

    #[test]
    fn wave17d_js_audio_decode_and_live_native_theme_palette_sync() {
        let wav = make_pcm16_wav(48_000, 2, &[0, 16384, -16384, 8192, 16384, -8192]);
        let wav_b64 = B64.encode(&wav);
        let code = format!(
            r##"
const ui = luna.core.modules["@luna/ui"];
const seenAccents = [];
ui.MuiTheme.onChange((t) => seenAccents.push(t.palette.secondary.main));

const out = document.createElement("div");
out.id = "w17d-result";
document.body.appendChild(out);

let audioSummary = "pending";
const publish = () => {{
    const t = ui.lunaMuiTheme;
    const root = getComputedStyle(document.documentElement);
    out.textContent = JSON.stringify({{
        audio: audioSummary,
        secondary: t.palette.secondary.main,
        bgDefault: t.palette.background.default,
        bgPaper: t.palette.background.paper,
        paperOverride: t.components.MuiPaper.styleOverrides.root.backgroundColor,
        textPrimary: t.palette.text.primary,
        waveAccent: root.getPropertyValue("--wave-color-solid-accent-fill"),
        waveBase: root.getPropertyValue("--wave-color-solid-base-fill"),
        seenAccents,
    }});
}};
ui.MuiTheme.onChange(publish);
publish();

(async () => {{
    const bin = atob("{wav_b64}");
    const u8 = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
    const ac = new AudioContext();
    const buf = await ac.decodeAudioData(u8.buffer.slice(0));
    const cbBuf = await new Promise((res, rej) => ac.decodeAudioData(u8.buffer.slice(0), res, rej));
    let badName = "none";
    try {{
        await ac.decodeAudioData(new Uint8Array([1, 2, 3, 4]).buffer);
    }} catch (e) {{
        badName = e && e.name ? e.name : String(e);
    }}
    const ch0 = buf.getChannelData(0);
    const ch1 = buf.getChannelData(1);
    audioSummary = `${{buf.sampleRate}}|${{buf.numberOfChannels}}|${{buf.length}}|${{cbBuf.length}}|${{Math.round(ch1[0] * 100)}}|${{Math.round(ch0[1] * 100)}}|${{badName}}`;
    publish();
}})();
"##
        );
        let pkg =
            json!({ "name": "AudioThemeTest", "version": "1.0.0", "hash": "at1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/AudioThemeTest.json".into(), pkg.into_bytes()),
            ("/AudioThemeTest.mjs".into(), code.into_bytes()),
        ]);
        let (dir, cfg) = wave2e_config("audio-theme");
        let luna = crate::luna::Luna::start(cfg, Arc::new(Wave2ETestHost)).unwrap();
        luna.install(&format!("{base}/AudioThemeTest"));

        let mut custom = crate::theme::Palette::dark();
        custom.themed = true;
        custom.window = egui::Color32::from_rgb(0x10, 0x14, 0x1c);
        custom.panel = egui::Color32::from_rgb(0x18, 0x20, 0x2c);
        custom.surface = egui::Color32::from_rgb(0x22, 0x2c, 0x3d);
        custom.text = egui::Color32::from_rgb(0xf2, 0xf5, 0xfa);
        custom.secondary = egui::Color32::from_rgb(0x9a, 0xa6, 0xba);
        custom.accent = egui::Color32::from_rgb(0xff, 0x44, 0xaa);
        luna.sync_theme_palette(&custom);

        let deadline = Instant::now() + Duration::from_secs(10);
        let parsed: Value = loop {
            let ov = luna.dom_overlay();
            let text = ov.injected.iter().find_map(|g| {
                g.nodes.iter().find_map(|n| {
                    n.text
                        .as_deref()
                        .filter(|s| s.starts_with('{'))
                        .or_else(|| {
                            n.children
                                .iter()
                                .find_map(|c| c.text.as_deref().filter(|s| s.starts_with('{')))
                        })
                })
            });
            if let Some(raw) = text
                && let Ok(v) = serde_json::from_str::<Value>(raw)
                && v["audio"].as_str().is_some_and(|s| s != "pending")
                && v["secondary"] == "#ff44aa"
            {
                break v;
            }
            assert!(
                Instant::now() < deadline,
                "AudioThemeTest did not settle: {ov:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        };

        assert_eq!(
            parsed["audio"], "48000|2|3|3|50|-50|EncodingError",
            "{parsed}"
        );
        assert_eq!(parsed["secondary"], "#ff44aa", "{parsed}");
        assert_eq!(parsed["bgDefault"], "#10141c", "{parsed}");
        assert_eq!(parsed["bgPaper"], "#18202c", "{parsed}");
        assert_eq!(parsed["paperOverride"], "#18202c", "{parsed}");
        assert_eq!(parsed["textPrimary"], "#f2f5fa", "{parsed}");
        assert_eq!(parsed["waveAccent"], "#ff44aa", "{parsed}");
        assert_eq!(parsed["waveBase"], "#10141c", "{parsed}");
        assert!(
            parsed["seenAccents"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == "#ff44aa")),
            "{parsed}"
        );

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave17d_mui_lowering_lazy_error_boundary_and_snackbar_dedup() {
        struct NotifyHost(Mutex<Vec<(Option<String>, NotifyLevel, String)>>);
        impl crate::luna::LunaHost for NotifyHost {
            fn playback(&self) -> crate::luna::PlaybackSnapshot {
                crate::luna::PlaybackSnapshot::default()
            }
            fn command(&self, _command: crate::luna::HostCommand) {}
            fn notify(&self, plugin: Option<&str>, level: NotifyLevel, message: &str) {
                self.0.lock().unwrap().push((
                    plugin.map(str::to_string),
                    level,
                    message.to_string(),
                ));
            }
        }

        let code = r##"
const React = luna.core.modules["react"];
const ReactDOM = luna.core.modules["react-dom/client"];
const mui = luna.core.modules["@mui/material"];
const h = React.createElement;

class Boundary extends React.Component {
    constructor(props) {
        super(props);
        this.state = { err: null };
    }
    static getDerivedStateFromError(err) {
        return { err: err?.message ?? String(err) };
    }
    componentDidCatch(_err, _info) {}
    render() {
        if (this.state.err) {
            return h("div", null, `${this.props.tag}:${this.state.err}`);
        }
        return this.props.children;
    }
}

const Boom = ({ msg }) => {
    throw new Error(msg);
};

export function Settings() {
    const [mode, setMode] = React.useState("a");
    const [picked, setPicked] = React.useState("Alpha");
    const [n, setN] = React.useState(0);
    return h(
        mui.Stack,
        null,
        h(
            mui.ToggleButtonGroup,
            { exclusive: true, value: mode, onChange: (_e, v) => v && setMode(v) },
            h(mui.ToggleButton, { value: "a" }, "Mode A"),
            h(mui.ToggleButton, { value: "b" }, "Mode B"),
        ),
        h(mui.Autocomplete, {
            options: ["Alpha", "Beta"],
            value: picked,
            onChange: (_e, v) => setPicked(v),
            renderInput: (p) => h(mui.TextField, { ...p, label: "AutoPick" }),
        }),
        h(mui.Snackbar, { open: true, message: "Saved prefs", severity: "warning" }),
        h(mui.Button, { onClick: () => setN((x) => x + 1) }, `Bump ${n}`),
        h(Boundary, { tag: "SET_BOUNDARY" }, h(Boom, { msg: "boom-settings" })),
    );
}

const LazyLeaf = React.lazy(() =>
    Promise.resolve({ default: () => h("span", null, "LAZY_OK") }),
);

const host = document.getElementById("main");
if (host) {
    const root = ReactDOM.createRoot(host);
    root.render(
        h(
            "div",
            null,
            h(React.Suspense, { fallback: h("span", null, "LOADING") }, h(LazyLeaf, null)),
            h(
                mui.Tabs,
                { value: "t1", onChange: () => {} },
                h(mui.Tab, { value: "t1", label: "TabOne" }),
                h(mui.Tab, { value: "t2", label: "TabTwo" }),
            ),
            h(
                mui.Accordion,
                { defaultExpanded: true },
                h(mui.AccordionSummary, null, "AccHead"),
                h(mui.AccordionDetails, null, "AccBody"),
            ),
            h(
                mui.RadioGroup,
                { value: "r1", onChange: () => {} },
                h(mui.FormControlLabel, { value: "r1", label: "RadioOne", control: h(mui.Radio, null) }),
            ),
            h(
                mui.ToggleButtonGroup,
                { exclusive: true, value: "x", onChange: () => {} },
                h(mui.ToggleButton, { value: "x" }, "TogX"),
            ),
            h(mui.Autocomplete, {
                options: ["DomOpt1", "DomOpt2"],
                value: "DomOpt1",
                onChange: () => {},
            }),
            h(mui.Snackbar, { open: true, message: "Dom toast" }),
            h(Boundary, { tag: "DOM_BOUNDARY" }, h(Boom, { msg: "boom-dom" })),
            h(Boom, { msg: "unguarded-boom" }),
            h("span", null, "ALIVE_SIBLING"),
        ),
    );
}
"##;
        let pkg = json!({ "name": "MuiParityTest", "version": "1.0.0", "hash": "mp1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/MuiParityTest.json".into(), pkg.into_bytes()),
            ("/MuiParityTest.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let (dir, cfg) = wave2e_config("mui-parity");
        let host = Arc::new(NotifyHost(Mutex::new(Vec::new())));
        let luna = crate::luna::Luna::start(cfg, host.clone()).unwrap();
        luna.sync_dom(Arc::new(crate::luna::dom::HostTree {
            viewport: [1280.0, 800.0],
            nodes: vec![crate::luna::dom::HostNode {
                key: "main".into(),
                tag: "main".into(),
                attrs: vec![("id".into(), "main".into())],
                rect: Some([0.0, 0.0, 1280.0, 800.0]),
                ..crate::luna::dom::HostNode::default()
            }],
            ..crate::luna::dom::HostTree::default()
        }));
        luna.set_settings_open(true);
        luna.sync(Duration::from_secs(5));
        luna.install(&format!("{base}/MuiParityTest"));

        fn collect_dom_texts(nodes: &[crate::luna::dom::VNode], out: &mut Vec<String>) {
            for n in nodes {
                if let Some(t) = &n.text {
                    out.push(t.clone());
                }
                if let Some(v) = &n.value {
                    out.push(v.clone());
                }
                collect_dom_texts(&n.children, out);
            }
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        let (bump_id, settings_tree) = loop {
            let snap = luna.snapshot();
            let tree = snap
                .plugins
                .iter()
                .find(|p| p.name == "MuiParityTest")
                .and_then(|p| p.settings.clone());
            let ov = luna.dom_overlay();
            let mut texts = Vec::new();
            for g in &ov.injected {
                collect_dom_texts(&g.nodes, &mut texts);
            }
            let dom_ready = texts.iter().any(|t| t.contains("LAZY_OK"))
                && texts.iter().any(|t| t.contains("TabOne"))
                && texts.iter().any(|t| t.contains("AccHead"))
                && texts.iter().any(|t| t.contains("AccBody"))
                && texts.iter().any(|t| t.contains("RadioOne"))
                && texts.iter().any(|t| t.contains("TogX"))
                && texts.iter().any(|t| t.contains("DOM_BOUNDARY:boom-dom"))
                && texts.iter().any(|t| t.contains("ALIVE_SIBLING"));
            if let Some(tree) = tree
                && dom_ready
            {
                let mut btn_id = None;
                tree.walk(&mut |n| {
                    if let crate::luna::SettingsNode::Button { id, label, .. } = n
                        && label.starts_with("Bump ")
                    {
                        btn_id = Some(id.clone());
                    }
                });
                if let Some(id) = btn_id {
                    break (id, tree);
                }
            }
            assert!(
                Instant::now() < deadline,
                "MuiParityTest did not finish rendering; dom texts={texts:?}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(30));
        };

        // Verify SettingsRoot lowered ToggleButtonGroup, Autocomplete, and ErrorBoundary.
        let mut has_toggle_select = false;
        let mut has_auto_select = false;
        let mut has_boundary_text = false;
        settings_tree.walk(&mut |n| match n {
            crate::luna::SettingsNode::Select { options, .. } => {
                if options.iter().any(|o| o.label == "Mode A")
                    && options.iter().any(|o| o.label == "Mode B")
                {
                    has_toggle_select = true;
                }
                if options.iter().any(|o| o.label == "Alpha")
                    && options.iter().any(|o| o.label == "Beta")
                {
                    has_auto_select = true;
                }
            }
            crate::luna::SettingsNode::Label { text, .. }
                if text.contains("SET_BOUNDARY:boom-settings") =>
            {
                has_boundary_text = true;
            }
            _ => {}
        });
        assert!(
            has_toggle_select,
            "ToggleButtonGroup missing: {settings_tree:?}"
        );
        assert!(has_auto_select, "Autocomplete missing: {settings_tree:?}");
        assert!(
            has_boundary_text,
            "Settings ErrorBoundary missing: {settings_tree:?}"
        );

        // Re-render Settings twice via the counter button: Snackbar must remain deduplicated.
        luna.settings_input("MuiParityTest", &bump_id, crate::luna::SettingValue::Click);
        luna.sync(Duration::from_secs(5));
        luna.settings_input("MuiParityTest", &bump_id, crate::luna::SettingValue::Click);
        luna.sync(Duration::from_secs(5));

        let notices = host.0.lock().unwrap().clone();
        let saved_count = notices
            .iter()
            .filter(|(_, lvl, m)| *lvl == NotifyLevel::Warn && m == "Saved prefs")
            .count();
        assert_eq!(
            saved_count, 1,
            "Settings Snackbar should fire once across re-renders: {notices:?}"
        );
        assert!(
            notices.iter().any(|(_, _, m)| m == "Dom toast"),
            "DomRoot Snackbar should reach host.notify: {notices:?}"
        );

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave17d_permissions_snapshot_has_settings_revoke_reset_and_clear_denied() {
        struct PermHost;
        impl crate::luna::LunaHost for PermHost {
            fn playback(&self) -> crate::luna::PlaybackSnapshot {
                crate::luna::PlaybackSnapshot::default()
            }
            fn command(&self, _command: crate::luna::HostCommand) {}
            fn outbound(
                &self,
                _plugin: Option<&str>,
                request: &crate::luna::host::NetRequest,
            ) -> crate::luna::host::NetVerdict {
                match request {
                    crate::luna::host::NetRequest::Fetch { url, .. }
                        if url.contains("api.tidal.com/v2/home/feed") =>
                    {
                        crate::luna::host::NetVerdict::AskOpenApi
                    }
                    crate::luna::host::NetRequest::Fetch { url, .. }
                        if url.contains("api.tidal.com/v1/playlists") =>
                    {
                        crate::luna::host::NetVerdict::Ask("change playlists".into())
                    }
                    _ => crate::luna::host::NetVerdict::Allow,
                }
            }
        }

        let code = r##"
export function Settings() {
    return null;
}
(async () => {
    const lib = luna.core.modules["@luna/lib"];
    const ch = await __ipcRenderer.invoke(
        "__Luna.registerNative",
        "PermFlow/aud.native.ts",
        `"use strict"; const { fetchMediaItemStream } = require("@luna/lib.native"); exports.open = async () => { const s = await fetchMediaItemStream({ trackId: 5, audioQuality: "LOSSLESS" }); s.on("data", () => {}); s.on("error", () => {}); };`
    );
    await __ipcRenderer.invoke(ch, "open").catch(() => {});
    const auth = await lib.TidalApi.getAuthHeaders();
    fetch("https://api.tidal.com/v2/home/feed/static?deviceType=BROWSER&platform=WEB&locale=en_US", { headers: auth }).catch(() => {});
    fetch("https://api.tidal.com/v1/playlists/x", { method: "POST", headers: auth }).catch(() => {});
})();
"##;
        let pkg = json!({ "name": "PermFlow", "version": "1.0.0", "hash": "pf1" }).to_string();
        let (base, stop, addr, srv) = start_wave2e_server(vec![
            ("/PermFlow.json".into(), pkg.into_bytes()),
            ("/PermFlow.mjs".into(), code.as_bytes().to_vec()),
        ]);
        let (dir, cfg) = wave2e_config("perm-flow");
        let luna = crate::luna::Luna::start(cfg, Arc::new(PermHost)).unwrap();
        luna.install(&format!("{base}/PermFlow"));

        // Answer the prompts as they arrive:
        // - SaveAudio -> Once (cross-platform; GlobalShortcuts is Windows-only)
        // - OpenApi -> Deny
        // - Account write box -> Deny (last button)
        let mut answered_save = false;
        let mut answered_openapi = false;
        let mut answered_write = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(answered_save && answered_openapi && answered_write) {
            if let Some(req) = luna.pending_permission() {
                match req.access {
                    crate::luna::Access::SaveAudio => {
                        luna.answer_permission(req.id, crate::luna::ProgramChoice::Once);
                        answered_save = true;
                    }
                    crate::luna::Access::OpenApi => {
                        luna.answer_permission(req.id, crate::luna::ProgramChoice::Deny);
                        answered_openapi = true;
                    }
                    _ => luna.answer_permission(req.id, crate::luna::ProgramChoice::Deny),
                }
            }
            if let Some(b) = luna.pending_message_box() {
                // Button 0 is "Deny" in the account-write prompt.
                luna.answer_message_box(b.id, Some(0));
                answered_write = true;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for prompts: save={answered_save} oa={answered_openapi} wr={answered_write}"
            );
            luna.sync(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(25));
        }
        luna.sync(Duration::from_secs(5));

        let snap = luna.snapshot();
        let info = snap
            .plugins
            .iter()
            .find(|p| p.name == "PermFlow")
            .expect("PermFlow in snapshot");
        assert!(info.has_settings, "running plugin exposes has_settings");
        // Denied OpenApi MUST NOT leak into info.permissions.
        assert!(
            snap.denied_for("PermFlow")
                .contains(&crate::luna::Access::OpenApi),
            "denied OpenApi recorded"
        );
        assert!(
            !info
                .permissions
                .contains(&crate::luna::Permission::TidalOpenApi),
            "denied OpenApi must not appear in info.permissions: {:?}",
            info.permissions
        );
        // Session-only SaveAudio grant appears in once_grants and grant_scope.
        assert!(
            snap.once_grants_for("PermFlow")
                .contains(&crate::luna::Access::SaveAudio),
            "once grant exposed on snapshot"
        );
        assert_eq!(
            snap.grant_scope("PermFlow", &crate::luna::Access::SaveAudio),
            Some(crate::luna::GrantScope::Once)
        );
        assert!(
            info.permissions
                .contains(&crate::luna::Permission::SaveAudio)
        );
        // Denied account writes exposed on snapshot.
        assert!(
            snap.denied_account_writes_for("PermFlow"),
            "denied account write exposed on snapshot"
        );

        // Revoking the Once permission immediately prunes it from once_grants and info.permissions.
        luna.revoke_permission("PermFlow", &crate::luna::Access::SaveAudio);
        luna.sync(Duration::from_secs(5));
        let snap = luna.snapshot();
        let info = snap.plugins.iter().find(|p| p.name == "PermFlow").unwrap();
        assert!(snap.once_grants_for("PermFlow").is_empty());
        assert_eq!(
            snap.grant_scope("PermFlow", &crate::luna::Access::SaveAudio),
            None
        );
        assert!(
            !info
                .permissions
                .contains(&crate::luna::Permission::SaveAudio),
            "revoked SaveAudio must be pruned from info.permissions: {:?}",
            info.permissions
        );

        // Disabling the plugin MUST keep persisted has_settings == true.
        luna.set_enabled("PermFlow", false);
        luna.sync(Duration::from_secs(5));
        let snap = luna.snapshot();
        let info = snap.plugins.iter().find(|p| p.name == "PermFlow").unwrap();
        assert_eq!(info.status, PluginStatus::Disabled);
        assert!(
            info.has_settings,
            "disabled plugin must keep persisted has_settings"
        );

        // ClearDenied clears BOTH denied_permissions and denied_account_writes.
        luna.clear_denied("PermFlow");
        luna.sync(Duration::from_secs(5));
        let snap = luna.snapshot();
        assert!(snap.denied_for("PermFlow").is_empty());
        assert!(!snap.denied_account_writes_for("PermFlow"));

        // Resetting a disabled plugin clears r.used and publishes immediately.
        let version_before = snap.version;
        luna.reset_plugin("PermFlow");
        luna.sync(Duration::from_secs(5));
        let snap = luna.snapshot();
        let info = snap.plugins.iter().find(|p| p.name == "PermFlow").unwrap();
        assert!(
            snap.version > version_before,
            "disabled reset_plugin must publish"
        );
        assert!(
            info.permissions.is_empty(),
            "reset_plugin must clear recorded permissions: {:?}",
            info.permissions
        );

        luna.shutdown();
        stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(addr);
        let _ = srv.join();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
