//! Installed themes as one set: each theme once whatever URL it came by,
//! one theme applied at a time, and a readable name for themes whose CSS
//! does not name itself.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value, json};

/// Whether TidaLuna CSS themes are handled by the pure-Rust Native Theme Engine
/// instead of being injected as `<style data-luna-theme>` tags into QuickJS.
/// Defaults to `true` in production builds and `false` in unit tests so legacy
/// QuickJS cascade tests continue exercising `<style data-luna-theme>` directly
/// while Wave 2E tests can explicitly test both modes.
static NATIVE_THEME_MODE: AtomicBool = AtomicBool::new(cfg!(not(test)));

/// Enable or disable Native Theme mode for Luna theme handling.
pub fn set_native_theme_mode(enabled: bool) {
    NATIVE_THEME_MODE.store(enabled, Ordering::Release);
}

/// Whether TidaLuna themes are decoupled from QuickJS `<style data-luna-theme>`.
pub fn native_theme_mode() -> bool {
    NATIVE_THEME_MODE.load(Ordering::Acquire)
}

/// Cached applied CSS (base + colourway + `@import`s) and metadata for an
/// installed TidaLuna theme, shared with `NativeTheme` migration and UI import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedThemeCss {
    pub url: String,
    pub identity: String,
    pub css: String,
    pub name: Option<String>,
    pub author: Option<String>,
    pub enabled: bool,
    /// `true` when triggered by an explicit user install/apply action,
    /// `false` when produced by a startup background fetch.
    pub user_initiated: bool,
}

#[derive(Default)]
struct ThemeCssCache {
    entries: Vec<CachedThemeCss>,
    pending_import: Option<CachedThemeCss>,
    user_initiated: HashSet<String>,
    synced: bool,
}

fn theme_css_cache() -> &'static Mutex<ThemeCssCache> {
    static CACHE: OnceLock<Mutex<ThemeCssCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ThemeCssCache::default()))
}

/// Refresh the shared cache of installed TidaLuna theme CSS from `themes`.
pub(crate) fn sync_cached_themes(
    themes: &Map<String, Value>,
    manifest: impl Fn(&str) -> (Option<String>, Option<String>),
) {
    let entries: Vec<CachedThemeCss> = themes
        .iter()
        .filter_map(|(url, t)| {
            let css = applied_css(t)?;
            let (name, author) = t["css"].as_str().map(&manifest).unwrap_or((None, None));
            Some(CachedThemeCss {
                url: url.clone(),
                identity: identity(url),
                css,
                name,
                author,
                enabled: t["enabled"].as_bool().unwrap_or(false),
                user_initiated: false,
            })
        })
        .collect();
    if let Ok(mut cache) = theme_css_cache().lock() {
        cache.entries = entries;
        cache.synced = true;
    }
}

/// Whether `start_extras()` has synced installed themes into the cache at least once.
pub fn cache_synced() -> bool {
    theme_css_cache().lock().is_ok_and(|c| c.synced)
}

/// Record that `url` was explicitly requested by a user install/enable action.
pub(crate) fn mark_user_initiated_theme(url: &str) {
    if let Ok(mut cache) = theme_css_cache().lock() {
        cache.user_initiated.insert(identity(url));
    }
}

/// Consume whether `url` was requested by a user action (vs startup background fetch).
pub(crate) fn take_user_initiated_theme(url: &str) -> bool {
    theme_css_cache()
        .lock()
        .is_ok_and(|mut c| c.user_initiated.remove(&identity(url)))
}

/// Queue a fetched/enabled TidaLuna theme for automatic Smart Import into
/// `NativeTheme` by `App::plugins_tick`.
pub(crate) fn queue_pending_native_import(entry: CachedThemeCss) {
    if let Ok(mut cache) = theme_css_cache().lock() {
        cache.pending_import = Some(entry);
    }
}

/// Take the latest pending TidaLuna CSS theme awaiting Native Theme import.
pub fn take_pending_native_import() -> Option<CachedThemeCss> {
    theme_css_cache()
        .lock()
        .ok()
        .and_then(|mut c| c.pending_import.take())
}

/// Look up the full applied CSS (base + colourway + `@import`s) for an
/// installed TidaLuna theme by exact URL or canonical identity.
pub fn cached_applied_css(url: &str) -> Option<String> {
    let want_id = identity(url);
    let cache = theme_css_cache().lock().ok()?;
    cache
        .entries
        .iter()
        .find(|e| e.url == url || e.identity == want_id)
        .map(|e| e.css.clone())
}

/// Return the first legacy-enabled installed theme that has cached CSS, used
/// for one-time startup migration into `NativeTheme`.
pub fn first_enabled_cached_theme() -> Option<CachedThemeCss> {
    let cache = theme_css_cache().lock().ok()?;
    cache.entries.iter().find(|e| e.enabled).cloned()
}

/// Clear the in-memory theme CSS cache (for tests or full reset).
pub fn clear_cached_themes() {
    if let Ok(mut cache) = theme_css_cache().lock() {
        cache.entries.clear();
        cache.pending_import = None;
        cache.user_initiated.clear();
        cache.synced = false;
    }
}

/// Process-wide test serialization lock for tests that mutate `THEME_CSS_CACHE`.
#[cfg(test)]
pub(crate) fn test_cache_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Branches a GitHub repository's default branch goes by in raw links.
const DEFAULT_REFS: &[&str] = &["HEAD", "main", "master"];

/// A theme URL in the form it is fetched and stored by: GitHub file pages
/// (`github.com/o/r/blob/ref/path`), `refs/heads/` raw links and jsDelivr's
/// `cdn.jsdelivr.net/gh/o/r@ref/path` become
/// `raw.githubusercontent.com/o/r/ref/path`; a `#fragment` is dropped.
/// Anything else is kept as given.
pub fn canonical_url(url: &str) -> String {
    let url = url.trim();
    let url = url.split('#').next().unwrap_or(url);
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path, None),
    };
    let host_l = host.to_ascii_lowercase();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let raw = |owner: &str, repo: &str, reference: &str, file: &[&str]| {
        format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{reference}/{}",
            file.join("/")
        )
    };
    match host_l.as_str() {
        "github.com" | "www.github.com"
            if parts.len() >= 5 && matches!(parts[2], "blob" | "raw") =>
        {
            raw(parts[0], parts[1], parts[3], &parts[4..])
        }
        "raw.githubusercontent.com"
            if parts.len() >= 6 && parts[2] == "refs" && matches!(parts[3], "heads" | "tags") =>
        {
            raw(parts[0], parts[1], parts[4], &parts[5..])
        }
        "cdn.jsdelivr.net" if parts.len() >= 4 && parts[0] == "gh" => {
            let (repo, reference) = parts[2].split_once('@').unwrap_or((parts[2], "HEAD"));
            raw(parts[1], repo, reference, &parts[3..])
        }
        _ => {
            let mut out = format!("{scheme}://{host_l}/{path}");
            if let Some(q) = query {
                out.push('?');
                out.push_str(q);
            }
            out
        }
    }
}

/// What makes two theme URLs the same theme: the canonical URL without
/// its query, the host and a GitHub owner and repository in lower case
/// (GitHub ignores their case), and the default branch however it is
/// named (`HEAD`, `main`, `master`).
pub fn identity(url: &str) -> String {
    let c = canonical_url(url);
    let c = c.split('?').next().unwrap_or(&c);
    let Some(rest) = c
        .strip_prefix("https://")
        .or_else(|| c.strip_prefix("http://"))
    else {
        return c.to_string();
    };
    let mut parts: Vec<String> = rest.split('/').map(str::to_string).collect();
    if parts.first().map(String::as_str) == Some("raw.githubusercontent.com") && parts.len() >= 5 {
        parts[1] = parts[1].to_ascii_lowercase();
        parts[2] = parts[2].to_ascii_lowercase();
        if DEFAULT_REFS.contains(&parts[3].as_str()) {
            parts[3] = "HEAD".into();
        }
    }
    parts.join("/")
}

/// Where a theme is fetched from. Demo builds with
/// `TIDALFAST_DEMO_THEME_MIRROR=<base>/` read `raw.githubusercontent.com`
/// files from that base instead, so off-screen shots of the Themes tab need
/// no network.
pub fn fetch_url(url: &str) -> String {
    #[cfg(feature = "demo")]
    if let Ok(base) = std::env::var("TIDALFAST_DEMO_THEME_MIRROR")
        && let Some(rest) = url.strip_prefix("https://raw.githubusercontent.com/")
    {
        return format!("{base}{rest}");
    }
    url.to_string()
}

/// The installed entry that is the same theme as `url`, if any.
pub fn find_installed<'a>(themes: &'a Map<String, Value>, url: &str) -> Option<&'a String> {
    let id = identity(url);
    themes.keys().find(|k| identity(k) == id)
}

fn on(t: &Value) -> bool {
    t["enabled"].as_bool() == Some(true)
}

/// Each theme once: entries that are the same theme by URL ([`identity`])
/// or by identical CSS collapse into one, the enabled one kept (else the
/// first in the list). Whether anything changed.
pub fn dedupe(themes: &mut Map<String, Value>) -> bool {
    let urls: Vec<String> = themes.keys().cloned().collect();
    let mut drop = Vec::new();
    for (n, a) in urls.iter().enumerate() {
        if drop.contains(a) {
            continue;
        }
        for b in &urls[n + 1..] {
            if drop.contains(b) {
                continue;
            }
            // A colourway is its CSS over its base's.
            let same_css = matches!(
                (applied_css(&themes[a]), applied_css(&themes[b])),
                (Some(x), Some(y)) if x == y
            );
            if identity(a) != identity(b) && !same_css {
                continue;
            }
            // Keep the enabled one; the other goes.
            if on(&themes[b]) && !on(&themes[a]) {
                drop.push(a.clone());
                break;
            }
            drop.push(b.clone());
        }
    }
    for u in &drop {
        themes.remove(u);
    }
    !drop.is_empty()
}

/// One theme applies at a time (themes restyle the same elements and
/// overlap). Settings saved before, with several on, keep the one switched
/// on last (`enabledAt`); themes from before that was recorded carry no
/// time, and then the last one in the list (Luna's map, ordered by URL)
/// stays on. Whether anything changed.
pub fn one_on(themes: &mut Map<String, Value>) -> bool {
    let on: Vec<(String, u64)> = themes
        .iter()
        .filter(|(_, t)| on(t))
        .map(|(u, t)| (u.clone(), t["enabledAt"].as_u64().unwrap_or(0)))
        .collect();
    if on.len() < 2 {
        return false;
    }
    // `max_by_key` keeps the last of equal keys: the last in the list.
    let keep = on
        .iter()
        .max_by_key(|(_, at)| *at)
        .map(|(u, _)| u.clone())
        .unwrap_or_default();
    for (url, _) in on.into_iter().filter(|(u, _)| *u != keep) {
        if let Some(t) = themes.get_mut(&url) {
            t["enabled"] = json!(false);
        }
    }
    true
}

/// Saved themes made whole: each once, one on. Whether anything changed.
pub fn migrate(themes: &mut Map<String, Value>) -> bool {
    let a = dedupe(themes);
    let b = one_on(themes);
    a || b
}

// ------------------------------------------------------------- colourways

/// `css` without its comments.
fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// The custom properties a stylesheet declares (`--name: value`).
pub fn declared_vars(css: &str) -> HashSet<String> {
    let css = without_comments(css);
    let mut out = HashSet::new();
    let mut from = 0;
    while let Some(at) = css[from..].find("--") {
        let start = from + at;
        from = start + 2;
        // `a--b` is part of another word, not a property.
        if css[..start].chars().next_back().is_some_and(is_name_char) {
            continue;
        }
        let name: String = css[start..]
            .chars()
            .take_while(|c| is_name_char(*c))
            .collect();
        let after = css[start + name.len()..].trim_start();
        if name.len() > 2 && after.starts_with(':') {
            out.insert(name);
        }
    }
    out
}

/// The custom properties a stylesheet reads through `var(--name)`.
pub fn used_vars(css: &str) -> HashSet<String> {
    let css = without_comments(css);
    let mut out = HashSet::new();
    let mut from = 0;
    while let Some(at) = css[from..].find("var(") {
        let start = from + at + 4;
        from = start;
        let name: String = css[start..]
            .trim_start()
            .chars()
            .take_while(|c| is_name_char(*c))
            .collect();
        if name.starts_with("--") && name.len() > 2 {
            out.insert(name);
        }
    }
    out
}

const COLOURWAY_MAX: usize = 64 * 1024;
const COLOURWAY_MIN_VARS: usize = 8;

/// A stylesheet that could be a colourway: small, and setting a good many
/// custom properties (colours for a base theme to read).
pub fn looks_like_colourway(css: &str) -> bool {
    css.len() <= COLOURWAY_MAX && declared_vars(css).len() >= COLOURWAY_MIN_VARS
}

/// Whether `colourway` is a colourway of `base`: it is small next to the
/// base, most of the custom properties it sets are read by the base, and the
/// base does not set them itself (it takes them from outside). Cotton
/// Candy's base theme reads `--cover-Vib1` and the like without declaring
/// them, and each colourway file declares them; no other theme in the
/// catalogue meets this, and neither does a theme that sets its own colours.
pub fn is_colourway_of(colourway: &str, base: &str) -> bool {
    if !looks_like_colourway(colourway) || colourway.len().saturating_mul(3) > base.len() {
        return false;
    }
    let set = declared_vars(colourway);
    let read = used_vars(base);
    let own = declared_vars(base);
    let used = set.iter().filter(|v| read.contains(*v)).count();
    let declared = set.iter().filter(|v| own.contains(*v)).count();
    used * 10 >= set.len() * 6 && declared * 4 <= set.len()
}

/// A colourway applied over its base: one stylesheet, the base first.
pub fn with_base(base: &str, colourway: &str) -> String {
    format!("{base}\n{colourway}")
}

/// What a saved theme applies: its CSS, under its base's when it is a
/// colourway (`baseCss`).
pub fn applied_css(theme: &Value) -> Option<String> {
    let css = theme["css"].as_str()?;
    Some(match theme["baseCss"].as_str() {
        Some(base) => with_base(base, css),
        None => css.to_string(),
    })
}

/// The installed theme (other than `url`) that `css` is a colourway of:
/// its address and CSS.
pub fn installed_base(
    themes: &Map<String, Value>,
    url: &str,
    css: &str,
) -> Option<(String, String)> {
    if !looks_like_colourway(css) {
        return None;
    }
    themes
        .iter()
        .filter(|(u, _)| identity(u) != identity(url))
        // A colourway carrying a base is not a base itself.
        .filter(|(_, t)| t["baseCss"].is_null())
        .find_map(|(u, t)| {
            let base = t["css"].as_str()?;
            is_colourway_of(css, base).then(|| (u.clone(), base.to_string()))
        })
}

/// The names a file uses for this system (`base-windows.css`, `-win`).
pub fn this_os() -> &'static [&'static str] {
    if cfg!(windows) {
        &["windows", "win"]
    } else if cfg!(target_os = "macos") {
        &["macos", "mac", "darwin"]
    } else {
        &["linux"]
    }
}

const SYSTEMS: &[&str] = &["windows", "win", "linux", "macos", "mac", "darwin"];

/// The words of a file's name (`adaptive/base/windows-adaptive.css` is
/// `windows`, `adaptive`).
fn file_words(p: &str) -> Vec<String> {
    let file = p.rsplit('/').next().unwrap_or(p).to_ascii_lowercase();
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s);
    stem.split(['-', '_', '.', ' '])
        .map(str::to_string)
        .collect()
}

/// Of a base theme's builds, the one for this system (`os`, as
/// [`this_os`]): the first whose name names it, else the first naming no
/// system, else the first (Cotton Candy Nights has no macOS build, and its
/// Windows one is used there).
pub fn pick_build<'a>(paths: &[&'a str], os: &[&str]) -> Option<&'a str> {
    let names = |p: &str, list: &[&str]| file_words(p).iter().any(|w| list.contains(&w.as_str()));
    paths
        .iter()
        .find(|p| names(p, os))
        .or_else(|| paths.iter().find(|p| !names(p, SYSTEMS)))
        .or_else(|| paths.first())
        .copied()
}

/// Paths in a repository that are base files for this machine, nearest the
/// colourway's folder first: CSS files with "base" in the name, those naming
/// another system left out (`base-windows.css` is for Windows only). `os`
/// is this system's names (`["windows", "win"]`).
pub fn base_candidates(paths: &[String], colourway_path: &str, os: &[&str]) -> Vec<String> {
    let words = file_words;
    let mut found: Vec<(usize, &String)> = paths
        .iter()
        .filter(|p| p.to_ascii_lowercase().ends_with(".css") && p.as_str() != colourway_path)
        .filter(|p| words(p).iter().any(|w| w == "base"))
        .filter(|p| {
            let w = words(p);
            let mut named = SYSTEMS
                .iter()
                .filter(|s| w.iter().any(|x| x == *s))
                .peekable();
            named.peek().is_none() || named.any(|s| os.contains(s))
        })
        .map(|p| {
            // Folders in common with the colourway.
            let shared = p
                .split('/')
                .zip(colourway_path.split('/'))
                .take_while(|(a, b)| a == b)
                .count();
            (shared, p)
        })
        .collect();
    found.sort_by_key(|(shared, p)| {
        (
            std::cmp::Reverse(*shared),
            p.matches('/').count(),
            (*p).clone(),
        )
    });
    found.into_iter().map(|(_, p)| p.clone()).collect()
}

/// Custom properties `css` reads via `var(...)` without declaring,
/// excluding TIDAL's own design-system prefixes (`--wave-`, `--market-`,
/// `--os-`, `--frosted-`, `--glass-`).
pub fn missing_vars(css: &str) -> HashSet<String> {
    let own = declared_vars(css);
    used_vars(css)
        .into_iter()
        .filter(|v| {
            !own.contains(v)
                && !v.starts_with("--wave-")
                && !v.starts_with("--market-")
                && !v.starts_with("--os-")
                && !v.starts_with("--frosted-")
                && !v.starts_with("--glass-")
        })
        .collect()
}

const COMPANION_WORDS: &[&str] = &[
    "settings",
    "defaults",
    "default",
    "config",
    "vars",
    "variables",
    "tokens",
];

/// Paths in a repository that look like companion token/settings stylesheets
/// for `theme_path` (e.g. `tui-settings.css`, `defaults.css`, `tokens.css`),
/// nearest the theme's folder first and filtered to this machine's OS.
pub fn companion_candidates(paths: &[String], theme_path: &str, os: &[&str]) -> Vec<String> {
    let words = file_words;
    let mut found: Vec<(usize, &String)> = paths
        .iter()
        .filter(|p| p.to_ascii_lowercase().ends_with(".css") && p.as_str() != theme_path)
        .filter(|p| {
            words(p)
                .iter()
                .any(|w| COMPANION_WORDS.contains(&w.as_str()))
        })
        .filter(|p| {
            let w = words(p);
            let mut named = SYSTEMS
                .iter()
                .filter(|s| w.iter().any(|x| x == *s))
                .peekable();
            named.peek().is_none() || named.any(|s| os.contains(s))
        })
        .map(|p| {
            let shared = p
                .split('/')
                .zip(theme_path.split('/'))
                .take_while(|(a, b)| a == b)
                .count();
            (shared, p)
        })
        .collect();
    found.sort_by_key(|(shared, p)| {
        (
            std::cmp::Reverse(*shared),
            p.matches('/').count(),
            (*p).clone(),
        )
    });
    found.into_iter().map(|(_, p)| p.clone()).collect()
}

/// Companion defaults stylesheet for a standalone theme at `url` that reads
/// many custom properties without declaring them (`missing_vars >= 8`):
/// locates a small companion settings/defaults file in the same GitHub
/// repository whose declared variables satisfy `is_colourway_of(companion, css)`.
pub fn discover_companion(
    url: &str,
    css: &str,
    os: &[&str],
    list: &mut dyn FnMut(&str) -> Option<Vec<String>>,
    get: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<(String, String)> {
    if looks_like_colourway(css) || missing_vars(css).len() < COLOURWAY_MIN_VARS {
        return None;
    }
    let canon = canonical_url(url);
    let rest = canon.strip_prefix("https://raw.githubusercontent.com/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 4 {
        return None;
    }
    let (owner, repo, reference) = (parts[0], parts[1], parts[2]);
    let path = parts[3..].join("/").replace("%20", " ");
    let paths = list(&format!("{owner}/{repo}@{reference}"))?;
    for candidate in companion_candidates(&paths, &path, os).into_iter().take(4) {
        let candidate_url = format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{reference}/{}",
            candidate.replace(' ', "%20")
        );
        if let Some(companion) = get(&candidate_url)
            && is_colourway_of(&companion, css)
        {
            return Some((candidate_url, companion));
        }
    }
    None
}

/// The base of a colourway at `url`, found in its repository: the repository's
/// file list (`list`) gives the candidates, each fetched (`get`) and kept only
/// if the colourway really is one of it. Its address and CSS. GitHub raw
/// links only.
pub fn discover_base(
    url: &str,
    css: &str,
    os: &[&str],
    list: &mut dyn FnMut(&str) -> Option<Vec<String>>,
    get: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<(String, String)> {
    if !looks_like_colourway(css) {
        return None;
    }
    let canon = canonical_url(url);
    let rest = canon.strip_prefix("https://raw.githubusercontent.com/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 4 {
        return None;
    }
    let (owner, repo, reference) = (parts[0], parts[1], parts[2]);
    let path = parts[3..].join("/").replace("%20", " ");
    let paths = list(&format!("{owner}/{repo}@{reference}"))?;
    for candidate in base_candidates(&paths, &path, os).into_iter().take(4) {
        let candidate_url = format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{reference}/{}",
            candidate.replace(' ', "%20")
        );
        if let Some(base) = get(&candidate_url)
            && is_colourway_of(css, &base)
        {
            return Some((candidate_url, base));
        }
    }
    None
}

/// A name and author for a theme from its URL, when its CSS names neither:
/// the file's name (or the repository's, for `theme.css`, `style.css` and
/// the like) in words, and the repository's owner.
/// `.../Acercandr0/Lunallena/HEAD/Lunallena.css` is "Lunallena" by
/// Acercandr0; `.../pernydev/tidal-catppuccin/HEAD/frappe.css` is
/// "Catppuccin Frappe" by pernydev.
pub fn name_from_url(url: &str) -> (String, Option<String>) {
    let c = canonical_url(url);
    let c = c.split('?').next().unwrap_or(&c).to_string();
    let parts: Vec<&str> = c.split('/').filter(|p| !p.is_empty()).collect();
    let file = parts.last().copied().unwrap_or("");
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(s, _)| s)
        .to_ascii_lowercase();
    let github = parts.get(1) == Some(&"raw.githubusercontent.com") && parts.len() >= 6;
    let (owner, repo) = if github {
        (
            Some(parts[2].to_string()),
            Some(parts[3].to_ascii_lowercase()),
        )
    } else {
        (None, None)
    };
    let noise = [
        "tidal", "luna", "tidaluna", "theme", "themes", "win", "windows", "css", "dist", "hifi",
    ];
    let words = |s: &str| -> Vec<String> {
        s.split(['-', '_', '.', ' '])
            .filter(|w| !w.is_empty() && !noise.contains(w))
            .map(str::to_string)
            .collect()
    };
    let generic = [
        "theme",
        "style",
        "styles",
        "index",
        "main",
        "userstyle",
        "custom",
    ];
    let mut name = if generic.contains(&stem.as_str()) || words(&stem).is_empty() {
        match repo.as_deref().map(words) {
            Some(w) if !w.is_empty() => w,
            _ => owner.iter().cloned().collect(),
        }
    } else {
        let mut w = words(&stem);
        // A flavour named alone (`frappe.css`) takes its repository's name.
        if let Some(repo) = &repo {
            let r = words(repo);
            if w.len() == 1 && !r.is_empty() && !r.iter().any(|x| w[0].contains(x.as_str())) {
                let mut both = r;
                both.extend(w);
                w = both;
            }
        }
        w
    };
    if name.is_empty() {
        name = vec![file.to_string()];
    }
    let title = name
        .iter()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    (title, owner)
}

const MAX_IMPORT_DEPTH: usize = 3;
const MAX_IMPORT_COUNT: usize = 12;
const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;

/// Resolves leading CSS `@import` rules (`@import "path.css";`,
/// `@import url("https://...");`, `@import url(...) screen and (...);`)
/// recursively up to `MAX_IMPORT_DEPTH` levels, enforcing HTTPS/loopback
/// security rules (an HTTPS stylesheet may never import loopback/private URLs),
/// preventing cycles, and capping total expanded size.
pub fn expand_imports(
    base_url: &str,
    css: &str,
    fetch: &mut impl FnMut(&str) -> Option<String>,
) -> String {
    if !css.contains("@import") && !css.contains("@IMPORT") {
        return css.to_string();
    }
    let mut visited = HashSet::new();
    visited.insert(identity(base_url));
    let mut remaining_imports = MAX_IMPORT_COUNT;
    let mut remaining_bytes = MAX_IMPORT_BYTES.saturating_sub(css.len());
    expand_imports_rec(
        base_url,
        css,
        0,
        &mut visited,
        &mut remaining_imports,
        &mut remaining_bytes,
        fetch,
    )
}

fn import_url_allowed(parent_url: &str, target_url: &str) -> bool {
    let Ok(target) = url::Url::parse(target_url) else {
        return false;
    };
    if !target.username().is_empty() || target.password().is_some() {
        return false;
    }
    let Some(host) = target.host_str() else {
        return false;
    };
    let is_loopback = |u: &str| {
        url::Url::parse(u).is_ok_and(|p| {
            matches!(p.scheme(), "http" | "https")
                && matches!(
                    p.host_str().map(str::to_ascii_lowercase).as_deref(),
                    Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
                )
        })
    };
    let target_loopback = is_loopback(target_url);
    let parent_loopback = is_loopback(parent_url);
    if target.scheme() == "https" {
        if target_loopback && !parent_loopback {
            return false;
        }
        // Reject private/link-local literal IPs when parent is remote HTTPS.
        if !parent_loopback
            && let Ok(ip) = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>()
        {
            let non_public = match ip {
                std::net::IpAddr::V4(v4) => {
                    v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
                }
                std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
            };
            if non_public {
                return false;
            }
        }
        return !host.is_empty();
    }
    target.scheme() == "http" && target_loopback && parent_loopback
}

fn parse_import_statement(stmt: &str) -> Option<(String, Option<String>)> {
    let rest = stmt.trim();
    if !rest
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"@import"))
    {
        return None;
    }
    let after = rest[7..].trim_start();
    let (raw_url, tail) = if let Some(q) = after.chars().next().filter(|&c| c == '"' || c == '\'') {
        let body = &after[1..];
        let end = body.find(q)?;
        (&body[..end], &body[end + 1..])
    } else if after
        .as_bytes()
        .get(..4)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"url("))
    {
        let inner_start = &after[4..];
        let close = inner_start.find(')')?;
        let raw = inner_start[..close].trim();
        let unquoted = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(raw);
        (unquoted.trim(), &inner_start[close + 1..])
    } else {
        return None;
    };
    if raw_url.is_empty() {
        return None;
    }
    let media = tail.trim();
    let media = (!media.is_empty()).then(|| media.to_string());
    Some((raw_url.to_string(), media))
}

fn expand_imports_rec(
    base_url: &str,
    css: &str,
    depth: usize,
    visited: &mut HashSet<String>,
    remaining_imports: &mut usize,
    remaining_bytes: &mut usize,
    fetch: &mut impl FnMut(&str) -> Option<String>,
) -> String {
    if depth >= MAX_IMPORT_DEPTH || *remaining_imports == 0 {
        return css.to_string();
    }
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(css.len());
    let mut changed = false;

    while i < len {
        // Preserve whitespace and comments between leading rules.
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push_str(&css[start..i]);
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            out.push_str(&css[start..i]);
            continue;
        }
        // Only leading `@charset`, `@layer` statement, and `@import` statements
        // are valid before the first normal rule block.
        if bytes[i] == b'@' {
            let rest = &css[i..];
            let is_charset = rest
                .as_bytes()
                .get(..8)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"@charset"));
            let is_import = rest
                .as_bytes()
                .get(..7)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"@import"));
            if is_charset || is_import {
                let start = i;
                let mut quote: Option<u8> = None;
                while i < len {
                    let b = bytes[i];
                    if let Some(q) = quote {
                        if b == b'\\' && i + 1 < len {
                            i += 2;
                            continue;
                        }
                        if b == q {
                            quote = None;
                        }
                    } else if b == b'"' || b == b'\'' {
                        quote = Some(b);
                    } else if b == b';' {
                        i += 1;
                        break;
                    } else if b == b'{' {
                        break;
                    }
                    i += 1;
                }
                let stmt = css[start..i].trim_end_matches(';');
                if is_charset {
                    out.push_str(&css[start..i]);
                    continue;
                }
                if let Some((raw_target, media)) = parse_import_statement(stmt) {
                    let resolved = url::Url::parse(base_url)
                        .ok()
                        .and_then(|base| base.join(&raw_target).ok())
                        .map(|u| canonical_url(u.as_str()));
                    if let Some(target_url) = resolved
                        && *remaining_imports > 0
                        && import_url_allowed(base_url, &target_url)
                        && visited.insert(identity(&target_url))
                    {
                        *remaining_imports -= 1;
                        if let Some(imported) = fetch(&target_url)
                            && imported.len() <= *remaining_bytes
                        {
                            *remaining_bytes -= imported.len();
                            let expanded = expand_imports_rec(
                                &target_url,
                                &imported,
                                depth + 1,
                                visited,
                                remaining_imports,
                                remaining_bytes,
                                fetch,
                            );
                            if let Some(m) = media {
                                out.push_str("@media ");
                                out.push_str(&m);
                                out.push_str(" {\n");
                                out.push_str(&expanded);
                                out.push_str("\n}\n");
                            } else {
                                out.push_str(&expanded);
                                out.push('\n');
                            }
                            changed = true;
                            continue;
                        }
                    }
                }
                out.push_str(&css[start..i]);
                continue;
            }
        }
        // First non-@import/@charset rule reached: append the remainder untouched.
        out.push_str(&css[i..]);
        break;
    }

    if changed { out } else { css.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_theme_by_any_link_is_one_theme() {
        let raw = "https://raw.githubusercontent.com/pernydev/tidal-catppuccin/HEAD/frappe.css";
        for other in [
            "https://raw.githubusercontent.com/pernydev/tidal-catppuccin/main/frappe.css",
            "https://raw.githubusercontent.com/PernyDev/Tidal-Catppuccin/refs/heads/master/frappe.css",
            "https://github.com/pernydev/tidal-catppuccin/blob/main/frappe.css",
            "https://cdn.jsdelivr.net/gh/pernydev/tidal-catppuccin@main/frappe.css",
            "https://cdn.jsdelivr.net/gh/pernydev/tidal-catppuccin/frappe.css",
            " https://raw.githubusercontent.com/pernydev/tidal-catppuccin/HEAD/frappe.css?v=2#top",
        ] {
            assert_eq!(identity(other), identity(raw), "{other}");
        }
        // A different file, branch or repository is another theme.
        for other in [
            "https://raw.githubusercontent.com/pernydev/tidal-catppuccin/HEAD/mocha.css",
            "https://raw.githubusercontent.com/pernydev/tidal-catppuccin/dev/frappe.css",
            "https://raw.githubusercontent.com/DavidHiFi/MochaTidal/HEAD/MochaTidal.css",
        ] {
            assert_ne!(identity(other), identity(raw), "{other}");
        }
        assert_eq!(
            canonical_url("https://github.com/Acercandr0/Lunallena/blob/main/Lunallena.css"),
            "https://raw.githubusercontent.com/Acercandr0/Lunallena/main/Lunallena.css"
        );
        assert_eq!(
            canonical_url("https://Example.com/a.css?x=1"),
            "https://example.com/a.css?x=1"
        );
    }

    #[test]
    fn duplicates_collapse_keeping_the_enabled_one_and_one_theme_stays_on() {
        let mut m = Map::new();
        let a = "https://raw.githubusercontent.com/o/r/HEAD/a.css";
        let a2 = "https://raw.githubusercontent.com/o/r/main/a.css";
        let b = "https://example.com/b.css";
        let b_copy = "https://mirror.example/b.css";
        let c = "https://example.com/c.css";
        m.insert(a.into(), json!({ "enabled": false, "css": "x" }));
        m.insert(a2.into(), json!({ "enabled": true, "css": "x2" }));
        m.insert(
            b.into(),
            json!({ "enabled": true, "css": "same", "enabledAt": 5 }),
        );
        m.insert(b_copy.into(), json!({ "enabled": false, "css": "same" }));
        m.insert(c.into(), json!({ "enabled": true, "enabledAt": 9 }));
        assert!(migrate(&mut m));
        let keys: Vec<&str> = m.keys().map(String::as_str).collect();
        assert_eq!(keys, vec![b, c, a2]);
        // c was switched on last.
        let on: Vec<&str> = m
            .iter()
            .filter(|(_, t)| t["enabled"] == json!(true))
            .map(|(u, _)| u.as_str())
            .collect();
        assert_eq!(on, vec![c]);
        assert!(!migrate(&mut m), "settled");
    }

    #[test]
    fn several_on_without_times_keep_the_last_in_the_list() {
        let mut m = Map::new();
        for u in ["https://e/a.css", "https://e/b.css", "https://e/c.css"] {
            m.insert(u.into(), json!({ "enabled": true }));
        }
        assert!(one_on(&mut m));
        assert_eq!(m["https://e/c.css"]["enabled"], json!(true));
        assert_eq!(m["https://e/a.css"]["enabled"], json!(false));
        assert_eq!(m["https://e/b.css"]["enabled"], json!(false));
    }

    #[test]
    fn unnamed_themes_get_a_tidy_name_and_their_owner() {
        let n = |u: &str| name_from_url(u);
        assert_eq!(
            n("https://raw.githubusercontent.com/Acercandr0/Lunallena/HEAD/Lunallena.css"),
            ("Lunallena".into(), Some("Acercandr0".into()))
        );
        assert_eq!(
            n("https://raw.githubusercontent.com/pernydev/tidal-catppuccin/HEAD/frappe.css").0,
            "Catppuccin Frappe"
        );
        // `theme.css` in a repository named only "Tidaluna-Theme": the owner.
        assert_eq!(
            n("https://raw.githubusercontent.com/Snusehunden/Tidaluna-Theme/HEAD/dist/theme.css").0,
            "Snusehunden"
        );
        assert_eq!(
            n("https://raw.githubusercontent.com/aya-zzz-zzz/cottoncandy/HEAD/cottoncandynights_win.css").0,
            "Cottoncandynights"
        );
        assert_eq!(
            n("https://example.com/themes/rose-pine.css"),
            ("Rose Pine".into(), None)
        );
    }

    /// A base reading ten colours it does not set, padded with rules (or
    /// setting them itself); a colourway setting them.
    fn base_css(declares: bool) -> String {
        let mut css = String::new();
        if declares {
            css.push_str(":root {");
            for n in 0..10 {
                css.push_str(&format!(" --c{n}: #{n}{n}{n};"));
            }
            css.push_str(" }\n");
        }
        for n in 0..400 {
            css.push_str(&format!(
                ".row{n} {{ color: var(--c{}); background: var(--c{}, red); margin: {n}px }}\n",
                n % 10,
                (n + 3) % 10
            ));
        }
        css
    }

    fn colourway_css() -> String {
        let mut css = String::from("/* a colourway --x: y */\n:root {");
        for n in 0..10 {
            css.push_str(&format!(" --c{n}: rgb({n}, 10, 20);"));
        }
        css.push_str(" }\n.extra { color: var(--c1) }");
        css
    }

    #[test]
    fn a_colourway_is_a_small_stylesheet_setting_what_a_larger_base_reads() {
        let colourway = colourway_css();
        let base = base_css(false);
        assert!(is_colourway_of(&colourway, &base));
        // A base that sets the colours itself takes nothing from outside.
        assert!(!is_colourway_of(&colourway, &base_css(true)));
        // Two stylesheets of one size: neither is the other's colourway.
        assert!(!is_colourway_of(&base, &colourway));
        assert!(!is_colourway_of(&base, &base));
        // Few variables, or ones the base never reads.
        assert!(!is_colourway_of(":root { --c1: red; --c2: blue }", &base));
        let other = colourway.replace("--c", "--d");
        assert!(!is_colourway_of(&other, &base));
        // The base alone is not a colourway of anything.
        assert!(!looks_like_colourway(&base));
        assert_eq!(declared_vars(&colourway).len(), 10, "comments are skipped");
        assert_eq!(used_vars(&base).len(), 10);
        assert_eq!(
            with_base("a{}", "b{}"),
            "a{}\nb{}",
            "the base comes first so the colourway wins"
        );
    }

    #[test]
    fn an_installed_base_is_found_for_a_colourway_and_not_for_other_themes() {
        let mut m = Map::new();
        let base_url = "https://raw.githubusercontent.com/o/r/HEAD/base.css";
        m.insert(
            base_url.into(),
            json!({ "enabled": false, "css": base_css(false) }),
        );
        m.insert(
            "https://e/self-contained.css".into(),
            json!({ "enabled": false, "css": base_css(true) }),
        );
        let cw = colourway_css();
        let url = "https://raw.githubusercontent.com/o/r/HEAD/colourways/pink.css";
        let (found, css) = installed_base(&m, url, &cw).unwrap();
        assert_eq!(found, base_url);
        assert_eq!(css, base_css(false));
        // A theme with its own colours is no colourway.
        assert!(installed_base(&m, url, &base_css(true)).is_none());
        // A colourway carrying a base is not a base for the next one.
        m.insert(
            "https://e/other-cw.css".into(),
            json!({ "enabled": false, "css": cw, "baseCss": "x" }),
        );
        let (found, _) = installed_base(&m, "https://e/new.css", &cw).unwrap();
        assert_eq!(found, base_url);
        let saved = json!({ "css": "b{}", "baseCss": "a{}" });
        assert_eq!(applied_css(&saved).as_deref(), Some("a{}\nb{}"));
        assert_eq!(
            applied_css(&json!({ "css": "b{}" })).as_deref(),
            Some("b{}")
        );
        assert_eq!(applied_css(&json!({})), None);
    }

    #[test]
    fn a_repositorys_base_files_for_this_system_come_nearest_first() {
        let paths: Vec<String> = [
            "README.md",
            "base-linux.css",
            "base-macos.css",
            "base-windows.css",
            "adaptive/base/linux-adaptive.css",
            "adaptive/base/base-windows.css",
            "adaptive/colorways/pink-adaptive.css",
            "cottoncandy.css",
            "pride collection/snowcone.css",
        ]
        .map(String::from)
        .to_vec();
        let win = ["windows", "win"];
        assert_eq!(
            base_candidates(&paths, "cottoncandy.css", &win),
            vec!["base-windows.css", "adaptive/base/base-windows.css"],
            "the root's own base first, then the others"
        );
        assert_eq!(
            base_candidates(&paths, "pride collection/snowcone.css", &["linux"]),
            vec!["base-linux.css"]
        );
        // A colourway in a folder prefers the base files beside it.
        assert_eq!(
            base_candidates(&paths, "adaptive/colorways/pink.css", &win)[0],
            "adaptive/base/base-windows.css"
        );
    }

    #[test]
    fn a_base_theme_build_is_picked_for_this_system() {
        let cc = ["base-windows.css", "base-linux.css", "base-macos.css"];
        let win: &[&str] = &["windows", "win"];
        let mac: &[&str] = &["macos", "mac", "darwin"];
        assert_eq!(pick_build(&cc, win), Some("base-windows.css"));
        assert_eq!(pick_build(&cc, &["linux"]), Some("base-linux.css"));
        assert_eq!(pick_build(&cc, mac), Some("base-macos.css"));
        // No macOS build: the first.
        let nights = ["base-windows.css", "base-linux.css"];
        assert_eq!(pick_build(&nights, mac), Some("base-windows.css"));
        // The system's word anywhere in the file's name, not its folders.
        let adaptive = [
            "adaptive/base/windows-adaptive.css",
            "adaptive/base/linux-adaptive.css",
        ];
        assert_eq!(
            pick_build(&adaptive, &["linux"]),
            Some("adaptive/base/linux-adaptive.css")
        );
        // A build for every system is taken when this one has none.
        let mixed = ["base-linux.css", "base.css"];
        assert_eq!(pick_build(&mixed, win), Some("base.css"));
        assert_eq!(pick_build(&[], win), None);
        assert!(!this_os().is_empty());
    }

    #[test]
    fn a_colourway_over_another_base_is_another_theme() {
        let mut m = Map::new();
        m.insert(
            "https://e/light/calavera.css".into(),
            json!({ "enabled": false, "css": "c", "baseCss": "light" }),
        );
        m.insert(
            "https://e/nights/calavera.css".into(),
            json!({ "enabled": true, "css": "c", "baseCss": "dark" }),
        );
        assert!(!dedupe(&mut m), "same colours, other bases");
        m.insert(
            "https://mirror/nights/calavera.css".into(),
            json!({ "enabled": false, "css": "c", "baseCss": "dark" }),
        );
        assert!(dedupe(&mut m));
        assert_eq!(m.len(), 2);
        assert!(
            m.contains_key("https://e/nights/calavera.css"),
            "the one on stays"
        );
    }

    #[test]
    fn a_colourways_base_is_found_in_its_repository_and_checked() {
        let colourway = colourway_css();
        let paths = vec![
            "base-linux.css".to_string(),
            "base-windows.css".to_string(),
            "colourways/pink.css".to_string(),
        ];
        let mut asked = Vec::new();
        let url = "https://raw.githubusercontent.com/o/r/main/colourways/pink.css";
        let found = discover_base(
            url,
            &colourway,
            &["windows", "win"],
            &mut |repo| {
                asked.push(repo.to_string());
                Some(paths.clone())
            },
            &mut |u| {
                assert_eq!(
                    u,
                    "https://raw.githubusercontent.com/o/r/main/base-windows.css"
                );
                Some(base_css(false))
            },
        );
        assert_eq!(
            found,
            Some((
                "https://raw.githubusercontent.com/o/r/main/base-windows.css".into(),
                base_css(false)
            ))
        );
        assert_eq!(asked, vec!["o/r@main"]);
        // The candidate must really be this colourway's base.
        let wrong = discover_base(
            url,
            &colourway,
            &["windows"],
            &mut |_| Some(paths.clone()),
            &mut |_| Some(base_css(true)),
        );
        assert_eq!(wrong, None);
        // Not a colourway, or not on GitHub: nothing is asked.
        let none = |u: &str, css: &str| {
            discover_base(
                u,
                css,
                &["windows"],
                &mut |_| panic!("no listing"),
                &mut |_| panic!("no fetch"),
            )
        };
        assert_eq!(none(url, &base_css(false)), None);
        assert_eq!(none("https://example.com/pink.css", &colourway), None);
    }

    #[test]
    fn expand_imports_resolves_relative_media_cycles_and_blocks_ssrf() {
        let base = "https://raw.githubusercontent.com/o/r/main/theme.css";
        let root_css = r#"
/* header comment */
@import "tokens.css";
@import url("https://raw.githubusercontent.com/o/r/main/dark.css") (prefers-color-scheme: dark);
@import url("http://127.0.0.1:9999/local.css");
@import url("https://192.168.1.5/lan.css");
@import url("file:///etc/passwd");
body { color: var(--fg); }
"#;
        let mut fetched = Vec::new();
        let expanded = expand_imports(base, root_css, &mut |u| {
            fetched.push(u.to_string());
            match u {
                "https://raw.githubusercontent.com/o/r/main/tokens.css" => {
                    // Includes a cycle back to root and a nested relative import.
                    Some("@import \"theme.css\";\n@import \"sub/accent.css\";\n:root { --fg: #fff; }".into())
                }
                "https://raw.githubusercontent.com/o/r/main/sub/accent.css" => {
                    Some(":root { --accent: #3d6fd9; }".into())
                }
                "https://raw.githubusercontent.com/o/r/main/dark.css" => {
                    Some(":root { --bg: #0e0e0f; }".into())
                }
                other => panic!("unexpected import fetch: {other}"),
            }
        });
        assert_eq!(
            fetched,
            vec![
                "https://raw.githubusercontent.com/o/r/main/tokens.css",
                "https://raw.githubusercontent.com/o/r/main/sub/accent.css",
                "https://raw.githubusercontent.com/o/r/main/dark.css",
            ]
        );
        assert!(expanded.contains("--accent: #3d6fd9;"), "{expanded}");
        assert!(expanded.contains("--fg: #fff;"), "{expanded}");
        assert!(
            expanded.contains("@media (prefers-color-scheme: dark) {\n:root { --bg: #0e0e0f; }\n}"),
            "{expanded}"
        );
        assert!(
            expanded.contains("body { color: var(--fg); }"),
            "{expanded}"
        );
    }

    #[test]
    fn expand_imports_handles_multibyte_utf8_at_rules_without_panicking() {
        let base = "https://raw.githubusercontent.com/o/r/main/theme.css";
        let layer_css = "@layer é {}\n@import \"tokens.css\";";
        assert_eq!(expand_imports(base, layer_css, &mut |_| None), layer_css);

        let cjk_import = "@import 日本;\nbody { color: red; }";
        assert_eq!(expand_imports(base, cjk_import, &mut |_| None), cjk_import);

        assert_eq!(parse_import_statement("@imporé"), None);
        assert_eq!(parse_import_statement("@import 日本"), None);
    }

    #[test]
    fn cached_applied_css_matches_identity_and_tracks_pending_import() {
        let _guard = test_cache_lock();
        clear_cached_themes();
        assert!(!cache_synced());
        let mut themes = Map::new();
        themes.insert(
            "https://raw.githubusercontent.com/o/r/main/theme.css".into(),
            json!({
                "enabled": true,
                "css": "/* {\"name\": \"Ocean\"} */\n:root { --wave-color-solid-accent-fill: #00ccff; }",
                "baseCss": ":root { --base: 1; }",
            }),
        );
        sync_cached_themes(&themes, |_| (Some("Ocean".into()), Some("Dev".into())));
        assert!(cache_synced());

        let via_jsdelivr = cached_applied_css("https://cdn.jsdelivr.net/gh/o/r@HEAD/theme.css")
            .expect("identity match across mirrors");
        assert!(via_jsdelivr.contains("--base: 1;"), "{via_jsdelivr}");
        assert!(via_jsdelivr.contains("#00ccff"), "{via_jsdelivr}");

        let enabled = first_enabled_cached_theme().expect("enabled cached theme");
        assert_eq!(enabled.name.as_deref(), Some("Ocean"));
        assert_eq!(enabled.author.as_deref(), Some("Dev"));
        assert!(enabled.enabled);
        assert!(!enabled.user_initiated);

        assert!(!take_user_initiated_theme(
            "https://raw.githubusercontent.com/o/r/main/theme.css"
        ));
        mark_user_initiated_theme("https://github.com/o/r/blob/HEAD/theme.css");
        assert!(take_user_initiated_theme(
            "https://cdn.jsdelivr.net/gh/o/r@main/theme.css"
        ));
        assert!(!take_user_initiated_theme(
            "https://raw.githubusercontent.com/o/r/main/theme.css"
        ));

        queue_pending_native_import(enabled.clone());
        assert_eq!(take_pending_native_import(), Some(enabled));
        assert_eq!(take_pending_native_import(), None);
        clear_cached_themes();
        assert!(!cache_synced());
    }
}
