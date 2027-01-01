//! Luna compatibility runtime: runs real TidaLuna plugins
//! (<https://github.com/Inrixia/TidaLuna>) unmodified, without a browser.
//!
//! Plugins are the `.mjs` + `.json` pairs Luna stores publish
//! (`<store>/store.json` lists them; `<url>.json` carries `name` and `hash`,
//! `<url>.mjs` the code). They run as ES modules in one embedded QuickJS
//! runtime on a dedicated thread. Their imports (`@luna/core`, `@luna/lib`,
//! `@luna/ui`, React) resolve to shims (`js/*.js`) built on [`LunaHost`];
//! their `.native` modules (bundled into the `.mjs` and registered through
//! `__ipcRenderer`) run against a Node-like shim with a sandboxed `fs`, Discord
//! IPC/TCP `net`, `crypto` and `fetch`.
//!
//! - Redux: TIDAL action names translate to [`HostCommand`]s
//!   (`redux.rs`); [`LunaEvent`]s become the actions plugins intercept.
//! - DOM/CSS: `document` mirrors Tidalfast's UI as TIDAL-like markup; what
//!   plugins change comes back as a [`dom::DomOverlay`] the UI renders, and
//!   input on host widgets reaches their listeners ([dom]). DOM plugins are
//!   flagged ([`PluginInfo::uses_dom`]).
//! - Settings: a plugin's exported `Settings` component is rendered by a
//!   tiny React into a [`SettingsNode`] tree; input goes back with
//!   [`Luna::settings_input`].
//! - Isolation: a plugin that throws while loading, or runs longer than the
//!   watchdog without yielding, is disabled with an error. JS errors never
//!   unwind into Tidalfast; the runtime thread catches panics.
//! - WebAssembly: `WebAssembly` runs on wasmi (`wasm.rs`), metered by the
//!   same watchdog, with a linear-memory cap per plugin.
//! - Updates: hashes are compared with the published `.json` on start and
//!   every [`LunaConfig::update_interval`]; changed code is reloaded (old
//!   `unloads` run first).

mod audio;
pub mod author;
pub mod behind;
mod caller;
pub mod canvas;
mod child;
#[cfg(test)]
mod compat_label_tests;
mod depth;
mod dnsq;
pub mod dom;
pub mod dom_anchors;
pub mod downloads;
mod fetch;
mod fork;
mod fsfiles;
mod fsops;
pub mod host;
pub mod hotkeys;
pub mod import;
mod layout;
pub(crate) mod mp4;
mod net;
mod onnx;
mod onnx_run;
#[cfg(test)]
mod onnx_tests;
pub mod page;
mod permits;
#[cfg(feature = "demo")]
pub mod plugrec;
mod pool;
pub mod redux;
mod runtime;
pub mod screen;
pub mod settings;
mod socket;
mod sourcemap;
mod storage;
#[cfg(test)]
mod sweep;
#[cfg(test)]
mod tests;
mod text;
pub mod themes;
pub mod tidal_pseudo;
pub mod tidal_tokens;
pub mod ui_stats;
pub mod versions;
pub mod video;
mod wasm;
mod webcodecs;
mod webm;
mod worker;
mod writes;
mod ws;
mod zlib;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime};

/// Lock-free-when-empty mirror of the Redux action types currently registered
/// in JS `interceptors`. Lets the UI thread skip blocking `Gate::offer` round
/// trips whenever no plugin intercepts an action.
#[derive(Default)]
pub(crate) struct InterceptorSet {
    count: AtomicUsize,
    types: RwLock<HashSet<String>>,
}

impl InterceptorSet {
    pub(crate) fn replace(&self, next: HashSet<String>) {
        let len = next.len();
        if let Ok(mut guard) = self.types.write() {
            *guard = next;
            self.count.store(len, Ordering::Release);
        }
    }

    #[inline]
    pub(crate) fn contains(&self, kind: &str) -> bool {
        if self.count.load(Ordering::Acquire) == 0 {
            return false;
        }
        self.types.read().ok().is_some_and(|s| s.contains(kind))
    }
}

/// RAII guard marking that the UI thread is synchronously waiting for Luna to
/// answer an interactive input or action verdict. Decrements on drop.
pub struct InteractiveWaitGuard {
    waiters: Arc<AtomicU32>,
}

impl Drop for InteractiveWaitGuard {
    fn drop(&mut self) {
        self.waiters.fetch_sub(1, Ordering::Release);
    }
}

pub use child::{ProgramChoice, ProgramRequest};
pub use host::{
    AudioParts, AudioSource, FileDialogRequest, HostCommand, LunaEvent, LunaHost, NetRequest,
    NetVerdict, NotifyLevel, PlaybackSnapshot, PlaybackState, PluginTrack, PrivateUrl, QueueEntry,
    QueueSource, RepeatMode, WindowState,
};
pub use permits::{Access, GrantScope, PermissionRequest};
pub use settings::{
    FieldInput, SETTINGS_RETRY, SelectOption, SettingValue, SettingsLink, SettingsMeta,
    SettingsNode,
};

pub(crate) use runtime::{is_secure_source, read_capped};

/// One Luna runtime, unique in the process. A plugin's name is unique only
/// within its runtime: when Luna restarts (the master switch, going offline
/// and back) the old runtime stops its plugins on a thread of its own while
/// the new one already runs them, and tests run runtimes side by side. So
/// what the process keeps for plugins (downloads and their bodies, TIDAL
/// streams, file dialog picks, depth models) belongs to a plugin of one
/// runtime, and what one runtime stops never reaches another's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RuntimeId(u64);

impl RuntimeId {
    /// A runtime's own id (never the default, which stands for none).
    pub fn unique() -> RuntimeId {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        RuntimeId(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// The store list TidaLuna ships with (`@luna/ui` PluginStoreTab), in its
/// order and with its release channels: Inrixia's store and wont-stream's are
/// the `dev` build, the rest `latest`. Read from the `addToStores(...)` calls
/// of TidaLuna 1.25.0-beta, where meowarex's store is at its own address
/// (`release.radiant-lyrics.org`, not a GitHub release). The `dev` builds are what TidaLuna users run and
/// what the plugin comparisons were made against. A store added to the end
/// is offered once to a list saved before it (`offer_new_default_stores`).
pub const DEFAULT_STORES: &[&str] = &[
    "https://github.com/SuperslowJelly/TIDAL-Clear-Coat/releases/download/latest",
    "https://release.radiant-lyrics.org",
    "https://github.com/wont-stream/lunar/releases/download/dev",
    "https://github.com/jxnxsdev/luna-plugins/releases/download/latest",
    "https://github.com/espeon/luna-plugins/releases/download/latest",
    "https://github.com/Inrixia/luna-plugins/releases/download/dev",
    "https://github.com/Aztup/luna-plugins/releases/download/latest",
    "https://github.com/vMohammad24/luna-plugins/releases/download/latest",
    "https://github.com/MathDesigns/luna-plugins/releases/download/latest",
    "https://github.com/otomir23/luna-plugins/releases/download/latest",
    "https://github.com/dantraynor/lunaplugins/releases/download/latest",
    "https://github.com/Akasiek/tidaluna-plugins/releases/download/latest",
    "https://github.com/Foukapik/TidaLuna-Plugins/releases/download/latest",
    "https://github.com/Renskursa/tidaluna-plugins/releases/download/latest",
    "https://github.com/Henr1ES/TidalLunaPlugins/releases/download/latest",
    "https://github.com/SinnerK0N/tidaluna-plugins/releases/download/latest",
    "https://github.com/squadgazzz/luna-plugins/releases/download/latest",
    "https://github.com/minseokk7/luna-plugins/releases/download/latest",
    "https://github.com/FireWall-code/TidaLuna-Plugins/releases/download/latest",
    "https://github.com/FlazeIGuess/tidaluna-plugins/releases/download/latest",
    "https://github.com/seomin0610/luna-plugins/releases/download/latest",
    "https://github.com/visiuun/tidaluna-plugins/releases/download/latest",
    "https://github.com/Kisakay/luna-plugins/releases/download/latest",
    "https://github.com/BaeHyolyn/luna-plugins/releases/latest/download",
    "https://github.com/Drousis3/Tidaluna-nice-to-have-plugins/releases/download/latest",
    "https://github.com/pimull/tidaluna-album-editions/releases/latest/download",
    "https://github.com/Solomag/lunatic-ui/releases/download/latest",
    "https://github.com/Fuchs-Fox/lunajam/releases/download/latest",
];

/// How many of [`DEFAULT_STORES`] a store list saved before Tidalfast kept a
/// record of the defaults it was given had (TidaLuna 1.17.1-beta's list).
const DEFAULT_STORES_BEFORE_RECORD: usize = 23;

/// Adds to a saved store list the default stores it has never been given,
/// as TidaLuna adds a store newly in its list on the next start. A default
/// the user removed stays removed: `default-stores.json` in `data_dir`
/// records the defaults already given. A default that replaced a `retired`
/// one was given with it: a moved store the user removed stays removed.
/// `first_run` is a list just seeded with every default. Whether `stores`
/// changed.
pub(crate) fn offer_new_default_stores(
    data_dir: &std::path::Path,
    stores: &mut Vec<String>,
    retired: &[(String, String)],
    first_run: bool,
) -> bool {
    let recorded: Option<Vec<String>> = storage::read_json(&data_dir.join("default-stores.json"))
        .and_then(|v| serde_json::from_value(v).ok());
    let up_to_date = recorded.as_ref().is_some_and(|recorded| {
        recorded
            .iter()
            .map(String::as_str)
            .eq(DEFAULT_STORES.iter().copied())
    });
    let given: Vec<String> = recorded.unwrap_or_else(|| {
        let given = if first_run {
            DEFAULT_STORES
        } else {
            &DEFAULT_STORES[..DEFAULT_STORES_BEFORE_RECORD]
        };
        given.iter().map(|s| s.to_string()).collect()
    });
    let mut changed = false;
    for store in DEFAULT_STORES {
        if given.iter().any(|g| {
            is_same_store(g, store)
                || migrated_store(retired, g).is_some_and(|new| is_same_store(&new, store))
        }) {
            continue;
        }
        if !stores.iter().any(|s| is_same_store(s, store)) {
            stores.push((*store).to_string());
            changed = true;
        }
    }
    if !up_to_date {
        record_default_stores(data_dir);
    }
    changed
}

/// Records that the store list in `data_dir` has been given every default
/// store ([`offer_new_default_stores`]).
pub(crate) fn record_default_stores(data_dir: &std::path::Path) {
    let _ = storage::write_json(
        &data_dir.join("default-stores.json"),
        &serde_json::json!(DEFAULT_STORES),
    );
}

/// Store addresses an earlier Tidalfast listed by default and TidaLuna does
/// not, each with the address TidaLuna uses for the same store: (old, new).
/// Inrixia's store was listed as the older `latest` build; TidaLuna lists
/// `dev`. BaeHyolyn's TidalPresence store (TidaLuna 1.18.0-beta) became
/// their plugins' store in 1.19.0-beta, which carries TidalPresence under
/// the same file name; the old repository is archived. meowarex's store
/// moved from its GitHub release (gone since) to its own address in
/// 1.20.2-beta, which TidaLuna swaps in where the old one stood
/// (`replaceStore`). A saved store list and a plugin installed from exactly an old
/// address move to the new one (`migrated_store`, `migrated_plugin_url`);
/// an address the user chose themselves is not in this list.
pub const RETIRED_DEFAULT_STORES: &[(&str, &str)] = &[
    (
        "https://github.com/Inrixia/luna-plugins/releases/download/latest",
        "https://github.com/Inrixia/luna-plugins/releases/download/dev",
    ),
    (
        "https://github.com/BaeHyolyn/tidal-presence/releases/latest/download",
        "https://github.com/BaeHyolyn/luna-plugins/releases/latest/download",
    ),
    (
        "https://github.com/meowarex/TidalLuna-Plugins/releases/download/latest",
        "https://release.radiant-lyrics.org",
    ),
];

/// The replacement for a store that is exactly one of the `retired` default
/// addresses (case, a trailing slash and `/store.json` aside), else `None`.
pub(crate) fn migrated_store(retired: &[(String, String)], url: &str) -> Option<String> {
    retired
        .iter()
        .find(|(old, _)| is_same_store(old, url))
        .map(|(_, new)| runtime::normalize_store_url(new))
}

/// The address of the same plugin in the store that replaced the retired
/// default store it was installed from: `.../latest/Tidal.Tags` becomes
/// `.../dev/Tidal.Tags`. Only a plugin URL that is exactly a retired store
/// plus a file qualifies; a plugin the user installed from any other address
/// (a fork, a raw GitHub link, another tag) is theirs and is left alone.
pub(crate) fn migrated_plugin_url(retired: &[(String, String)], url: &str) -> Option<String> {
    let (store, file) = url.trim().rsplit_once('/')?;
    if file.is_empty() {
        return None;
    }
    migrated_store(retired, store).map(|new| format!("{new}/{file}"))
}

/// Stores that are always listed, beside TidaLuna's own: the maintainer's. They
/// cannot be removed (the remove command is ignored), and are added back to a
/// saved list that lacks them, after a settings import and after a reset. Only
/// while [`LunaConfig::default_stores`] is on, which is the app's setting.
pub const PINNED_STORES: &[&str] =
    &["https://github.com/CIoudGuy/TidaLuna-Plugins/releases/download/latest"];

/// Whether `url` is one of the [`PINNED_STORES`].
pub fn is_pinned_store(url: &str) -> bool {
    PINNED_STORES.iter().any(|p| is_same_store(p, url))
}

/// Adds the pinned stores a list lacks; whether it changed.
pub(crate) fn ensure_pinned_stores(stores: &mut Vec<String>) -> bool {
    let mut changed = false;
    for pinned in PINNED_STORES {
        if !stores.iter().any(|s| is_same_store(s, pinned)) {
            stores.push((*pinned).to_string());
            changed = true;
        }
    }
    changed
}

fn is_same_store(a: &str, b: &str) -> bool {
    runtime::normalize_store_url(a).eq_ignore_ascii_case(&runtime::normalize_store_url(b))
}

/// What names one plugin whatever address it is reached by: scheme, case,
/// `www.`, a trailing slash, the `.mjs`/`.json` ending, the release tag and
/// the `raw.githubusercontent.com` form all drop out, so a plugin listed by
/// two stores (or twice by one) has one identity. Anything that is not on
/// GitHub keeps its whole address.
pub fn plugin_identity(url: &str) -> String {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let mut rest = rest.trim_end_matches('/').to_string();
    for ext in [".mjs.map", ".mjs", ".json"] {
        if let Some(s) = rest.strip_suffix(ext) {
            rest = s.to_string();
            break;
        }
    }
    let rest = rest.replace("%20", ".").replace(' ', ".");
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [
            "github.com",
            owner,
            repo,
            "releases",
            "download",
            _tag,
            file @ ..,
        ] if !file.is_empty() => {
            format!("github/{owner}/{repo}/{}", file.join("/"))
        }
        // GitHub's address of the latest release's file.
        [
            "github.com",
            owner,
            repo,
            "releases",
            "latest",
            "download",
            file @ ..,
        ] if !file.is_empty() => {
            format!("github/{owner}/{repo}/{}", file.join("/"))
        }
        ["raw.githubusercontent.com", owner, repo, _ref, file @ ..] if !file.is_empty() => {
            format!("github/{owner}/{repo}/{}", file.join("/"))
        }
        _ => rest,
    }
}

/// `https://.../Plugin.mjs` -> `https://.../Plugin`: how plugin URLs are
/// kept (compare with [`InstallOutcome::url`]).
pub fn normalize_plugin_url(url: &str) -> String {
    runtime::normalize_plugin_url(url)
}

/// Input for "Install from URL" that is a development source: a local
/// folder or file, or a dev server on this computer.
pub fn is_dev_source(input: &str) -> bool {
    let input = input.trim().trim_matches('"');
    if input.starts_with("http://") || input.starts_with("https://") {
        return runtime::is_loopback_url(input);
    }
    !input.is_empty()
        && !input.contains("://")
        && (input.contains(['/', '\\'])
            || input.ends_with(".mjs")
            || std::path::Path::new(input).exists())
}

/// The file name TidaLuna gives a settings export
/// (`tidaluna-settings-<date>.json`).
pub fn export_file_name() -> String {
    runtime::export_file_name()
}

/// Where TidaLuna looks for a plugin developer's local store.
pub const DEV_STORE: &str = "http://127.0.0.1:3000";

/// The TidaLuna version whose plugin API this runtime follows.
pub const LUNA_API_VERSION: &str = versions::LUNA_API;

/// Runtime configuration.
#[derive(Clone, Debug)]
pub struct LunaConfig {
    /// Where plugins, their code, settings and sandboxes live
    /// (e.g. `paths::data_dir().join("luna")`).
    pub data_dir: PathBuf,
    /// Check installed plugins for new versions on start and periodically.
    pub auto_update: bool,
    pub update_interval: Duration,
    /// Seed the store list with [`DEFAULT_STORES`] on first run.
    pub default_stores: bool,
    /// Store addresses (old, new) that a saved store list and the plugins
    /// installed from exactly the old one move away from, while
    /// [`default_stores`](Self::default_stores) is on
    /// ([`RETIRED_DEFAULT_STORES`]).
    pub retired_stores: Vec<(String, String)>,
    /// Luna's local development store (`http://127.0.0.1:3000`), listed
    /// first while it answers; `None` never asks.
    pub dev_store: Option<String>,
    /// Longest a plugin may run without yielding before it is stopped and
    /// disabled.
    pub watchdog: Duration,
    /// Longest one WebAssembly call may run before the plugin is stopped and
    /// disabled. Longer than `watchdog`: wasm runs on an interpreter, so work
    /// that takes a moment natively (Shazam's audio fingerprint) takes
    /// seconds here. While wasm runs, `watchdog` is not counted against the
    /// JavaScript that called it.
    pub wasm_watchdog: Duration,
    /// QuickJS heap limit for all plugins together.
    pub memory_limit: usize,
    /// WebAssembly linear memory limit per plugin (all its memories).
    pub wasm_memory_limit: usize,
    /// How long to hold the plugins back for the app's first host tree, so
    /// that the page already exists when their code runs, as TIDAL's page
    /// does for Luna (uwu-ifier walks the document's text once at load).
    /// Zero starts them at once.
    pub wait_for_dom: Duration,
    /// Whether the app draws a theme's CSS as a native theme instead of the
    /// runtime cascading it; `None` follows [`themes::native_theme_mode`].
    pub native_themes: Option<bool>,
    /// Development only: write the plugin record to this file (see
    /// [`plugrec`]).
    #[cfg(feature = "demo")]
    pub plugin_record: Option<PathBuf>,
}

impl LunaConfig {
    pub fn new(data_dir: PathBuf) -> Self {
        LunaConfig {
            data_dir,
            auto_update: true,
            update_interval: Duration::from_secs(4 * 60 * 60),
            default_stores: true,
            retired_stores: RETIRED_DEFAULT_STORES
                .iter()
                .map(|(old, new)| (old.to_string(), new.to_string()))
                .collect(),
            dev_store: Some(DEV_STORE.to_string()),
            watchdog: Duration::from_secs(15),
            wasm_watchdog: Duration::from_secs(30),
            memory_limit: 512 * 1024 * 1024,
            wasm_memory_limit: 128 * 1024 * 1024,
            wait_for_dom: Duration::ZERO,
            native_themes: None,
            #[cfg(feature = "demo")]
            plugin_record: None,
        }
    }
}

/// What a plugin has done, shown next to it on the Plugins page. Each is
/// recorded where the runtime carries it out (and enforces its limits), for
/// the plugin read from the engine's frames, not guessed from the code.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Permission {
    /// Talks to the internet (`fetch`, TCP).
    Network,
    /// Talks to other apps on this computer (Discord IPC pipes).
    LocalIpc,
    /// Runs a server on this computer (loopback only) other apps can reach.
    LocalServer,
    /// Reads and writes files in its own data folder only.
    PluginFiles,
    /// Runs Node-side (`.native`) code in the sandbox.
    NativeCode,
    /// Changes TIDAL's web page, which Tidalfast mirrors (see [dom]).
    Dom,
    /// Runs programs on this computer (`child_process`), each one only after
    /// the user said yes; the ones allowed for good are listed with a
    /// Revoke button ([`PluginInfo::programs`]).
    RunPrograms,
    /// Changes the signed-in account's playlists and favourites through
    /// `fetch`, each plugin only after the user said yes
    /// ([`PluginInfo::account_writes`]).
    AccountWrites,
    /// Was handed the TIDAL sign-in (`getCredentials`), only after the user
    /// said yes ([`Access::Credentials`]).
    TidalSignIn,
    /// Registers keyboard shortcuts across the whole computer, only after
    /// the user said yes ([`Access::GlobalShortcuts`]).
    GlobalShortcuts,
    /// Talks to another program over that program's own pipe or socket,
    /// each path only after the user said yes ([`Access::Pipe`]).
    ProgramPipes,
    /// Gets TIDAL audio to save as files, only after the user said yes
    /// ([`Access::SaveAudio`]).
    SaveAudio,
    /// Switches the output to exclusive (bit-perfect) mode, only after the
    /// user said yes ([`Access::ExclusiveOutput`]).
    ExclusiveOutput,
    /// Calls TIDAL's official API as the account, through the app, only
    /// after the user said yes ([`Access::OpenApi`]).
    TidalOpenApi,
    /// Plays local or plugin-supplied audio through Tidalfast, only after
    /// the user said yes ([`Access::LocalPlayback`]).
    LocalPlayback,
}

impl Permission {
    pub fn describe(self) -> &'static str {
        match self {
            Permission::Network => "Connects to the internet",
            Permission::LocalIpc => "Talks to other apps on this computer (Discord)",
            Permission::LocalServer => "Runs a local server other apps on this computer can use",
            Permission::PluginFiles => "Stores files in its own data folder only",
            Permission::NativeCode => "Runs background (native) code in the sandbox",
            Permission::Dom => "Changes the app's look or adds controls",
            Permission::RunPrograms => "Runs programs on your computer (asks you first)",
            Permission::AccountWrites => {
                "Changes your TIDAL playlists and favourites itself (asks you first)"
            }
            Permission::TidalSignIn => "Uses your TIDAL sign-in (asks you first)",
            Permission::GlobalShortcuts => {
                "Uses keyboard shortcuts across your whole computer (asks you first)"
            }
            Permission::ProgramPipes => {
                "Talks to another program over its own pipe or socket (asks you first)"
            }
            Permission::SaveAudio => "Saves TIDAL songs as files (asks you first)",
            Permission::ExclusiveOutput => {
                "Switches the output to exclusive (bit-perfect) mode (asks you first)"
            }
            Permission::TidalOpenApi => "Uses TIDAL's official API as you (asks you first)",
            Permission::LocalPlayback => {
                "Plays local audio files through Tidalfast (asks you first)"
            }
        }
    }

    /// [`Permission::describe`] in the app's language.
    pub fn describe_in(self, locale: crate::i18n::Locale) -> String {
        use crate::i18n::gettext;
        match self {
            Permission::Network => gettext(locale, "Connects to the internet"),
            Permission::LocalIpc => {
                gettext(locale, "Talks to other apps on this computer (Discord)")
            }
            Permission::LocalServer => gettext(
                locale,
                "Runs a local server other apps on this computer can use",
            ),
            Permission::PluginFiles => gettext(locale, "Stores files in its own data folder only"),
            Permission::NativeCode => {
                gettext(locale, "Runs background (native) code in the sandbox")
            }
            Permission::Dom => gettext(locale, "Changes the app's look or adds controls"),
            Permission::RunPrograms => {
                gettext(locale, "Runs programs on your computer (asks you first)")
            }
            Permission::AccountWrites => gettext(
                locale,
                "Changes your TIDAL playlists and favourites itself (asks you first)",
            ),
            Permission::TidalSignIn => gettext(locale, "Uses your TIDAL sign-in (asks you first)"),
            Permission::GlobalShortcuts => gettext(
                locale,
                "Uses keyboard shortcuts across your whole computer (asks you first)",
            ),
            Permission::ProgramPipes => gettext(
                locale,
                "Talks to another program over its own pipe or socket (asks you first)",
            ),
            Permission::SaveAudio => gettext(locale, "Saves TIDAL songs as files (asks you first)"),
            Permission::ExclusiveOutput => gettext(
                locale,
                "Switches the output to exclusive (bit-perfect) mode (asks you first)",
            ),
            Permission::TidalOpenApi => {
                gettext(locale, "Uses TIDAL's official API as you (asks you first)")
            }
            Permission::LocalPlayback => gettext(
                locale,
                "Plays local audio files through Tidalfast (asks you first)",
            ),
        }
        .into_owned()
    }
}

/// Plugins Tidalfast does not run (project decision), by package name, with
/// the reason shown where the plugin would be: they are left out of the
/// Plugin Store, refused on install, and disabled when imported.
pub const UNSUPPORTED: &[(&str, &str)] = &[(
    "LastFM",
    "Not supported in Tidalfast: this LastFM build needs TIDAL's own Last.fm API key",
)];

/// The stores the plugins in [`UNSUPPORTED`] come from: a plugin of the same
/// name in another store may be a different plugin.
const UNSUPPORTED_STORES: &[(&str, &str)] = &[("LastFM", "/inrixia/luna-plugins/")];

/// How much of a store plugin works in Tidalfast, when not all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compat {
    /// The plugin cannot do its job here at all.
    NotSupported,
    /// It works, but a named part does not.
    PartlySupported,
    /// It works once the user gives it a permission Tidalfast asks for
    /// (the TIDAL sign-in, system-wide shortcuts, a program's pipe, saving
    /// TIDAL audio); off until then.
    NeedsPermission,
}

impl Compat {
    /// The pill's label, in the app's language.
    pub fn label(self, locale: crate::i18n::Locale) -> String {
        use crate::i18n::gettext;
        match self {
            Compat::NotSupported => gettext(locale, "Not supported"),
            Compat::PartlySupported => gettext(locale, "Partly supported"),
            Compat::NeedsPermission => gettext(locale, "Needs your permission"),
        }
        .into_owned()
    }
}

/// A store plugin that is not fully working in Tidalfast, with the reason a
/// user can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompatNote {
    pub level: Compat,
    /// The English sentence; [`CompatNote::reason_in`] translates it.
    pub reason: &'static str,
}

impl CompatNote {
    /// The reason in the app's language. The English sentence is the key, and
    /// each one appears below as a literal for the translation tools; a
    /// reason with no entry shows in English (a test rules that out).
    pub fn reason_in(self, locale: crate::i18n::Locale) -> String {
        use crate::i18n::gettext;
        match self.reason {
            "This build needs TIDAL's own Last.fm key, which Tidalfast does not have." => gettext(
                locale,
                "This build needs TIDAL's own Last.fm key, which Tidalfast does not have.",
            ),
            "It saves TIDAL songs as files, which it does only after you allow it (this may break TIDAL's terms of use)." => gettext(
                locale,
                "It saves TIDAL songs as files, which it does only after you allow it (this may break TIDAL's terms of use).",
            ),
            "It needs TIDAL's own remote control code, which Tidalfast does not have." => gettext(
                locale,
                "It needs TIDAL's own remote control code, which Tidalfast does not have.",
            ),
            "It works out its bars with ffmpeg in a separate Node process, which Tidalfast does not have." => gettext(
                locale,
                "It works out its bars with ffmpeg in a separate Node process, which Tidalfast does not have.",
            ),
            "It sends your TIDAL sign-in to its author's server, which it does only after you allow it." => gettext(
                locale,
                "It sends your TIDAL sign-in to its author's server, which it does only after you allow it.",
            ),
            "It takes the media keys across the whole computer, which it does only after you allow it (Windows only)." => gettext(
                locale,
                "It takes the media keys across the whole computer, which it does only after you allow it (Windows only).",
            ),
            "It plays through mpv, which needs your permission to start mpv, talk to it over its pipe and get TIDAL's audio." => gettext(
                locale,
                "It plays through mpv, which needs your permission to start mpv, talk to it over its pipe and get TIDAL's audio.",
            ),
            "It uses TIDAL's official API and Home feeds to build its playlist, which it does only after you allow it." => gettext(
                locale,
                "It uses TIDAL's official API and Home feeds to build its playlist, which it does only after you allow it.",
            ),
            "It plays your local audio files through Tidalfast, which it does only after you allow it." => gettext(
                locale,
                "It plays your local audio files through Tidalfast, which it does only after you allow it.",
            ),
            "It needs a native add-on that Tidalfast cannot load (Tidalfast has its own media controls)." => gettext(
                locale,
                "It needs a native add-on that Tidalfast cannot load (Tidalfast has its own media controls).",
            ),
            "Last.fm scrobbling needs TIDAL's own Last.fm key, which Tidalfast does not have." => gettext(
                locale,
                "Last.fm scrobbling needs TIDAL's own Last.fm key, which Tidalfast does not have.",
            ),
            "The Small depth model works, but the Base model (about 100 MB) is more than a plugin may download here." => gettext(
                locale,
                "The Small depth model works, but the Base model (about 100 MB) is more than a plugin may download here.",
            ),
            other => std::borrow::Cow::Borrowed(other),
        }
        .into_owned()
    }
}

struct CompatRow {
    /// `owner/repo` of the store the plugin is published from, any case.
    repo: &'static str,
    /// The plugin's `package.json` name.
    name: &'static str,
    note: CompatNote,
}

/// A plugin that works once the user allows what it asks for.
const fn needs_permission(
    repo: &'static str,
    name: &'static str,
    reason: &'static str,
) -> CompatRow {
    CompatRow {
        repo,
        name,
        note: CompatNote {
            level: Compat::NeedsPermission,
            reason,
        },
    }
}

const fn not_supported(repo: &'static str, name: &'static str, reason: &'static str) -> CompatRow {
    CompatRow {
        repo,
        name,
        note: CompatNote {
            level: Compat::NotSupported,
            reason,
        },
    }
}

/// Every store plugin that is not fully working in Tidalfast, and why. The
/// source is the audited table in `docs/_reference/luna-compat.md`
/// ("Per plugin"): only its by-design (⛔) rows and rows that name a part that
/// does not work are listed. Plugins that work but need the user's own account
/// elsewhere, a free port or a UI language are not, and an unlisted plugin
/// shows no label. A row matches by the store repository in the plugin's
/// address and the exact package name, so a similarly named plugin from
/// another store is never labelled. The plugins [`UNSUPPORTED`] refuses are
/// listed too, for an imported copy.
const COMPAT: &[CompatRow] = &[
    not_supported(
        "Inrixia/luna-plugins",
        "LastFM",
        "This build needs TIDAL's own Last.fm key, which Tidalfast does not have.",
    ),
    needs_permission(
        "Kisakay/luna-plugins",
        "DownloadManager",
        "It saves TIDAL songs as files, which it does only after you allow it (this may break TIDAL's terms of use).",
    ),
    needs_permission(
        "Inrixia/luna-plugins",
        "Song Downloader",
        "It saves TIDAL songs as files, which it does only after you allow it (this may break TIDAL's terms of use).",
    ),
    needs_permission(
        "np3ir/songdownloader-store",
        "SongDownloader ElVigilante",
        "It saves TIDAL songs as files, which it does only after you allow it (this may break TIDAL's terms of use).",
    ),
    not_supported(
        "Inrixia/luna-plugins",
        "DesktopConnect",
        "It needs TIDAL's own remote control code, which Tidalfast does not have.",
    ),
    needs_permission(
        "jxnxsdev/luna-plugins",
        "@jxnxsdev/audiovisualiser",
        "It works out its bars with ffmpeg, which must be installed, and asks your permission to save each song and to run ffmpeg.",
    ),
    needs_permission(
        "jxnxsdev/luna-plugins",
        "@jxnxsdev/discord-utils",
        "It sends your TIDAL sign-in to its author's server, which it does only after you allow it.",
    ),
    needs_permission(
        "Aztup/luna-plugins",
        "MediaKeysFixer",
        "It takes the media keys across the whole computer, which it does only after you allow it (Windows only).",
    ),
    needs_permission(
        "vMohammad24/luna-plugins",
        "@vmohammad/mpv",
        "It plays through mpv, which needs your permission to start mpv, talk to it over its pipe and get TIDAL's audio.",
    ),
    not_supported(
        "BaeHyolyn/luna-plugins",
        "TidalEQ",
        "It plays each song in mpv from TIDAL's stream address, which Tidalfast never gives plugins (it has its own equalizer).",
    ),
    not_supported(
        "FireWall-code/TidaLuna-Plugins",
        "TidalMediaControls",
        "It needs a native add-on that Tidalfast cannot load (Tidalfast has its own media controls).",
    ),
    not_supported(
        "ZakME/ScrobbleFix",
        "ScrobbleFix",
        "Last.fm scrobbling needs TIDAL's own Last.fm key, which Tidalfast does not have.",
    ),
    CompatRow {
        repo: "Inrixia/luna-plugins",
        name: "Avatar",
        note: CompatNote {
            level: Compat::PartlySupported,
            reason: "As in TIDAL 2.46.0, its picture rule matches nothing, so your account picture stays; plugins get no email for its Gravatar.",
        },
    },
    needs_permission(
        "visiuun/tidaluna-plugins",
        "@visiuun/true-taste",
        "It uses TIDAL's official API and Home feeds to build its playlist, which it does only after you allow it.",
    ),
    needs_permission(
        "Drousis3/Tidaluna-nice-to-have-plugins",
        "@imp/local-files",
        "It plays your local audio files through Tidalfast, which it does only after you allow it.",
    ),
    CompatRow {
        repo: "Inrixia/luna-plugins",
        name: "Themer",
        note: CompatNote {
            level: Compat::PartlySupported,
            reason: "Your CSS applies as you type in an editor inside Tidalfast; its Monaco editor window needs a browser engine.",
        },
    },
    CompatRow {
        repo: "Solomag/lunatic-ui",
        name: "@solomag/lunatic-ui",
        note: CompatNote {
            level: Compat::NotSupported,
            reason: "It replaces TidaLuna's settings page and profile menu, which Tidalfast draws itself, so it changes nothing.",
        },
    },
    CompatRow {
        repo: "Solomag/lunatic-ui",
        name: "@solomag/lunatic-appearance",
        note: CompatNote {
            level: Compat::PartlySupported,
            reason: "Its colour editor belongs to Lunatic's settings page, which Tidalfast does not have.",
        },
    },
    not_supported(
        "visiuun/tidaluna-plugins",
        "@visiuun/dj",
        "Its mixer needs a browser engine inside TIDAL, so neither DJ mode nor transitions can start here.",
    ),
    CompatRow {
        repo: "visiuun/tidaluna-plugins",
        name: "@visiuun/optimizer",
        note: CompatNote {
            level: Compat::PartlySupported,
            reason: "Its frame limit works; its memory guard and recovery need TIDAL's Electron window and developer tools.",
        },
    },
    CompatRow {
        repo: "jxnxsdev/luna-plugins",
        name: "@jxnxsdev/total-play-time",
        note: CompatNote {
            level: Compat::PartlySupported,
            reason: "As in TIDAL 2.46.0+, its player bar anchor is gone so its pill does not appear; TotalPlayTime shows a queue total instead.",
        },
    },
    not_supported(
        "Solomag/lunatic-ui",
        "@solomag/desktop-connect-native",
        "It needs UDP mDNS sockets (dgram) to act as a TIDAL Connect receiver, which Tidalfast does not provide.",
    ),
];

/// What is known about a plugin that is not fully working here, by the
/// address it is installed from and its package name (`None` while a store
/// entry has none).
pub fn compat_note(url: &str, name: Option<&str>) -> Option<CompatNote> {
    let name = name?;
    let lower = url.to_ascii_lowercase();
    COMPAT
        .iter()
        .find(|row| {
            row.name == name && lower.contains(&format!("/{}/", row.repo.to_ascii_lowercase()))
        })
        .map(|row| row.note)
}

/// Why plugin `name` cannot run here, if it cannot.
pub fn unsupported(name: &str) -> Option<&'static str> {
    UNSUPPORTED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, why)| *why)
}

/// [`unsupported`] by install URL: the store file of a refused plugin in
/// Inrixia's store (`.../Inrixia/luna-plugins/releases/download/latest/LastFM`).
pub fn unsupported_url(url: &str) -> Option<&'static str> {
    let lower = url.to_ascii_lowercase();
    let file = url.rsplit('/').next()?;
    let file = file
        .strip_suffix(".mjs")
        .or_else(|| file.strip_suffix(".json"))
        .unwrap_or(file);
    UNSUPPORTED_STORES
        .iter()
        .any(|(name, store)| *name == file && lower.contains(store))
        .then(|| unsupported(file))
        .flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    Disabled,
    Installing,
    Loading,
    Running,
    /// Disabled because it failed; the message says why.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub at: SystemTime,
    pub level: LogLevel,
    pub message: String,
}

/// An installed plugin, as the Plugins page shows it.
#[derive(Clone, Debug)]
pub struct PluginInfo {
    /// `package.json` name; the plugin's identity.
    pub name: String,
    /// Release URL without extension (`<url>.mjs`, `<url>.json`).
    pub url: String,
    pub version: Option<String>,
    /// May contain simple HTML (`<b>`), as Luna shows it.
    pub description: Option<String>,
    pub author: Option<String>,
    /// Where the author's name leads, when the package gives a link (`https`).
    pub author_url: Option<String>,
    /// The author's profile picture, when the package gives one (GitHub's).
    pub author_avatar: Option<String>,
    pub homepage: Option<String>,
    pub hash: Option<String>,
    /// Where a development install loads from (a `.mjs` path or a
    /// `http://127.0.0.1:<port>/...` URL); it reloads when that changes.
    pub dev: Option<String>,
    /// A newer build is published (set by a check for updates).
    pub update_available: bool,
    /// The published hash a check for updates found.
    pub latest_hash: Option<String>,
    /// `keywords`/`tags` from the plugin's `.json`.
    pub tags: Vec<String>,
    pub enabled: bool,
    pub status: PluginStatus,
    /// The plugin's own error message (`errSignal`), e.g. "User token not set".
    pub message: Option<String>,
    pub uses_dom: bool,
    pub permissions: Vec<Permission>,
    /// Programs (full paths) the user allowed this plugin to run for good,
    /// each revocable with [`Luna::revoke_program`].
    pub programs: Vec<String>,
    /// The user allowed this plugin to change their playlists and
    /// favourites for good; taken back with [`Luna::revoke_account_writes`].
    pub account_writes: bool,
    /// What else the user allowed this plugin for good (the TIDAL sign-in,
    /// system-wide shortcuts, a program's pipe, saving TIDAL audio), each
    /// revocable with [`Luna::revoke_permission`].
    pub grants: Vec<Access>,
    /// The plugin exports `Settings`: its card has a settings box, drawn
    /// from [`PluginInfo::settings`] while the Plugins tab is open.
    pub has_settings: bool,
    /// The settings box as last rendered. Settings render only while the
    /// Plugins tab shows them ([`Luna::set_settings_open`]), as TidaLuna
    /// mounts them, so this is `None` until the tab first opens.
    pub settings: Option<SettingsNode>,
    pub logs: Vec<LogLine>,
    /// Luna's live reload: the published build is checked about once a
    /// second and reinstalled when its hash changes. Off on every start.
    pub live_reload: bool,
    /// The user folded the plugin's settings away (Luna's `hideSettings`).
    pub hide_settings: bool,
    /// The plugin has stored something (settings, stores, `localStorage`
    /// items), was given permissions for good or has files or folders the
    /// user picked for it: [`Luna::reset_plugin`] has something to clear.
    pub has_stored: bool,
    /// Declared package dependencies from `package.json`.
    pub dependencies: Vec<String>,
}

/// A plugin listed in a store.
#[derive(Clone, Debug)]
pub struct StorePlugin {
    /// File name in the store (`DiscordRPC.mjs`).
    pub file: String,
    /// Install URL for [`Luna::install`].
    pub url: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    /// Where the author's name leads, when the package gives a link (`https`).
    pub author_url: Option<String>,
    /// The author's profile picture, when the package gives one (GitHub's).
    pub author_avatar: Option<String>,
    pub homepage: Option<String>,
    pub hash: Option<String>,
    /// `keywords`/`tags` from the plugin's `.json`, if it has any.
    pub tags: Vec<String>,
    pub installed: bool,
}

#[derive(Clone, Debug)]
pub struct StoreInfo {
    pub url: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub plugins: Vec<StorePlugin>,
    pub loading: bool,
    pub error: Option<String>,
    pub author: Option<String>,
    /// Where the author's name leads, when the package gives a link (`https`).
    pub author_url: Option<String>,
    /// The author's profile picture, when the package gives one (GitHub's).
    pub author_avatar: Option<String>,
    pub homepage: Option<String>,
}

/// A CSS theme (Luna's Themes tab), with the name, description and author
/// from its Neptune-style manifest comment when it has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeInfo {
    pub url: String,
    pub enabled: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    /// Where the author's name leads, when the package gives a link (`https`).
    pub author_url: Option<String>,
    /// The author's profile picture, when the package gives one (GitHub's).
    pub author_avatar: Option<String>,
    /// A miniature of the app in the theme, in Dark and in Light.
    pub preview: Option<Arc<crate::ui::theme_preview::Previews>>,
}

/// `@luna/dev`'s logging switches (Luna's core plugin settings).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DevLog {
    /// Log dispatched redux actions whose type matches `redux_filter`.
    pub redux: bool,
    /// A regular expression; empty means every action.
    pub redux_filter: String,
    /// Log IPC from native code to the render side.
    pub ipc_native: bool,
    /// Log IPC from the render side to native code.
    pub ipc_render: bool,
}

/// How an install the user asked for ended (Luna's "Install from URL").
#[derive(Clone, Debug, PartialEq)]
pub struct InstallOutcome {
    /// Increases by one per outcome.
    pub seq: u64,
    /// The plugin URL as [`normalize_plugin_url`] makes it.
    pub url: String,
    /// The plugin's name, or why it failed.
    pub result: Result<String, String>,
}

/// A plugin the automatic update check installed a new build of.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundUpdate {
    /// Increases by one per update; remember the last one seen.
    pub seq: u64,
    pub name: String,
    pub version: Option<String>,
}

/// How a settings export, import or reset ended.
#[derive(Clone, Debug, PartialEq)]
pub struct TransferOutcome {
    pub seq: u64,
    pub result: Result<String, String>,
}

/// A context-menu entry a plugin added (see [`Luna::open_context_menu`]).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ContextMenuItem {
    pub id: u64,
    pub plugin: Option<String>,
    pub text: String,
    /// The text colour the plugin gave its element (`style.color`, any CSS
    /// colour); the menu draws the label in it when it can read it.
    pub color: Option<String>,
    /// The plugin hid its element (`display: none`, `hidden`).
    pub hidden: bool,
    /// Whether the entry is disabled (`disabled` / `aria-disabled`).
    #[serde(default)]
    pub disabled: bool,
    /// Optional inline `<svg>` markup extracted from the menu entry.
    #[serde(default)]
    pub icon_svg: Option<String>,
    /// Optional inline progress fraction (`0.0..=1.0`, e.g. download progress).
    #[serde(default)]
    pub progress: Option<f32>,
}

/// A custom settings tab registered by a plugin via `@luna/ui` `SettingsTabs.register`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomSettingsTab {
    pub id: String,
    pub label: String,
    pub plugin: String,
    #[serde(default)]
    pub tree: Vec<SettingsNode>,
}

/// A keyboard shortcut registered by a plugin via `@luna/lib` `Shortcut.register`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LunaShortcutInfo {
    pub id: String,
    pub plugin: String,
    pub label: String,
    pub keys: String,
    pub enabled: bool,
}

/// What a context menu was opened on.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextTarget {
    Tracks(Vec<String>),
    Album(String),
    Playlist(String),
    Artist(String),
    Mix(String),
    AddTo(String),
    UserProfile,
}

/// Active UI theme colors synced into Luna's JS `lunaMuiTheme` and page so
/// plugin `Page.register()` UIs, `useTheme()` hooks and scripts that read
/// TIDAL's tokens match the active native theme instead of hardcoded defaults.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ThemePaletteSync {
    pub dark: bool,
    pub window: String,
    pub panel: String,
    pub surface: String,
    pub text: String,
    pub secondary: String,
    pub accent: String,
    pub themed: bool,
    /// The window's own colours for TIDAL's tokens, which `getComputedStyle`
    /// answers with. None in TIDAL's own dark look.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<std::collections::BTreeMap<String, String>>,
}

impl ThemePaletteSync {
    pub fn from_palette(p: &crate::theme::Palette) -> Self {
        let hex = |c: egui::Color32| {
            let [r, g, b, _] = c.to_srgba_unmultiplied();
            format!("#{r:02x}{g:02x}{b:02x}")
        };
        let accent = if p.themed {
            p.accent
        } else if p.dark {
            egui::Color32::from_rgb(228, 228, 231)
        } else {
            p.text
        };
        Self {
            dark: p.dark,
            window: hex(p.window),
            panel: hex(p.panel),
            surface: hex(p.surface),
            text: hex(p.text),
            secondary: hex(p.secondary),
            accent: hex(accent),
            themed: p.themed,
            tokens: (*p != crate::theme::Palette::dark())
                .then(|| crate::ui::plugin_dom::palette_tokens(p)),
        }
    }
}

/// Everything the Plugins page needs, refreshed after each change.
#[derive(Clone, Debug, Default)]
pub struct LunaSnapshot {
    pub plugins: Vec<PluginInfo>,
    pub stores: Vec<StoreInfo>,
    /// Entries plugins added to the context menu opened last.
    pub context_menu: Vec<ContextMenuItem>,
    /// Messages not attributable to one plugin.
    pub runtime_log: Vec<LogLine>,
    /// Set if the runtime itself failed (QuickJS could not start, the thread
    /// panicked).
    pub runtime_error: Option<String>,
    /// Bumped on every change.
    pub version: u64,
    pub themes: Vec<ThemeInfo>,
    pub dev_log: DevLog,
    /// Luna's local dev store, only while it answers.
    pub dev_store: Option<StoreInfo>,
    /// The latest installs asked for by URL (newest last, a few kept).
    pub install_outcomes: Vec<InstallOutcome>,
    /// Updates the background check applied (newest last, a few kept).
    pub background_updates: Vec<BackgroundUpdate>,
    pub transfer: Option<TransferOutcome>,
    /// Programs plugins are waiting to run, for the user to answer (oldest
    /// first).
    pub program_requests: Vec<ProgramRequest>,
    /// Permissions plugins are waiting for (the TIDAL sign-in, system-wide
    /// shortcuts, a program's pipe, saving TIDAL audio), oldest first.
    pub permission_requests: Vec<PermissionRequest>,
    /// Message boxes plugins are waiting on (`confirm`, `showMessageBox`),
    /// oldest first.
    pub message_boxes: Vec<MessageBox>,
    /// Permissions denied for each plugin during this run (cleared by
    /// [`Luna::clear_denied`]).
    pub denied_permissions: std::collections::BTreeMap<String, Vec<Access>>,
    /// Session-only ("Allow once") permission grants per plugin, each
    /// revocable via [`Luna::revoke_permission`].
    pub once_grants: std::collections::BTreeMap<String, Vec<Access>>,
    /// Session-only ("Allow once") program grants per plugin, each revocable
    /// via [`Luna::revoke_program`].
    pub once_programs: std::collections::BTreeMap<String, Vec<String>>,
    /// Plugins with active temporary ("Allow for a minute") account write
    /// grants, revocable via [`Luna::revoke_account_writes`].
    pub once_account_writes: std::collections::BTreeSet<String>,
    /// Programs denied for each plugin during this run (cleared by
    /// [`Luna::clear_denied`]).
    pub denied_programs: std::collections::BTreeMap<String, Vec<String>>,
    /// Plugins denied account writes during this run (cleared by
    /// [`Luna::clear_denied`]).
    pub denied_account_writes: std::collections::BTreeSet<String>,
    /// Monotonic load sequence for each currently running plugin, used to
    /// detect mid-session plugin loads and deliver initial state.
    pub loaded_seqs: std::collections::BTreeMap<String, u64>,
    /// Custom settings tabs registered by plugins via `SettingsTabs.register`.
    pub custom_tabs: Vec<CustomSettingsTab>,
    /// Keyboard shortcuts registered by plugins via `@luna/lib` `Shortcut`.
    pub shortcuts: Vec<LunaShortcutInfo>,
}

impl LunaSnapshot {
    /// Session-denied permissions for `plugin`.
    pub fn denied_for(&self, plugin: &str) -> &[Access] {
        self.denied_permissions
            .get(plugin)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Session-only ("Allow once") permission grants for `plugin`.
    pub fn once_grants_for(&self, plugin: &str) -> &[Access] {
        self.once_grants
            .get(plugin)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Session-only ("Allow once") program grants for `plugin`.
    pub fn once_programs_for(&self, plugin: &str) -> &[String] {
        self.once_programs
            .get(plugin)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether `plugin` holds a temporary ("Allow for a minute") account write grant.
    pub fn once_account_writes_for(&self, plugin: &str) -> bool {
        self.once_account_writes.contains(plugin)
    }

    /// Session-denied programs for `plugin`.
    pub fn denied_programs_for(&self, plugin: &str) -> &[String] {
        self.denied_programs
            .get(plugin)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether `plugin` was denied account writes in this session.
    pub fn denied_account_writes_for(&self, plugin: &str) -> bool {
        self.denied_account_writes.contains(plugin)
    }

    /// Scope of an active permission grant for `plugin`, if granted.
    pub fn grant_scope(&self, plugin: &str, access: &Access) -> Option<GrantScope> {
        if self
            .plugins
            .iter()
            .find(|p| p.name == plugin)
            .is_some_and(|p| p.grants.contains(access))
        {
            return Some(GrantScope::Always);
        }
        if self.once_grants_for(plugin).contains(access) {
            return Some(GrantScope::Once);
        }
        None
    }
}

/// A plugin's question to the user with a few buttons: Luna's `confirm` and
/// Electron's `dialog.showMessageBox`. Drawn over the whole app; the answer
/// is the index of the button clicked, or `None` for Esc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageBox {
    pub id: u64,
    /// The plugin's package name.
    pub plugin: String,
    pub title: String,
    pub message: String,
    pub detail: String,
    /// Button labels, the default one `default_id`.
    pub buttons: Vec<String>,
    pub default_id: usize,
    /// A plugin's request to install this address: the app installs it
    /// itself when the first button is clicked (the plugin cannot skip the
    /// question), see `LunaPlugin#install`.
    pub install: Option<String>,
}

pub(crate) enum Msg {
    Event(LunaEvent),
    Install(String),
    Update(String),
    Uninstall(String),
    SetEnabled(String, bool),
    ResetPlugin(String),
    Reload(String),
    CheckUpdates,
    /// Check for updates and only flag them ([`PluginInfo::update_available`]).
    LookForUpdates,
    InstallDev(String),
    Import {
        url: String,
        enabled: bool,
        storage: Option<serde_json::Value>,
    },
    AddStore(String),
    RemoveStore(String),
    RefreshStores,
    RefreshDevStore,
    SetLiveReload(String, bool),
    SetHideSettings(String, bool),
    SettingsOpen(bool),
    InstallTheme(String),
    SetThemeEnabled(String, bool),
    ReloadTheme(String),
    UninstallTheme(String),
    DisableThemes,
    SetDevLog(DevLog),
    ExportSettings {
        path: PathBuf,
        include_code: bool,
    },
    ImportSettings(PathBuf),
    ResetAll,
    SettingsInput {
        plugin: String,
        id: String,
        value: SettingValue,
    },
    ContextMenu(ContextTarget),
    ContextClick(u64),
    OpDone {
        id: f64,
        ok: bool,
        json: String,
    },
    Net(net::NetEvent),
    /// A plugin WebSocket event (`src/luna/ws.rs`).
    Ws(ws::WsEvent),
    /// A program a plugin started did something.
    Child(child::ChildEvent),
    /// A forked process (`child_process.fork`) did something or asks for
    /// an op.
    Fork(fork::FromChild),
    /// A dedicated Web Worker (`new Worker(...)`) sent a message or asked for
    /// a host op.
    Worker(worker::FromWorker),
    /// The user answered a [`ProgramRequest`].
    ProgramAnswer {
        id: u64,
        choice: ProgramChoice,
    },
    /// The user answered a [`MessageBox`] (`None`: Esc).
    BoxAnswer {
        id: u64,
        button: Option<usize>,
    },
    /// The user took back a program permission.
    RevokeProgram {
        plugin: String,
        program: String,
    },
    /// The user took back the permission to change their account.
    RevokeAccountWrites(String),
    /// The user answered a [`PermissionRequest`].
    PermissionAnswer {
        id: u64,
        choice: ProgramChoice,
    },
    /// The user took back a permission given with Always.
    RevokePermission {
        plugin: String,
        access: Access,
    },
    /// Clear session-denied permissions for `plugin` so it can ask again.
    ClearDenied {
        plugin: String,
    },
    /// Deliver current state events only to a newly loaded plugin.
    DeliverToPlugin {
        plugin: String,
        events: Vec<LunaEvent>,
    },
    /// A plugin's system-wide shortcut was pressed.
    Hotkey {
        plugin: String,
        accelerator: String,
    },
    Fetched(runtime::Fetched),
    Sync(Sender<()>),
    /// A user action plugins may cancel; the reply says whether to go on.
    Dispatch {
        kind: String,
        payload: serde_json::Value,
        reply: Sender<bool>,
    },
    /// The UI's anchor tree changed (DOM bridge).
    /// A new host tree is in [`runtime::TreeCell`].
    DomSync,
    /// User input on a host widget or a plugin element, its number among
    /// the input events the UI sent (`TreeSlot::events`), and where to say
    /// whether a listener cancelled it (see [`Luna::dom_event_verdict`]).
    DomEvent(dom::DomEvent, u64, Option<Sender<bool>>),
    /// The window was hidden (minimized, closed to the tray) or shown again.
    Hidden(bool),
    /// The window gained or lost the keyboard focus.
    Focused(bool),
    /// The monitors changed ([`screen`]).
    Screens,
    /// The user edited (`Some`) or closed (`None`) a plugin's editor.
    Editor {
        window: u32,
        text: Option<String>,
    },
    /// A plugin window's page, or the user on that window (see [`page`]).
    Page(page::FromPage),
    /// Sync the active app/native theme palette into Luna's `lunaMuiTheme`
    /// and page.
    ThemePalette(ThemePaletteSync),
    /// Resolve a playable loopback stream for a plugin-registered track,
    /// gated behind [`Access::LocalPlayback`].
    ResolveLocalPlayback {
        plugin: String,
        track_id: String,
        quality: crate::tidal_engine::Quality,
        reply: Sender<Result<crate::tidal_engine::StreamInfo, String>>,
    },
    Shutdown,
}

/// Handle to the running Luna runtime. Cheap to clone; every method returns
/// at once (work happens on the Luna thread) and results show up in
/// [`Luna::snapshot`].
#[derive(Clone)]
pub struct Luna {
    tx: Sender<Msg>,
    shared: Arc<Mutex<LunaSnapshot>>,
    /// What plugins did to the virtual DOM, for the UI (see [dom]).
    overlay: Arc<Mutex<Arc<dom::DomOverlay>>>,
    /// The newest host tree, for the runtime (see [`Luna::sync_dom`]).
    trees: runtime::TreeCell,
    /// The plugins' own windows (see [`page`]).
    pages: Arc<page::PageWindows>,
    /// Redux action types that currently have at least one JS interceptor.
    intercepted: Arc<InterceptorSet>,
    /// Count of UI-thread callers currently blocked waiting on Luna.
    interactive_waiters: Arc<AtomicU32>,
    /// Whether any plugin, theme, live/dev watcher, or non-empty overlay is
    /// currently active. When false, the UI skips per-frame DOM bridge work.
    active_content: Arc<std::sync::atomic::AtomicBool>,
    /// Last synced native theme version + light polarity key `(version << 1) | light`.
    theme_sync_sig: Arc<std::sync::atomic::AtomicU64>,
    thread: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl Luna {
    /// Start the runtime thread, load enabled plugins and (if configured)
    /// check for updates.
    pub fn start(config: LunaConfig, host: Arc<dyn LunaHost>) -> anyhow::Result<Luna> {
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Mutex::new(LunaSnapshot::default()));
        let views = runtime::Views::default();
        let thread = runtime::spawn(config, host, tx.clone(), rx, shared.clone(), views.clone())?;
        Ok(Luna {
            tx,
            shared,
            overlay: views.overlay,
            trees: views.trees,
            pages: views.pages,
            intercepted: views.intercepted,
            interactive_waiters: views.interactive_waiters,
            active_content: views.active_content,
            theme_sync_sig: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            thread: Arc::new(Mutex::new(Some(thread))),
        })
    }

    /// Whether any enabled plugin, active theme, live watcher, or non-empty
    /// overlay is currently active. Single atomic load on the UI thread so an
    /// idle Luna runtime with zero plugins and zero themes stays zero-overhead.
    #[inline]
    pub fn has_active_content(&self) -> bool {
        self.active_content.load(Ordering::Acquire)
    }

    /// Whether any plugin or internal listener currently registered a Redux
    /// interceptor for `kind`. Cheap on the UI thread (single atomic load when
    /// no interceptors exist).
    #[inline]
    pub fn has_interceptor(&self, kind: &str) -> bool {
        self.intercepted.contains(kind)
    }

    /// Signal that the UI thread is entering a bounded synchronous wait for
    /// Luna. Wakes any in-flight `dom.wait_layout` on the Luna thread so it
    /// yields immediately instead of deadlocking with UI input.
    pub fn enter_interactive_wait(&self) -> InteractiveWaitGuard {
        self.interactive_waiters.fetch_add(1, Ordering::AcqRel);
        self.trees.1.notify_all();
        InteractiveWaitGuard {
            waiters: Arc::clone(&self.interactive_waiters),
        }
    }

    /// The plugins' open windows (Electron's `BrowserWindow`), for the UI
    /// to show. Cheap while none is open: one atomic load.
    pub fn plugin_windows(&self) -> Vec<Arc<page::PageWindow>> {
        self.pages.all()
    }

    /// What plugins did to the virtual DOM, for the UI to render. Cheap:
    /// an Arc clone; compare [dom::DomOverlay::version] to see changes.
    pub fn dom_overlay(&self) -> Arc<dom::DomOverlay> {
        self.overlay.lock().map(|o| o.clone()).unwrap_or_default()
    }

    /// Mirror the UI's anchor tree into the plugins' document. Send it
    /// only when it changed (the caller compares with the last tree sent).
    /// Trees coalesce: the runtime reconciles the newest one, and a plugin
    /// measuring after its change can wait for it (`dom.wait_layout`).
    pub fn sync_dom(&self, tree: impl Into<Arc<dom::HostTree>>) {
        let tree = tree.into();
        self.sync_theme(tree.light);
        let (slot, arrived) = &*self.trees;
        if let Ok(mut slot) = slot.lock() {
            slot.tree = Some(tree);
            slot.sent += 1;
            slot.events_before_tree = slot.events;
            arrived.notify_all();
        }
        let _ = self.tx.send(Msg::DomSync);
    }

    /// Tell the runtime of another theme's colours, once: with a tree, and
    /// on a page that stays as it is while the theme changes.
    pub fn sync_theme(&self, light: bool) {
        let native_ver = crate::native_theme::version();
        let sig = (native_ver << 1) | u64::from(light) | (1u64 << 63);
        if self.theme_sync_sig.swap(sig, Ordering::AcqRel) != sig {
            let pal = crate::native_theme::active().map_or_else(
                || {
                    if light {
                        crate::theme::Palette::light()
                    } else {
                        crate::theme::Palette::dark()
                    }
                },
                |nt| nt.chosen,
            );
            self.sync_theme_palette(&pal);
        }
    }

    /// Push the active app or native theme palette into Luna's `lunaMuiTheme`
    /// and what its page answers for TIDAL's tokens.
    pub fn sync_theme_palette(&self, palette: &crate::theme::Palette) {
        let _ = self
            .tx
            .send(Msg::ThemePalette(ThemePaletteSync::from_palette(palette)));
    }

    /// The UI starts a frame with overlay `version`, which can move boxes
    /// from the one it drew before ([`dom::DomOverlay::may_move_boxes`]):
    /// the tree of its next pass says it was laid out with it, and a plugin
    /// reading a box meanwhile waits for that tree. Cheap enough for every
    /// such frame.
    pub fn drawing_boxes(&self, version: u64) {
        let (slot, arrived) = &*self.trees;
        if let Ok(mut slot) = slot.lock() {
            slot.drawing(version);
            arrived.notify_all();
        }
    }

    /// Set the time a plugin's wait for laid-out boxes goes by
    /// (`dom.wait_layout`), for a test that drives it.
    #[cfg(test)]
    pub(crate) fn set_layout_clock(&self, at: std::time::Instant) {
        let (slot, arrived) = &*self.trees;
        if let Ok(mut slot) = slot.lock() {
            slot.set_clock(at);
            arrived.notify_all();
        }
    }

    /// While a plugin's read waits for laid-out boxes, the time it last
    /// went by ([`Luna::set_layout_clock`]).
    #[cfg(test)]
    pub(crate) fn layout_waiting(&self) -> Option<std::time::Instant> {
        self.trees.0.lock().ok().and_then(|s| s.waiting)
    }

    /// Forward user input to the plugins' DOM listeners. A tree the UI
    /// sends after it holds the app's answer to the input (the menu a
    /// right-click opens) and reaches the document once the listeners of
    /// every event sent before that tree ran, as a page in Chromium changes
    /// only once the events it dispatched are handled.
    pub fn dom_event(&self, event: dom::DomEvent) {
        let number = self.number_event();
        let _ = self.tx.send(Msg::DomEvent(event, number, None));
    }

    /// The number of the input event about to be sent (from 1).
    fn number_event(&self) -> u64 {
        self.trees.0.lock().map_or(0, |mut slot| {
            slot.events += 1;
            slot.events
        })
    }

    /// [`Luna::dom_event`], waiting at most `wait` for the listeners to
    /// run: `Some(true)` when one cancelled the event (`preventDefault()`,
    /// or `stopPropagation()` before it reached TIDAL's root, where React's
    /// handlers run), `None` when the answer did not come in time (the
    /// event still goes to the listeners).
    pub fn dom_event_verdict(&self, event: dom::DomEvent, wait: Duration) -> Option<bool> {
        let number = self.number_event();
        let (tx, rx) = std::sync::mpsc::channel();
        let _wait_guard = self.enter_interactive_wait();
        let started = ui_stats::ui_enabled().then(std::time::Instant::now);
        self.tx.send(Msg::DomEvent(event, number, Some(tx))).ok()?;
        let res = rx.recv_timeout(wait).ok();
        if let Some(started) = started {
            ui_stats::record_input_verdict(started.elapsed(), res.is_none());
        }
        res
    }

    /// Plugins the background check updated after `seq` (cheap: no full
    /// snapshot is cloned).
    pub fn background_updates_since(&self, seq: u64) -> Vec<BackgroundUpdate> {
        self.shared
            .lock()
            .map(|s| {
                s.background_updates
                    .iter()
                    .filter(|u| u.seq > seq)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The program question to show the user next, if any. Cheap enough to
    /// ask every frame.
    pub fn pending_program(&self) -> Option<ProgramRequest> {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.program_requests.first().cloned())
    }

    /// The user answered the question [`Luna::pending_program`] returned.
    pub fn answer_program(&self, id: u64, choice: ProgramChoice) {
        let _ = self.tx.send(Msg::ProgramAnswer { id, choice });
    }

    /// The message box to show the user next, if a plugin asked one.
    pub fn pending_message_box(&self) -> Option<MessageBox> {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.message_boxes.first().cloned())
    }

    /// The user answered [`Luna::pending_message_box`].
    pub fn answer_message_box(&self, id: u64, button: Option<usize>) {
        let _ = self.tx.send(Msg::BoxAnswer { id, button });
    }

    /// Take back a permission given with Always: the plugin is asked again,
    /// and programs it has running under it stop.
    pub fn revoke_program(&self, plugin: &str, program: &str) {
        let _ = self.tx.send(Msg::RevokeProgram {
            plugin: plugin.to_string(),
            program: program.to_string(),
        });
    }

    /// Take back the permission given with Always to change the account:
    /// the plugin is asked again.
    pub fn revoke_account_writes(&self, plugin: &str) {
        let _ = self.tx.send(Msg::RevokeAccountWrites(plugin.to_string()));
    }

    /// The permission question to show the user next, if any. Cheap enough
    /// to ask every frame.
    pub fn pending_permission(&self) -> Option<PermissionRequest> {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.permission_requests.first().cloned())
    }

    /// The user answered the question [`Luna::pending_permission`] returned.
    pub fn answer_permission(&self, id: u64, choice: ProgramChoice) {
        let _ = self.tx.send(Msg::PermissionAnswer { id, choice });
    }

    /// Take back a permission given with Always: the plugin is asked again
    /// (and its system-wide shortcuts, pipe connections or audio downloads
    /// under it stop).
    pub fn revoke_permission(&self, plugin: &str, access: &Access) {
        let _ = self.tx.send(Msg::RevokePermission {
            plugin: plugin.to_string(),
            access: access.clone(),
        });
    }

    /// Clear session-denied permissions for `plugin` so it can ask again,
    /// reloading the plugin if it is enabled.
    pub fn clear_denied(&self, plugin: &str) {
        let _ = self.tx.send(Msg::ClearDenied {
            plugin: plugin.to_string(),
        });
    }

    /// Deliver initial state events to a single newly loaded plugin without
    /// re-notifying already-running plugins.
    pub fn deliver_events_to_plugin(&self, plugin: &str, events: Vec<LunaEvent>) {
        if events.is_empty() {
            return;
        }
        let _ = self.tx.send(Msg::DeliverToPlugin {
            plugin: plugin.to_string(),
            events,
        });
    }

    pub fn snapshot(&self) -> LunaSnapshot {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// [`LunaSnapshot::version`] without copying the snapshot.
    pub fn snapshot_version(&self) -> u64 {
        self.shared.lock().map(|s| s.version).unwrap_or_default()
    }

    /// The window is hidden (minimized or closed to the tray) or visible
    /// again. As in a browser's background tab, plugins then see
    /// `document.hidden`, get `visibilitychange`, their animation frames
    /// pause and their timers run at most once a second.
    /// The window gained or lost focus: decorative animation frames run
    /// slower while it is in the background.
    pub fn set_focused(&self, focused: bool) {
        let _ = self.tx.send(Msg::Focused(focused));
    }

    pub fn set_hidden(&self, hidden: bool) {
        let _ = self.tx.send(Msg::Hidden(hidden));
    }

    /// The monitors changed: plugins listening on Electron's `screen` hear
    /// `display-added`, `display-removed` and `display-metrics-changed`.
    pub fn screens_changed(&self) {
        let _ = self.tx.send(Msg::Screens);
    }

    /// Tell plugins something happened.
    pub fn event(&self, event: LunaEvent) {
        let _ = self.tx.send(Msg::Event(event));
    }

    /// Install from a release URL (`.../DiscordRPC`, `.mjs`/`.json` suffixes
    /// are stripped) or a store entry's [`StorePlugin::url`].
    pub fn install(&self, url: &str) {
        let _ = self.tx.send(Msg::Install(url.to_string()));
    }

    /// Update an already-installed plugin from its release URL while preserving
    /// its current enabled/disabled state.
    pub fn update(&self, url: &str) {
        let _ = self.tx.send(Msg::Update(url.to_string()));
    }

    /// Remove a plugin and everything it left: its code, its data folder
    /// (downloaded models included), its settings and stores, its
    /// permissions. Disabling it ([`Luna::set_enabled`]) deletes none of that.
    pub fn uninstall(&self, name: &str) {
        let _ = self.tx.send(Msg::Uninstall(name.to_string()));
    }

    /// Put a plugin back to its defaults: what it stored (settings, named
    /// stores, `localStorage` items) and the permission answers it was given
    /// (Always included) are cleared and it runs again. It stays installed
    /// and keeps its enabled state, its code and its data folder (downloaded
    /// models). What another installed plugin also stored stays.
    pub fn reset_plugin(&self, name: &str) {
        let _ = self.tx.send(Msg::ResetPlugin(name.to_string()));
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) {
        let _ = self.tx.send(Msg::SetEnabled(name.to_string(), enabled));
    }

    /// Unload and load again (same code).
    pub fn reload(&self, name: &str) {
        let _ = self.tx.send(Msg::Reload(name.to_string()));
    }

    /// Check for updates and install the new builds.
    pub fn check_updates(&self) {
        let _ = self.tx.send(Msg::CheckUpdates);
    }

    /// Check for updates without installing: plugins with a newer build get
    /// [`PluginInfo::update_available`]; [`Luna::install`] their `url` to
    /// update.
    pub fn look_for_updates(&self) {
        let _ = self.tx.send(Msg::LookForUpdates);
    }

    /// Development install: `source` is a built `.mjs` file, a folder
    /// holding one or more, or a `http://127.0.0.1:<port>/Plugin.mjs` dev
    /// server URL. A `.json` next to it supplies the name (else the file
    /// name is used). The plugin reloads when the source changes (checked
    /// about once a second while any dev plugin exists).
    pub fn install_dev(&self, source: &str) {
        let _ = self.tx.send(Msg::InstallDev(source.to_string()));
    }

    /// Install `url` as [`Luna::install`] does, seeding the plugin's saved
    /// settings (`storage`, the object Luna keeps per plugin) before it
    /// first loads, then set it enabled or not. Used by the TidaLuna import.
    pub fn import_plugin(&self, url: &str, enabled: bool, storage: Option<serde_json::Value>) {
        let _ = self.tx.send(Msg::Import {
            url: url.to_string(),
            enabled,
            storage,
        });
    }

    pub fn add_store(&self, url: &str) {
        let _ = self.tx.send(Msg::AddStore(url.to_string()));
    }

    pub fn remove_store(&self, url: &str) {
        let _ = self.tx.send(Msg::RemoveStore(url.to_string()));
    }

    pub fn refresh_stores(&self) {
        let _ = self.tx.send(Msg::RefreshStores);
    }

    /// Ask the local dev store again; it is never saved as a store.
    pub fn refresh_dev_store(&self) {
        let _ = self.tx.send(Msg::RefreshDevStore);
    }

    /// Luna's live reload toggle (see [`PluginInfo::live_reload`]).
    pub fn set_live_reload(&self, name: &str, on: bool) {
        let _ = self.tx.send(Msg::SetLiveReload(name.to_string(), on));
    }

    /// Fold a plugin's settings away or show them again (kept).
    pub fn set_hide_settings(&self, name: &str, hide: bool) {
        let _ = self.tx.send(Msg::SetHideSettings(name.to_string(), hide));
    }

    /// The Plugins tab opened or closed. As in TidaLuna, a plugin's
    /// `Settings` component is mounted only while its card shows it (the
    /// tab is open, the plugin runs and its settings are not folded away)
    /// and unmounted when the tab closes, so it never runs at load.
    pub fn set_settings_open(&self, open: bool) {
        let _ = self.tx.send(Msg::SettingsOpen(open));
    }

    /// Add a CSS theme by URL, enabled; its CSS is fetched in the background.
    pub fn install_theme(&self, url: &str) {
        let _ = self.tx.send(Msg::InstallTheme(url.trim().to_string()));
    }

    pub fn set_theme_enabled(&self, url: &str, on: bool) {
        let _ = self.tx.send(Msg::SetThemeEnabled(url.to_string(), on));
    }

    /// Fetch a theme's CSS again.
    pub fn reload_theme(&self, url: &str) {
        let _ = self.tx.send(Msg::ReloadTheme(url.to_string()));
    }

    pub fn uninstall_theme(&self, url: &str) {
        let _ = self.tx.send(Msg::UninstallTheme(url.to_string()));
    }

    /// Luna's emergency Ctrl+Shift+T: turn every theme off.
    /// The user changed the text of a plugin editor opened by
    /// [`HostCommand::OpenEditor`], or closed it (`None`).
    pub fn editor_input(&self, window: u32, text: Option<String>) {
        let _ = self.tx.send(Msg::Editor { window, text });
    }

    pub fn disable_themes(&self) {
        let _ = self.tx.send(Msg::DisableThemes);
    }

    /// `@luna/dev`'s redux and IPC logging (to the runtime log).
    pub fn set_dev_log(&self, log: DevLog) {
        let _ = self.tx.send(Msg::SetDevLog(log));
    }

    /// Write Luna's settings export (`ExportData`, version 1) to `path`;
    /// the result shows in [`LunaSnapshot::transfer`].
    pub fn export_settings(&self, path: PathBuf, include_code: bool) {
        let _ = self.tx.send(Msg::ExportSettings { path, include_code });
    }

    /// Replace every plugin, plugin setting, theme and store URL with the
    /// ones in a Luna settings export (TidaLuna's own files included).
    pub fn import_settings(&self, path: PathBuf) {
        let _ = self.tx.send(Msg::ImportSettings(path));
    }

    /// Remove every plugin, plugin setting and theme; stores go back to
    /// the defaults.
    pub fn reset_all(&self) {
        let _ = self.tx.send(Msg::ResetAll);
    }

    /// The user changed a setting (or pressed a button) on the Plugins page.
    pub fn settings_input(&self, plugin: &str, id: &str, value: SettingValue) {
        let _ = self.tx.send(Msg::SettingsInput {
            plugin: plugin.to_string(),
            id: id.to_string(),
            value,
        });
    }

    /// A context menu opened; plugins' entries appear in
    /// [`LunaSnapshot::context_menu`] shortly after.
    pub fn open_context_menu(&self, target: ContextTarget) {
        let _ = self.tx.send(Msg::ContextMenu(target));
    }

    pub fn click_context_menu(&self, id: u64) {
        let _ = self.tx.send(Msg::ContextClick(id));
    }

    /// Offer a user action (TIDAL redux `type` + `payload`, e.g.
    /// `playQueue/MOVE_NEXT`) to the plugins' interceptors. The receiver
    /// gets `false` when one of them cancelled it (returned `true`), `true`
    /// otherwise; it disconnects if the runtime is gone. Never blocks.
    pub fn dispatch_cancelable(
        &self,
        kind: &str,
        payload: serde_json::Value,
    ) -> std::sync::mpsc::Receiver<bool> {
        let (reply, rx) = std::sync::mpsc::channel();
        let _ = self.tx.send(Msg::Dispatch {
            kind: kind.to_string(),
            payload,
            reply,
        });
        rx
    }

    /// Wait until everything sent so far has been handled and the plugins'
    /// pending promise jobs ran (not their timers or network replies).
    pub fn sync(&self, timeout: Duration) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.tx.send(Msg::Sync(tx)).is_err() {
            return false;
        }
        rx.recv_timeout(timeout).is_ok()
    }

    /// Unload every plugin (their `unloads` run) and stop the thread.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(t) = self.thread.lock().ok().and_then(|mut t| t.take()) {
            let _ = t.join();
        }
    }
}

/// Cap on how many virtual/local tracks one plugin may register at once.
const MAX_PLUGIN_TRACKS_PER_PLUGIN: usize = 20_000;

/// How long [`resolve_plugin_stream`] waits for the permission prompt and
/// plugin loopback lookup to settle.
const LOCAL_PLAYBACK_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct LocalPlaybackRegistry {
    runtimes: std::collections::BTreeMap<u64, Sender<Msg>>,
    tracks: std::collections::BTreeMap<u64, std::collections::HashMap<String, PluginTrack>>,
}

static LOCAL_PLAYBACK: Mutex<Option<LocalPlaybackRegistry>> = Mutex::new(None);

fn with_local_playback<R>(f: impl FnOnce(&mut LocalPlaybackRegistry) -> R) -> R {
    let mut guard = LOCAL_PLAYBACK.lock().unwrap_or_else(|p| p.into_inner());
    let reg = guard.get_or_insert_with(LocalPlaybackRegistry::default);
    f(reg)
}

pub(crate) fn register_local_playback_runtime(id: RuntimeId, tx: Sender<Msg>) {
    with_local_playback(|reg| {
        reg.runtimes.insert(id.0, tx);
    });
}

pub(crate) fn unregister_runtime_local_playback(id: RuntimeId) {
    with_local_playback(|reg| {
        reg.runtimes.remove(&id.0);
        reg.tracks.remove(&id.0);
    });
}

pub(crate) fn register_plugin_tracks(id: RuntimeId, plugin: &str, items: &[PluginTrack]) {
    if plugin.is_empty() || items.is_empty() {
        return;
    }
    with_local_playback(|reg| {
        let map = reg.tracks.entry(id.0).or_default();
        let mut owned = map.values().filter(|t| t.plugin == plugin).count();
        for item in items {
            let track_id = item.id.trim();
            if track_id.is_empty() {
                continue;
            }
            if let Some(existing) = map.get(track_id) {
                if existing.plugin != plugin {
                    continue;
                }
            } else {
                if owned >= MAX_PLUGIN_TRACKS_PER_PLUGIN {
                    break;
                }
                owned += 1;
            }
            let mut stored = item.clone();
            stored.id = track_id.to_string();
            stored.plugin = plugin.to_string();
            map.insert(track_id.to_string(), stored);
        }
    });
}

pub(crate) fn unregister_plugin_tracks(id: RuntimeId, plugin: &str) {
    with_local_playback(|reg| {
        if let Some(map) = reg.tracks.get_mut(&id.0) {
            map.retain(|_, track| track.plugin != plugin);
            if map.is_empty() {
                reg.tracks.remove(&id.0);
            }
        }
    });
}

fn find_plugin_track(track_id: &str) -> Option<(u64, PluginTrack)> {
    with_local_playback(|reg| {
        reg.tracks
            .iter()
            .rev()
            .find_map(|(&rt_id, map)| map.get(track_id).cloned().map(|track| (rt_id, track)))
    })
}

fn plugin_track_to_model(track: PluginTrack) -> crate::api::models::Track {
    use crate::api::models::{Album, ArtistRef, Image, Track};
    let images = track
        .cover_url
        .filter(|u| !u.trim().is_empty())
        .map(|url| {
            vec![Image {
                url,
                width: Some(640),
                height: Some(640),
            }]
        })
        .unwrap_or_default();
    let album = (!track.album.is_empty() || !images.is_empty()).then(|| Album {
        id: String::new(),
        name: track.album,
        uri: String::new(),
        images,
        ..Album::default()
    });
    let artists = track
        .artists
        .into_iter()
        .filter(|name| !name.trim().is_empty())
        .map(|name| ArtistRef {
            name,
            ..ArtistRef::default()
        })
        .collect();
    Track {
        id: Some(track.id.clone()),
        name: if track.title.is_empty() {
            track.id.clone()
        } else {
            track.title
        },
        uri: format!("tidal:track:{}", track.id),
        duration_ms: track.duration_ms,
        explicit: track.explicit,
        artists,
        album,
        track_number: (track.track_number > 0).then_some(track.track_number),
        disc_number: (track.disc_number > 0).then_some(track.disc_number),
        is_local: true,
        is_playable: Some(true),
        audio_quality: track.audio_quality,
        ..Track::default()
    }
}

/// Whether `track_id` is currently registered by an active plugin.
pub fn has_plugin_track(track_id: &str) -> bool {
    find_plugin_track(track_id).is_some()
}

/// Metadata for a plugin-registered track, as an app [`crate::api::models::Track`].
pub fn plugin_track(track_id: &str) -> Option<crate::api::models::Track> {
    find_plugin_track(track_id).map(|(_, track)| plugin_track_to_model(track))
}

/// Metadata for a plugin-registered track, as an engine [`crate::tidal_engine::LocalTrack`].
pub fn plugin_local_track(track_id: &str) -> Option<crate::tidal_engine::LocalTrack> {
    plugin_track(track_id).map(crate::api::tidal_catalog::local_track)
}

/// Resolves a verified loopback stream for a plugin-registered track.
///
/// Returns `None` if `track_id` is not registered by any active plugin (so
/// normal TIDAL tracks fall straight through to TIDAL's API). Returns
/// `Some(Ok(stream))` when [`Access::LocalPlayback`] is granted and the
/// owning plugin returns an unencrypted BTS manifest pointing to one of its
/// own active loopback HTTP listeners.
pub fn resolve_plugin_stream(
    track_id: &str,
    quality: crate::tidal_engine::Quality,
) -> Option<Result<crate::tidal_engine::StreamInfo, String>> {
    let (tx, track) = with_local_playback(|reg| {
        let (rt_id, track) = reg
            .tracks
            .iter()
            .rev()
            .find_map(|(&rt_id, map)| map.get(track_id).cloned().map(|t| (rt_id, t)))?;
        let tx = reg.runtimes.get(&rt_id).cloned()?;
        Some((tx, track))
    })?;
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    if tx
        .send(Msg::ResolveLocalPlayback {
            plugin: track.plugin,
            track_id: track.id,
            quality,
            reply: reply_tx,
        })
        .is_err()
    {
        return Some(Err("the plugin runtime is no longer running".into()));
    }
    match reply_rx.recv_timeout(LOCAL_PLAYBACK_TIMEOUT) {
        Ok(res) => Some(res),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            Some(Err("timed out waiting for local audio playback".into()))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Some(Err("the plugin stopped before providing audio".into()))
        }
    }
}

// Thread-local override set synchronously around `LunaHost::changed()` when the
// publishing runtime updates snapshot prompt state (program, permission, or
// message box). `None` means a non-prompt change (canvas, overlay, page) that
// must not overwrite `AppHost::urgent_prompts` back to `false`.
thread_local! {
    static URGENT_CHANGE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn is_urgent_change() -> bool {
    URGENT_CHANGE.with(|c| c.get() == Some(true))
}

pub(crate) fn urgent_change_override() -> Option<bool> {
    URGENT_CHANGE.with(std::cell::Cell::get)
}

pub(crate) fn with_urgent_change<R>(urgent: bool, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<bool>);
    impl Drop for Reset {
        fn drop(&mut self) {
            URGENT_CHANGE.with(|c| c.set(self.0));
        }
    }
    let prev = URGENT_CHANGE.with(|c| c.replace(Some(urgent)));
    let _reset = Reset(prev);
    f()
}

#[cfg(test)]
mod config_and_prompt_tests {
    use super::*;

    #[test]
    fn default_watchdog_is_fifteen_seconds() {
        let cfg = LunaConfig::new(PathBuf::from("luna-test"));
        assert_eq!(cfg.watchdog, Duration::from_secs(15));
    }

    #[test]
    fn urgent_change_flag_is_scoped_to_callback() {
        assert!(!is_urgent_change());
        assert_eq!(urgent_change_override(), None);
        with_urgent_change(true, || {
            assert!(is_urgent_change());
            assert_eq!(urgent_change_override(), Some(true));
            with_urgent_change(false, || {
                assert!(!is_urgent_change());
                assert_eq!(urgent_change_override(), Some(false));
            });
            assert!(is_urgent_change());
            assert_eq!(urgent_change_override(), Some(true));
        });
        assert!(!is_urgent_change());
        assert_eq!(urgent_change_override(), None);
    }
}
