//! What is fetched a second time: a store's list, and a theme's CSS.

use super::parity_tests::files_with;
use super::themes::{CachedThemeCss, take_failed_themes, take_pending_native_import};
use super::*;

/// The theme the runtime hands the app to convert, within `secs`.
fn next_import(secs: u64) -> Option<CachedThemeCss> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(theme) = take_pending_native_import() {
            return Some(theme);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Why the theme of `url` could not be loaded, once the runtime tells it.
fn next_failure(url: &str, secs: u64) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        // Other runtimes of the tests may tell of theirs.
        let told = take_failed_themes().into_iter().find(|(u, _)| u == url);
        if told.is_some() || Instant::now() > end {
            return told.map(|(_, error)| error);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn store_named<'a>(s: &'a LunaSnapshot, url: &str) -> &'a StoreInfo {
    s.stores.iter().find(|s| s.url == url).expect("the store")
}

/// One reload without a network took every plugin and the name off a store
/// that had listed them.
#[test]
fn a_store_that_cannot_be_reloaded_keeps_its_list() {
    let files = files_with(&[(
        "/store.json",
        json!({ "name": "Mine", "author": "Me", "plugins": ["A.mjs", "B.mjs"] }).to_string(),
    )]);
    let base = serve(files.clone());
    let dir = temp_dir("store-reload");
    let luna = Luna::start(config(&dir), Arc::new(MockHost::default())).unwrap();
    luna.add_store(&base);
    let s = wait_until(&luna, 20, |s| {
        s.stores.iter().any(|s| s.plugins.len() == 2 && !s.loading)
    });
    assert_eq!(store_named(&s, &base).name.as_deref(), Some("Mine"));

    let was = files.lock().unwrap().remove("/store.json").unwrap();
    luna.add_store(&base);
    let s = wait_until(&luna, 20, |s| s.stores.iter().any(|s| s.error.is_some()));
    let store = store_named(&s, &base);
    assert!(!store.loading);
    assert_eq!(store.plugins.len(), 2, "the list is gone");
    assert_eq!(store.name.as_deref(), Some("Mine"));
    assert_eq!(store.author.as_deref(), Some("Me"));

    // It answers again: the error goes.
    files.lock().unwrap().insert("/store.json".into(), was);
    luna.add_store(&base);
    wait_until(&luna, 20, |s| s.stores.iter().all(|s| s.error.is_none()));
    luna.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app draws what it made of a theme's CSS and switches the theme off in
/// the runtime, so "Reload theme" fetched the new CSS and nothing changed.
#[test]
fn a_reloaded_theme_is_converted_again() {
    let _cache = super::themes::test_cache_lock();
    super::themes::clear_cached_themes();
    let css = |colour: &str| format!(":root {{ --wave-color-solid-accent-fill: {colour}; }}");
    let files = files_with(&[("/ocean.css", css("#c02030"))]);
    let base = serve(files.clone());
    let dir = temp_dir("theme-reload");
    let mut cfg = config(&dir);
    cfg.native_themes = Some(true);
    let luna = Luna::start(cfg, Arc::new(MockHost::default())).unwrap();
    let url = format!("{base}/ocean.css");
    luna.install_theme(&url);
    let first = next_import(20).expect("the installed theme");
    assert!(first.css.contains("#c02030"));
    assert!(first.enabled && first.user_initiated);
    // As the app does once it has converted a theme.
    luna.disable_themes();
    luna.sync(Duration::from_secs(5));

    files
        .lock()
        .unwrap()
        .insert("/ocean.css".into(), css("#2030c0").into_bytes());
    luna.reload_theme(&url);
    let again = next_import(20).expect("the reloaded theme");
    assert!(again.css.contains("#2030c0"), "{}", again.css);
    assert!(!again.enabled, "a reload does not switch a theme on");
    assert!(luna.snapshot().themes.iter().all(|t| !t.enabled));

    // An imported theme file names an address the runtime has never seen.
    luna.uninstall_theme(&url);
    luna.sync(Duration::from_secs(5));
    assert!(luna.snapshot().themes.is_empty());
    luna.reload_theme(&url);
    let from_file = next_import(20).expect("the theme of the file");
    assert!(from_file.css.contains("#2030c0") && !from_file.enabled);
    luna.shutdown();
    super::themes::clear_cached_themes();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page said "Added theme X!", and nothing more when its address was
/// gone or refused; a reload said nothing at all.
#[test]
fn a_theme_that_cannot_be_loaded_is_told_to_the_app() {
    let _cache = super::themes::test_cache_lock();
    super::themes::clear_cached_themes();
    let files = files_with(&[("/ocean.css", ":root { --a: 1px; }".into())]);
    let base = serve(files.clone());
    let dir = temp_dir("theme-gone");
    let mut cfg = config(&dir);
    cfg.native_themes = Some(true);
    let luna = Luna::start(cfg, Arc::new(MockHost::default())).unwrap();

    let gone = format!("{base}/gone.css");
    luna.install_theme(&gone);
    let why = next_failure(&gone, 20).expect("a theme that is not there");
    assert!(why.contains("404"), "{why}");

    let plain = "http://example.com/plain.css";
    luna.install_theme(plain);
    let why = next_failure(plain, 20).expect("a theme over plain http");
    assert!(why.contains("https://"), "{why}");

    let url = format!("{base}/ocean.css");
    luna.install_theme(&url);
    next_import(20).expect("the installed theme");
    files.lock().unwrap().remove("/ocean.css");
    luna.reload_theme(&url);
    assert!(next_failure(&url, 20).is_some(), "a reload");
    luna.shutdown();
    super::themes::clear_cached_themes();
    let _ = std::fs::remove_dir_all(&dir);
}
