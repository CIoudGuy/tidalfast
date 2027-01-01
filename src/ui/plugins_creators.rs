//! Cached cross-tab Creator directory (`CreatorIndex`), unified round author
//! avatars, right-side Creator Profile slide-over drawer, and Store Plugin
//! Detail slide-over drawer. Child module of `plugins.rs`.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{
    Align, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, Rect, RichText, Sense, Stroke,
    Ui, UiBuilder, pos2, vec2,
};

use super::*;
use crate::luna::author::{self, AuthorId, AuthorInput};
use crate::luna::themes;
use crate::native_theme::{NativeThemeStore, presets};
use crate::plugins::store_index::{self, Index};

/// Active tab inside the Creator Profile slide-over drawer.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum CreatorTab {
    #[default]
    Plugins,
    Themes,
}

/// Where the `<- Back` button in the Creator Profile drawer returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CreatorReturn {
    PluginSettings(String),
    StoreDetail(String),
}

/// One deduplicated plugin owned by a creator.
#[derive(Clone, Debug)]
pub(super) struct CreatorPluginItem {
    pub(super) url: String,
    pub(super) raw_name: String,
    pub(super) display_name: String,
    pub(super) description: String,
    pub(super) version: Option<String>,
    pub(super) stars: u32,
    pub(super) updated: Option<i64>,
    pub(super) installed_name: Option<String>,
    /// Where the installed copy came from; updates come from there.
    pub(super) installed_url: Option<String>,
    pub(super) update_available: bool,
    pub(super) dev: bool,
}

/// One deduplicated theme owned by a creator.
#[derive(Clone, Debug)]
pub(super) struct CreatorThemeItem {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) url: Option<String>,
    pub(super) native_id: Option<String>,
    pub(super) stars: u32,
    pub(super) updated: Option<i64>,
    pub(super) preview: Option<Arc<crate::ui::theme_preview::Previews>>,
}

/// Canonical profile for a single creator across Plugins, Store, and Themes.
#[derive(Clone, Debug)]
pub(super) struct CreatorProfile {
    pub(super) id: AuthorId,
    pub(super) display_name: String,
    pub(super) login: Option<String>,
    pub(super) external_url: Option<String>,
    pub(super) avatar_url: Option<String>,
    pub(super) plugins: Vec<CreatorPluginItem>,
    pub(super) themes: Vec<CreatorThemeItem>,
    pub(super) total_stars: u64,
}

/// Cached cross-tab index of creators; rebuilt only when snapshot/index/native changes.
#[derive(Default)]
pub(super) struct CreatorIndex {
    pub(super) key: u64,
    profiles: HashMap<AuthorId, CreatorProfile>,
    uid_to_github: HashMap<u64, AuthorId>,
    by_plugin_url: HashMap<String, AuthorId>,
    by_plugin_name: HashMap<String, AuthorId>,
    by_theme_key: HashMap<String, AuthorId>,
}

impl CreatorIndex {
    pub(super) fn cache_key(
        snapshot: &LunaSnapshot,
        index: &Arc<Index>,
        native: Option<NativeThemesCtx<'_>>,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        snapshot.version.hash(&mut h);
        snapshot.plugins.len().hash(&mut h);
        snapshot.stores.len().hash(&mut h);
        snapshot.themes.len().hash(&mut h);
        Arc::as_ptr(index).hash(&mut h);
        index.fetched_at.hash(&mut h);
        index.themes.len().hash(&mut h);
        index.plugins.len().hash(&mut h);
        if let Some(nt) = native {
            nt.store.revision().hash(&mut h);
            nt.store.all_custom().len().hash(&mut h);
        }
        h.finish()
    }

    pub(super) fn build(
        snapshot: &LunaSnapshot,
        index: &Index,
        native: Option<NativeThemesCtx<'_>>,
        key: u64,
    ) -> Self {
        let catalog_ids: HashSet<String> = store_index::CATALOG
            .iter()
            .map(|e| themes::identity(&e.url()))
            .collect();

        // Classify whether each store hosts multiple distinct authors.
        let mut store_multi: Vec<bool> = Vec::with_capacity(snapshot.stores.len());
        let mut store_meta_by_prefix: Vec<(&str, Option<&str>, bool)> =
            Vec::with_capacity(snapshot.stores.len());
        for s in &snapshot.stores {
            let mut distinct_authors: HashSet<String> = HashSet::new();
            let mut distinct_logins: HashSet<String> = HashSet::new();
            for p in &s.plugins {
                if let Some(a) = p.author.as_deref().and_then(author::clean_name) {
                    let folded = author::fold_login(&a);
                    if !folded.is_empty() {
                        distinct_authors.insert(folded);
                    }
                }
                if let Some(u) = p.author_url.as_deref()
                    && let Some((login, true)) = author::github_from_url(u)
                {
                    distinct_logins.insert(login.to_ascii_lowercase());
                }
            }
            let multi = distinct_authors.len() > 1 || distinct_logins.len() > 1;
            store_multi.push(multi);
            store_meta_by_prefix.push((s.url.as_str(), s.author.as_deref(), multi));
        }

        let store_context_for_url = |url: &str| -> (Option<&str>, bool) {
            for &(prefix, s_author, multi) in &store_meta_by_prefix {
                if !prefix.is_empty() && url.starts_with(prefix) {
                    return (s_author, multi);
                }
            }
            (None, false)
        };

        let mut uid_to_github: HashMap<u64, AuthorId> = HashMap::new();
        let mut register_uid = |id: &AuthorId, avatar: Option<&str>| {
            if matches!(id, AuthorId::GitHub(_))
                && let Some(av) = avatar
                && let (_, Some(uid)) = author::github_from_avatar(av)
            {
                uid_to_github.entry(uid).or_insert_with(|| id.clone());
            }
        };

        // Pass 1: collect resolved items so numeric GitHub UIDs can unify with GitHub logins.
        struct RawPlugin {
            id: AuthorId,
            display_author: Option<String>,
            login_hint: Option<String>,
            url_hint: Option<String>,
            avatar_hint: Option<String>,
            item: CreatorPluginItem,
        }
        struct RawTheme {
            id: AuthorId,
            display_author: Option<String>,
            login_hint: Option<String>,
            url_hint: Option<String>,
            avatar_hint: Option<String>,
            item: CreatorThemeItem,
        }

        let mut raw_plugins: Vec<RawPlugin> = Vec::new();
        let mut raw_themes: Vec<RawTheme> = Vec::new();

        // Map installed plugins by normalized URL identity and lowercase name.
        let mut installed_by_id: HashMap<String, &PluginInfo> = HashMap::new();
        let mut installed_by_name: HashMap<String, &PluginInfo> = HashMap::new();
        for p in &snapshot.plugins {
            installed_by_id.insert(crate::luna::plugin_identity(&p.url), p);
            installed_by_name.insert(p.name.to_lowercase(), p);
        }

        // 1a. Store plugins.
        for (store, is_multi) in snapshot
            .stores
            .iter()
            .zip(store_multi.iter().copied())
            .chain(snapshot.dev_store.iter().map(|dev| (dev, false)))
        {
            for p in &store.plugins {
                let raw_name = p.name.clone().unwrap_or_else(|| p.file.clone());
                let input = AuthorInput {
                    name: p.author.as_deref(),
                    url: p.author_url.as_deref(),
                    avatar: p.author_avatar.as_deref(),
                    source_url: &p.url,
                    package_name: Some(&raw_name),
                    store_author: store.author.as_deref(),
                    store_is_multi_author: is_multi,
                    is_plugin: true,
                    in_catalog: false,
                    builtin: false,
                };
                let Some(id) = author::resolve_author_id(&input) else {
                    continue;
                };
                register_uid(&id, p.author_avatar.as_deref());
                let inst = installed_by_id
                    .get(&crate::luna::plugin_identity(&p.url))
                    .copied()
                    .or_else(|| installed_by_name.get(&raw_name.to_lowercase()).copied());
                let dates = index.dates(&p.url);
                let login_hint =
                    extract_login_casing(&id, p.author.as_deref(), p.author_url.as_deref(), &p.url);
                let display_author = p
                    .author
                    .as_deref()
                    .and_then(author::clean_name)
                    .or_else(|| login_hint.clone());
                raw_plugins.push(RawPlugin {
                    id,
                    display_author,
                    login_hint,
                    url_hint: p.author_url.clone(),
                    avatar_hint: p.author_avatar.clone(),
                    item: CreatorPluginItem {
                        url: p.url.clone(),
                        display_name: author::format_plugin_display_name(&raw_name),
                        raw_name,
                        description: p.description.as_deref().map(strip_html).unwrap_or_default(),
                        version: p.version.clone(),
                        stars: dates.stars,
                        updated: dates.updated,
                        installed_name: inst.map(|i| i.name.clone()),
                        installed_url: inst.map(|i| i.url.clone()),
                        update_available: inst.is_some_and(|i| i.update_available),
                        dev: inst.is_some_and(super::is_dev),
                    },
                });
            }
        }

        // 1b. Installed plugins (catches direct-URL / local-dev installs not in any store).
        for p in &snapshot.plugins {
            let (s_author, is_multi) = store_context_for_url(&p.url);
            let input = AuthorInput {
                name: p.author.as_deref(),
                url: p.author_url.as_deref(),
                avatar: p.author_avatar.as_deref(),
                source_url: &p.url,
                package_name: Some(&p.name),
                store_author: s_author,
                store_is_multi_author: is_multi,
                is_plugin: true,
                in_catalog: false,
                builtin: false,
            };
            let Some(id) = author::resolve_author_id(&input) else {
                continue;
            };
            register_uid(&id, p.author_avatar.as_deref());
            let dates = index.dates(&p.url);
            let login_hint =
                extract_login_casing(&id, p.author.as_deref(), p.author_url.as_deref(), &p.url);
            let display_author = p
                .author
                .as_deref()
                .and_then(author::clean_name)
                .or_else(|| login_hint.clone());
            raw_plugins.push(RawPlugin {
                id,
                display_author,
                login_hint,
                url_hint: p.author_url.clone(),
                avatar_hint: p.author_avatar.clone(),
                item: CreatorPluginItem {
                    url: p.url.clone(),
                    display_name: author::format_plugin_display_name(&p.name),
                    raw_name: p.name.clone(),
                    description: p.description.as_deref().map(strip_html).unwrap_or_default(),
                    version: p.version.clone(),
                    stars: dates.stars,
                    updated: dates.updated,
                    installed_name: Some(p.name.clone()),
                    installed_url: Some(p.url.clone()),
                    update_available: p.update_available,
                    dev: super::is_dev(p),
                },
            });
        }

        // 1c. Community catalog themes.
        for ct in &index.themes {
            let tid = themes::identity(&ct.url);
            let in_cat = catalog_ids.contains(&tid);
            let input = AuthorInput {
                name: (!ct.author.is_empty()).then_some(ct.author.as_str()),
                url: ct.author_url.as_deref(),
                avatar: ct.author_avatar.as_deref(),
                source_url: &ct.url,
                package_name: None,
                store_author: None,
                store_is_multi_author: false,
                is_plugin: false,
                in_catalog: in_cat,
                builtin: false,
            };
            let Some(id) = author::resolve_author_id(&input) else {
                continue;
            };
            register_uid(&id, ct.author_avatar.as_deref());
            let login_hint = extract_login_casing(
                &id,
                Some(ct.author.as_str()),
                ct.author_url.as_deref(),
                &ct.url,
            );
            let display_author = author::clean_name(&ct.author).or_else(|| login_hint.clone());
            raw_themes.push(RawTheme {
                id,
                display_author,
                login_hint,
                url_hint: ct.author_url.clone(),
                avatar_hint: ct.author_avatar.clone(),
                item: CreatorThemeItem {
                    key: tid,
                    name: ct.name.clone(),
                    description: ct.description.clone(),
                    url: Some(ct.url.clone()),
                    native_id: native
                        .and_then(|nt| nt.store.imported_by_source_url(&ct.url))
                        .map(|t| t.id.clone()),
                    stars: ct.stars,
                    updated: ct.updated,
                    preview: ct.preview.clone(),
                },
            });
        }

        // 1d. Installed TidaLuna CSS themes.
        for th in &snapshot.themes {
            let tid = themes::identity(&th.url);
            let in_cat = catalog_ids.contains(&tid);
            let input = AuthorInput {
                name: th.author.as_deref(),
                url: th.author_url.as_deref(),
                avatar: th.author_avatar.as_deref(),
                source_url: &th.url,
                package_name: None,
                store_author: None,
                store_is_multi_author: false,
                is_plugin: false,
                in_catalog: in_cat,
                builtin: false,
            };
            let Some(id) = author::resolve_author_id(&input) else {
                continue;
            };
            register_uid(&id, th.author_avatar.as_deref());
            let (fallback_name, _) = themes::name_from_url(&th.url);
            let login_hint =
                extract_login_casing(&id, th.author.as_deref(), th.author_url.as_deref(), &th.url);
            let display_author = th
                .author
                .as_deref()
                .and_then(author::clean_name)
                .or_else(|| login_hint.clone());
            raw_themes.push(RawTheme {
                id,
                display_author,
                login_hint,
                url_hint: th.author_url.clone(),
                avatar_hint: th.author_avatar.clone(),
                item: CreatorThemeItem {
                    key: tid,
                    name: th.name.clone().unwrap_or(fallback_name),
                    description: th.description.clone().unwrap_or_default(),
                    url: Some(th.url.clone()),
                    native_id: native
                        .and_then(|nt| nt.store.imported_by_source_url(&th.url))
                        .map(|t| t.id.clone()),
                    stars: 0,
                    updated: None,
                    preview: th.preview.clone(),
                },
            });
        }

        // 1e. Native themes (12 built-ins + custom imported themes).
        if let Some(nt) = native {
            for builtin in NativeThemeStore::all_builtins() {
                raw_themes.push(RawTheme {
                    id: AuthorId::Builtin("tidalfast".into()),
                    display_author: Some("Tidalfast".into()),
                    login_hint: None,
                    url_hint: None,
                    avatar_hint: None,
                    item: CreatorThemeItem {
                        key: builtin.id.clone(),
                        name: builtin.name.clone(),
                        description: "Built-in native theme".into(),
                        url: None,
                        native_id: Some(builtin.id.clone()),
                        stars: 0,
                        updated: None,
                        preview: None,
                    },
                });
            }
            for custom in nt.store.all_custom() {
                let src = custom.source_url.as_deref().unwrap_or("");
                let tid = if src.is_empty() {
                    custom.id.clone()
                } else {
                    themes::identity(src)
                };
                let in_cat = !src.is_empty() && catalog_ids.contains(&tid);
                let input = AuthorInput {
                    name: custom.author.as_deref(),
                    url: None,
                    avatar: None,
                    source_url: src,
                    package_name: None,
                    store_author: None,
                    store_is_multi_author: false,
                    is_plugin: false,
                    in_catalog: in_cat,
                    builtin: custom.builtin,
                };
                let Some(id) = author::resolve_author_id(&input) else {
                    continue;
                };
                let login_hint = extract_login_casing(&id, custom.author.as_deref(), None, src);
                let display_author = custom
                    .author
                    .as_deref()
                    .and_then(author::clean_name)
                    .or_else(|| login_hint.clone());
                raw_themes.push(RawTheme {
                    id,
                    display_author,
                    login_hint,
                    url_hint: None,
                    avatar_hint: None,
                    item: CreatorThemeItem {
                        key: tid,
                        name: custom.name.clone(),
                        description: String::new(),
                        url: custom.source_url.clone(),
                        native_id: Some(custom.id.clone()),
                        stars: 0,
                        updated: None,
                        preview: None,
                    },
                });
            }
        }

        // Pass 2: unify GitHubUid -> GitHub(login), build canonical CreatorProfiles, dedupe.
        let mut profiles: HashMap<AuthorId, CreatorProfile> = HashMap::new();
        let mut by_plugin_url: HashMap<String, AuthorId> = HashMap::new();
        let mut by_plugin_name: HashMap<String, AuthorId> = HashMap::new();
        let mut by_theme_key: HashMap<String, AuthorId> = HashMap::new();

        let unify = |id: AuthorId, uid_map: &HashMap<u64, AuthorId>| -> AuthorId {
            match id {
                AuthorId::GitHubUid(uid) => uid_map
                    .get(&uid)
                    .cloned()
                    .unwrap_or(AuthorId::GitHubUid(uid)),
                other => other,
            }
        };

        let ensure_profile = |profiles: &mut HashMap<AuthorId, CreatorProfile>,
                              id: &AuthorId,
                              display_author: Option<&str>,
                              login_hint: Option<&str>,
                              url_hint: Option<&str>,
                              avatar_hint: Option<&str>| {
            let entry = profiles
                .entry(id.clone())
                .or_insert_with(|| CreatorProfile {
                    id: id.clone(),
                    display_name: default_display_name(id, display_author, login_hint),
                    login: match id {
                        AuthorId::GitHub(l) => Some(login_hint.unwrap_or(l).to_string()),
                        _ => None,
                    },
                    external_url: default_external_url(id, login_hint, url_hint),
                    avatar_url: None,
                    plugins: Vec::new(),
                    themes: Vec::new(),
                    total_stars: 0,
                });

            // Upgrade login casing if we see mixed-case login (e.g. `Inrixia` over `inrixia`).
            if let AuthorId::GitHub(_) = id
                && let Some(lh) = login_hint
                && has_mixed_case(lh)
                && entry
                    .login
                    .as_deref()
                    .is_none_or(|cur| !has_mixed_case(cur))
            {
                entry.login = Some(lh.to_string());
                entry.external_url = Some(format!("https://github.com/{lh}"));
            }
            // Prefer cleaner/richer display name when current matches raw lowercase login.
            if let Some(da) = display_author
                && !da.is_empty()
                && (entry.display_name.is_empty()
                    || (entry.display_name.chars().all(|c| !c.is_uppercase())
                        && da.chars().any(char::is_uppercase)))
            {
                entry.display_name = da.to_string();
            }
            // Prefer direct `avatars.githubusercontent.com/u/...` over redirect avatar.
            if let Some(av) = avatar_hint.and_then(author::avatar_url) {
                let is_direct = av.contains("avatars.githubusercontent.com");
                let cur_direct = entry
                    .avatar_url
                    .as_deref()
                    .is_some_and(|u| u.contains("avatars.githubusercontent.com"));
                if entry.avatar_url.is_none() || (is_direct && !cur_direct) {
                    entry.avatar_url = Some(av);
                }
            }
            if entry.avatar_url.is_none()
                && let Some(login) = entry.login.as_deref()
            {
                entry.avatar_url = Some(author::github_avatar(login));
            }
            if entry.external_url.is_none()
                && let Some(u) = url_hint.and_then(author::https_url)
            {
                entry.external_url = Some(u);
            }
        };

        let mut seen_plugins: HashMap<AuthorId, HashMap<String, usize>> = HashMap::new();
        for rp in raw_plugins {
            let cid = unify(rp.id, &uid_to_github);
            ensure_profile(
                &mut profiles,
                &cid,
                rp.display_author.as_deref(),
                rp.login_hint.as_deref(),
                rp.url_hint.as_deref(),
                rp.avatar_hint.as_deref(),
            );
            let pid = crate::luna::plugin_identity(&rp.item.url);
            by_plugin_url
                .entry(pid.clone())
                .or_insert_with(|| cid.clone());
            by_plugin_name
                .entry(rp.item.raw_name.to_lowercase())
                .or_insert_with(|| cid.clone());

            let dedupe_key = format!("{}::{}", rp.item.raw_name.to_lowercase(), pid);
            let name_key = rp.item.raw_name.to_lowercase();
            let profile = profiles.get_mut(&cid).unwrap();
            let seen = seen_plugins.entry(cid.clone()).or_default();
            let existing_idx = seen
                .get(&dedupe_key)
                .or_else(|| seen.get(&name_key))
                .copied();
            if let Some(idx) = existing_idx {
                let cur = &mut profile.plugins[idx];
                cur.stars = cur.stars.max(rp.item.stars);
                cur.updated = match (cur.updated, rp.item.updated) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                if cur.description.is_empty() && !rp.item.description.is_empty() {
                    cur.description = rp.item.description;
                }
                if cur.version.is_none() {
                    cur.version = rp.item.version;
                }
                if cur.installed_name.is_none() && rp.item.installed_name.is_some() {
                    cur.installed_name = rp.item.installed_name;
                    cur.installed_url = rp.item.installed_url;
                    cur.update_available = rp.item.update_available;
                    cur.dev = rp.item.dev;
                }
            } else {
                let idx = profile.plugins.len();
                profile.plugins.push(rp.item);
                seen.insert(dedupe_key, idx);
                seen.insert(name_key, idx);
            }
        }

        let mut seen_themes: HashMap<AuthorId, HashMap<String, usize>> = HashMap::new();
        for rt in raw_themes {
            let cid = unify(rt.id, &uid_to_github);
            ensure_profile(
                &mut profiles,
                &cid,
                rt.display_author.as_deref(),
                rt.login_hint.as_deref(),
                rt.url_hint.as_deref(),
                rt.avatar_hint.as_deref(),
            );
            by_theme_key
                .entry(rt.item.key.clone())
                .or_insert_with(|| cid.clone());
            if let Some(nid) = &rt.item.native_id {
                by_theme_key
                    .entry(nid.clone())
                    .or_insert_with(|| cid.clone());
            }

            let profile = profiles.get_mut(&cid).unwrap();
            let seen = seen_themes.entry(cid.clone()).or_default();
            if let Some(&idx) = seen.get(&rt.item.key) {
                let cur = &mut profile.themes[idx];
                cur.stars = cur.stars.max(rt.item.stars);
                cur.updated = match (cur.updated, rt.item.updated) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                if cur.description.is_empty() && !rt.item.description.is_empty() {
                    cur.description = rt.item.description;
                }
                // A saved copy is not the theme it was made from.
                if cur.native_id.is_none()
                    && rt
                        .item
                        .native_id
                        .as_deref()
                        .is_some_and(|id| id.starts_with("luna:"))
                {
                    cur.native_id = rt.item.native_id;
                }
                if cur.preview.is_none() {
                    cur.preview = rt.item.preview;
                }
            } else {
                let idx = profile.themes.len();
                let key = rt.item.key.clone();
                profile.themes.push(rt.item);
                seen.insert(key, idx);
            }
        }

        // Finalize ordering and aggregate stars cleanly per profile.
        for profile in profiles.values_mut() {
            profile.plugins.sort_by(|a, b| {
                b.stars
                    .cmp(&a.stars)
                    .then(b.updated.cmp(&a.updated))
                    .then_with(|| {
                        a.display_name
                            .to_lowercase()
                            .cmp(&b.display_name.to_lowercase())
                    })
            });
            profile.themes.sort_by(|a, b| {
                b.stars
                    .cmp(&a.stars)
                    .then(b.updated.cmp(&a.updated))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            // Deduplicate repo stars across items sharing a single GitHub repository
            // so a 16-theme repository doesn't inflate star totals 16x.
            let mut repo_stars: HashMap<String, u64> = HashMap::new();
            let mut extra_stars: u64 = 0;
            for p in &profile.plugins {
                if let Some((o, r)) = super::github_repo(&p.url) {
                    let k = format!("{}/{}", o.to_ascii_lowercase(), r.to_ascii_lowercase());
                    let e = repo_stars.entry(k).or_insert(0);
                    *e = (*e).max(u64::from(p.stars));
                } else {
                    extra_stars = extra_stars.saturating_add(u64::from(p.stars));
                }
            }
            for th in &profile.themes {
                if let Some(u) = th.url.as_deref()
                    && let Some((o, r)) = super::github_repo(u)
                {
                    let k = format!("{}/{}", o.to_ascii_lowercase(), r.to_ascii_lowercase());
                    let e = repo_stars.entry(k).or_insert(0);
                    *e = (*e).max(u64::from(th.stars));
                } else {
                    extra_stars = extra_stars.saturating_add(u64::from(th.stars));
                }
            }
            profile.total_stars = repo_stars.values().sum::<u64>().saturating_add(extra_stars);
        }

        CreatorIndex {
            key,
            profiles,
            uid_to_github,
            by_plugin_url,
            by_plugin_name,
            by_theme_key,
        }
    }

    pub(super) fn creator_for_plugin(&self, url: &str, raw_name: &str) -> Option<&AuthorId> {
        let pid = crate::luna::plugin_identity(url);
        self.by_plugin_url
            .get(&pid)
            .or_else(|| self.by_plugin_name.get(&raw_name.to_lowercase()))
    }

    pub(super) fn creator_for_theme(&self, url_or_id: &str) -> Option<&AuthorId> {
        let tid = themes::identity(url_or_id);
        self.by_theme_key
            .get(&tid)
            .or_else(|| self.by_theme_key.get(url_or_id))
    }

    pub(super) fn profile(&self, id: &AuthorId) -> Option<&CreatorProfile> {
        let key = match id {
            AuthorId::GitHubUid(uid) => self.uid_to_github.get(uid).unwrap_or(id),
            other => other,
        };
        self.profiles.get(key)
    }

    pub(super) fn avatar_for(&self, id: &AuthorId) -> Option<&str> {
        self.profile(id).and_then(|p| p.avatar_url.as_deref())
    }

    pub(super) fn display_handle_for(&self, id: &AuthorId) -> Option<String> {
        let p = self.profile(id)?;
        if let Some(login) = p.login.as_deref()
            && !p.display_name.contains(' ')
            && author::is_login(&p.display_name, login)
        {
            return Some(format!("@{login}"));
        }
        author::format_handle(&p.display_name)
    }

    #[cfg(feature = "demo")]
    pub(super) fn find_by_query(&self, query: &str) -> Option<AuthorId> {
        let needle = query.trim().trim_start_matches('@').to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        for (id, p) in &self.profiles {
            if p.login
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case(&needle))
                || p.display_name
                    .trim_start_matches('@')
                    .eq_ignore_ascii_case(&needle)
            {
                return Some(id.clone());
            }
        }
        for (id, p) in &self.profiles {
            if p.login
                .as_deref()
                .is_some_and(|l| l.to_ascii_lowercase().contains(&needle))
                || p.display_name.to_ascii_lowercase().contains(&needle)
            {
                return Some(id.clone());
            }
        }
        None
    }
}

fn has_mixed_case(s: &str) -> bool {
    s.chars().any(char::is_uppercase)
}

fn extract_login_casing(
    id: &AuthorId,
    name: Option<&str>,
    url: Option<&str>,
    source_url: &str,
) -> Option<String> {
    let AuthorId::GitHub(target) = id else {
        return None;
    };
    if let Some(u) = url
        && let Some((l, _)) = author::github_from_url(u)
        && l.eq_ignore_ascii_case(target)
    {
        return Some(l);
    }
    if let Some((l, _)) = author::github_from_url(source_url)
        && l.eq_ignore_ascii_case(target)
    {
        return Some(l);
    }
    if let Some(n) = name.and_then(author::clean_name)
        && n.eq_ignore_ascii_case(target)
    {
        return Some(n);
    }
    Some(target.clone())
}

fn default_display_name(
    id: &AuthorId,
    display_author: Option<&str>,
    login_hint: Option<&str>,
) -> String {
    if let Some(da) = display_author.filter(|s| !s.is_empty()) {
        return da.to_string();
    }
    if let Some(lh) = login_hint.filter(|s| !s.is_empty()) {
        return lh.to_string();
    }
    match id {
        AuthorId::Builtin(_) => "Tidalfast".into(),
        AuthorId::GitHub(l) => l.clone(),
        AuthorId::GitHubUid(u) => format!("GitHub #{u}"),
        AuthorId::Site(s) => s.clone(),
        AuthorId::Name(n) => n.clone(),
    }
}

fn default_external_url(
    id: &AuthorId,
    login_hint: Option<&str>,
    url_hint: Option<&str>,
) -> Option<String> {
    match id {
        AuthorId::GitHub(l) => Some(format!("https://github.com/{}", login_hint.unwrap_or(l))),
        AuthorId::Site(_) => url_hint.and_then(author::https_url),
        _ => None,
    }
}

/// Paints a crisp circular author avatar (16px card footer, 20px detail row,
/// or 48px Creator header) with a clean tonal initial fallback.
pub(super) fn paint_author_avatar(
    ui: &Ui,
    palette: &Palette,
    rect: Rect,
    avatar_url: Option<&str>,
    label: &str,
    is_builtin: bool,
    art: Option<&crate::images::ArtLoader>,
) {
    let radius = rect.width().min(rect.height()) * 0.5;
    if is_builtin {
        ui.painter()
            .circle_filled(rect.center(), radius, palette.surface_hover);
        let icon_sz = (rect.width() * 0.56).clamp(9.0, 24.0);
        Icon::Sparkles
            .image(super::ui_accent(palette), icon_sz)
            .paint_at(
                ui,
                Rect::from_center_size(rect.center(), vec2(icon_sz, icon_sz)),
            );
        return;
    }
    if let Some(url) = avatar_url
        && widgets::paint_avatar_image(ui, url, rect, art)
    {
        return;
    }
    ui.painter()
        .circle_filled(rect.center(), radius, palette.surface_hover);
    let clean = author::clean_name(label).unwrap_or_default();
    if let Some(ch) = clean.chars().next() {
        let font_sz = (rect.width() * 0.52).clamp(8.5, 22.0);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            ch.to_uppercase().to_string(),
            theme::semibold(font_sz),
            palette.secondary,
        );
    }
}

/// Shared right-side slide-over drawer geometry (440px wide, cleanly below
/// custom titlebar and above docked or floating player bar).
pub(super) fn slide_drawer_rect(ctx: &egui::Context) -> Rect {
    let scr = ctx.content_rect();
    let titlebar_h = super::super::right_dock_top(ctx);
    let player_h = super::super::player_bar::reserved_height(ctx);
    let floating_bar = super::super::player_bar::page_runs_under(ctx);
    let w = 440.0_f32.min((scr.width() - 24.0).max(280.0));
    let top = (scr.top() + titlebar_h.max(0.0)).min(scr.bottom());
    let clearance = player_h.max(0.0) + if floating_bar { 8.0 } else { 0.0 };
    let bottom = (scr.bottom() - clearance).max(top + 160.0);
    Rect::from_min_max(pos2(scr.right() - w, top), pos2(scr.right(), bottom))
}

fn paint_drawer_shell(ui: &mut Ui, palette: &Palette, scr: Rect, rect: Rect) {
    theme::apply_colors(ui, palette);
    let native = crate::native_theme::active();
    let mut native_painted_border = false;
    if let Some(nt) = native.as_deref() {
        let reg = nt.region(crate::native_theme::RegionKind::Queue);
        if reg.has_glass() || reg.has_fill {
            crate::native_theme::paint::paint_region_bg(
                ui,
                rect,
                CornerRadius::ZERO,
                crate::native_theme::RegionKind::Queue,
                nt,
            );
            native_painted_border = nt.edge_of(crate::native_theme::RegionKind::Queue).is_said();
        } else {
            ui.painter().rect_filled(rect, 0.0, palette.panel);
        }
    } else {
        ui.painter().rect_filled(rect, 0.0, palette.panel);
    }
    if !native_painted_border {
        let own = Stroke::new(1.0, palette.hairline());
        let queue = crate::native_theme::RegionKind::Queue;
        let border_col = native
            .as_deref()
            .map_or(own, |nt| nt.edge_of(queue).stroke(own));
        ui.painter()
            .line_segment([rect.left_top(), rect.left_bottom()], border_col);
        if rect.top() > scr.top() {
            ui.painter()
                .line_segment([rect.left_top(), rect.right_top()], border_col);
        }
        if rect.bottom() < scr.bottom() {
            ui.painter()
                .line_segment([rect.left_bottom(), rect.right_bottom()], border_col);
        }
    }
}

fn paint_scrim(
    ctx: &egui::Context,
    palette: &Palette,
    scr: Rect,
    rect: Rect,
    id: &'static str,
    popup_open: bool,
) -> bool {
    let scrim_rect = Rect::from_min_max(
        pos2(scr.left(), rect.top()),
        pos2(rect.left(), rect.bottom()),
    );
    let mut clicked = false;
    if scrim_rect.width() > 2.0 {
        egui::Area::new(Id::new(id))
            .order(Order::Foreground)
            .fixed_pos(scrim_rect.min)
            .default_size(scrim_rect.size())
            .constrain(false)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_min_size(scrim_rect.size());
                ui.set_max_size(scrim_rect.size());
                ui.set_clip_rect(scrim_rect);
                let scrim_col = Color32::from_black_alpha(if palette.dark { 72 } else { 32 });
                ui.painter().rect_filled(scrim_rect, 0.0, scrim_col);
                let resp = ui.interact(scrim_rect, Id::new((id, "hit")), Sense::click());
                if resp.clicked() && !popup_open {
                    clicked = true;
                }
            });
    }
    clicked
}

fn can_handle_escape(ctx: &egui::Context, higher_modal_open: bool) -> (bool, bool) {
    let pass_nr = ctx.cumulative_pass_nr();
    let select_open = ctx.data(|d| {
        d.get_temp::<u64>(Id::new("luna-select-open-pass"))
            .is_some_and(|p| p + 1 >= pass_nr)
    });
    let popup_open = egui::Popup::is_any_open(ctx) || select_open;
    let text_blurred = super::super::keys::escape_blurred_text_edit(ctx);
    let ok = !higher_modal_open
        && !popup_open
        && !text_blurred
        && !ctx.text_edit_focused()
        && !ctx.egui_wants_keyboard_input();
    (ok, popup_open)
}

/// Opens a creator profile slide-over drawer, choosing a non-empty initial tab.
pub(super) fn open_creator(
    page: &mut PageState,
    creators: &CreatorIndex,
    id: AuthorId,
    return_to: Option<CreatorReturn>,
) {
    let initial_tab = match creators.profile(&id) {
        Some(p) if p.plugins.is_empty() && !p.themes.is_empty() => CreatorTab::Themes,
        _ => CreatorTab::Plugins,
    };
    page.drawer_plugin = None;
    page.drawer_store_plugin = None;
    page.drawer_creator = Some(id);
    page.creator_tab = initial_tab;
    page.creator_return = return_to;
}

/// Renders the right-side Creator Profile slide-over drawer when open.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_creator_drawer(
    ctx: &egui::Context,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    creators: &CreatorIndex,
    now: i64,
    page: &mut PageState,
    native: Option<NativeThemesCtx<'_>>,
    art: Option<&crate::images::ArtLoader>,
    higher_modal_open: bool,
    out: &mut Vec<Do>,
) {
    let Some(creator_id) = page.drawer_creator.clone() else {
        return;
    };
    let Some(profile) = creators.profile(&creator_id).cloned() else {
        page.drawer_creator = None;
        return;
    };

    let (can_escape, popup_open) = can_handle_escape(ctx, higher_modal_open);
    if can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        page.drawer_creator = None;
        page.creator_return = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(drawer::DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
        return;
    }

    let pass_nr = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::new(drawer::DRAWER_OPEN_PASS_KEY), pass_nr));

    let scr = ctx.content_rect();
    let rect = slide_drawer_rect(ctx);
    let mut close_now = paint_scrim(ctx, palette, scr, rect, "luna-creator-scrim", popup_open);
    let palette = &super::super::on_region::beside_page(palette);
    let mut go_back = false;
    let mut jump_to_plugin: Option<String> = None;

    let now_s = ctx.input(|i| i.time);
    let seen_seq = snapshot.install_outcomes.last().map_or(0, |o| o.seq);
    let app_dark = store::preview_dark_ctx(ctx, palette);

    // Auto-switch if current tab has 0 items while the other tab has items.
    if page.creator_tab == CreatorTab::Plugins
        && profile.plugins.is_empty()
        && !profile.themes.is_empty()
    {
        page.creator_tab = CreatorTab::Themes;
    } else if page.creator_tab == CreatorTab::Themes
        && profile.themes.is_empty()
        && !profile.plugins.is_empty()
    {
        page.creator_tab = CreatorTab::Plugins;
    }

    egui::Area::new(Id::new("luna-creator-profile-drawer"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            ui.set_clip_rect(rect);
            paint_drawer_shell(ui, palette, scr, rect);
            let _ = ui.interact(
                rect,
                Id::new("luna-creator-drawer-block"),
                Sense::click_and_drag(),
            );

            let pad_x = 18.0;
            let content = Rect::from_min_max(
                pos2(rect.left() + pad_x, rect.top() + 14.0),
                pos2(rect.right() - pad_x, rect.bottom() - 14.0),
            );
            let inner_w = content.width().max(200.0);

            ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 8.0;

                // Optional `<- Back` row when opened from Plugin Settings or Store Detail.
                if page.creator_return.is_some() {
                    ui.horizontal(|ui| {
                        let back =
                            theme::soft_button(ui, palette, Some(Icon::ArrowLeft), "Back", false);
                        if back.clicked() {
                            go_back = true;
                        }
                    });
                }

                // Header: 48px avatar + Display Name / @login + stats + GitHub pill + X close.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (av_rect, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                    paint_author_avatar(
                        ui,
                        palette,
                        av_rect,
                        profile.avatar_url.as_deref(),
                        &profile.display_name,
                        matches!(profile.id, AuthorId::Builtin(_)),
                        art,
                    );

                    let right_w = if profile.external_url.is_some() {
                        116.0
                    } else {
                        30.0
                    };
                    let title_w = (inner_w - 48.0 - 12.0 - right_w - 8.0).max(80.0);

                    ui.allocate_ui_with_layout(
                        vec2(title_w, 48.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            let primary_title = match profile.login.as_deref() {
                                Some(l) if author::is_login(&profile.display_name, l) => {
                                    format!("@{l}")
                                }
                                _ => profile.display_name.clone(),
                            };
                            let tg = store::line(
                                ui,
                                &primary_title,
                                theme::bold(17.5),
                                palette.text,
                                title_w,
                            );
                            let (tr, tresp) = ui.allocate_exact_size(tg.size(), Sense::hover());
                            tresp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Label,
                                    true,
                                    primary_title.clone(),
                                )
                            });
                            if tg.elided {
                                tresp.on_hover_text(&primary_title);
                            }
                            ui.painter().galley(tr.min, tg, palette.text);

                            let mut parts: Vec<String> = Vec::new();
                            if let Some(l) = profile.login.as_deref()
                                && !author::is_login(&profile.display_name, l)
                            {
                                parts.push(format!("@{l}"));
                            }
                            if !profile.plugins.is_empty() {
                                let n = profile.plugins.len();
                                parts.push(if n == 1 {
                                    "1 Plugin".into()
                                } else {
                                    format!("{n} Plugins")
                                });
                            }
                            if !profile.themes.is_empty() {
                                let n = profile.themes.len();
                                parts.push(if n == 1 {
                                    "1 Theme".into()
                                } else {
                                    format!("{n} Themes")
                                });
                            }
                            if profile.total_stars > 0 {
                                parts.push(format!(
                                    "★ {}",
                                    store::count_text(locale, profile.total_stars)
                                ));
                            }
                            let stats = parts.join(" · ");
                            let sg = store::line(
                                ui,
                                &stats,
                                theme::regular(12.0),
                                palette.secondary,
                                title_w,
                            );
                            let (sr, sresp) = ui.allocate_exact_size(sg.size(), Sense::hover());
                            sresp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Label,
                                    true,
                                    stats.clone(),
                                )
                            });
                            if sg.elided {
                                sresp.on_hover_text(&stats);
                            }
                            ui.painter().galley(sr.min, sg, palette.secondary);
                        },
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if theme::icon_button(
                            ui,
                            Icon::X,
                            18.0,
                            palette.secondary,
                            palette.text,
                            "Close",
                        )
                        .clicked()
                        {
                            close_now = true;
                        }
                        if let Some(ext_url) = &profile.external_url {
                            let label = if matches!(profile.id, AuthorId::GitHub(_)) {
                                "GitHub"
                            } else {
                                "Website"
                            };
                            let btn = creator_external_pill(ui, palette, label, ext_url);
                            if btn.clicked() {
                                out.push(Do::OpenUrl(ext_url.clone()));
                            }
                        }
                    });
                });

                ui.add_space(4.0);
                // Divider
                let (dr, _) = ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                ui.painter().rect_filled(dr, 0.0, palette.hairline());
                ui.add_space(4.0);

                // Full-width segmented [Plugins N | Themes M] switcher.
                let tabs = [
                    (CreatorTab::Plugins, "Plugins", profile.plugins.len()),
                    (CreatorTab::Themes, "Themes", profile.themes.len()),
                ];
                creator_segmented_tabs(ui, palette, inner_w, &tabs, &mut page.creator_tab);
                ui.add_space(4.0);

                // Scrollable items fill all remaining height cleanly inside `content`.
                let body_h = (content.bottom() - ui.cursor().top()).max(60.0);
                let scroll_w = (inner_w - 8.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt(("luna-creator-scroll", &profile.id, page.creator_tab as u8))
                    .min_scrolled_height(body_h)
                    .max_height(body_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(scroll_w);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        match page.creator_tab {
                            CreatorTab::Plugins => {
                                if profile.plugins.is_empty() {
                                    ui.add_space(12.0);
                                    caption(ui, "No plugins from this creator.", palette.secondary);
                                }
                                for item in &profile.plugins {
                                    draw_creator_plugin_card(
                                        ui,
                                        palette,
                                        locale,
                                        item,
                                        now,
                                        now_s,
                                        seen_seq,
                                        scroll_w,
                                        &mut page.store_pending,
                                        &mut page.store_errors,
                                        &mut jump_to_plugin,
                                        out,
                                    );
                                }
                            }
                            CreatorTab::Themes => {
                                if profile.themes.is_empty() {
                                    ui.add_space(12.0);
                                    caption(ui, "No themes from this creator.", palette.secondary);
                                }
                                for item in &profile.themes {
                                    draw_creator_theme_card(
                                        ui, palette, locale, snapshot, item, now, app_dark, native,
                                        scroll_w, out,
                                    );
                                }
                            }
                        }
                    });
            });
        });

    if let Some(plugin_name) = jump_to_plugin {
        page.drawer_creator = None;
        page.creator_return = None;
        page.drawer_plugin = Some(plugin_name);
        page.drawer_view = drawer::DrawerView::Settings;
        ctx.request_repaint();
    } else if go_back {
        page.drawer_creator = None;
        match page.creator_return.take() {
            Some(CreatorReturn::PluginSettings(name)) => {
                page.drawer_plugin = Some(name);
            }
            Some(CreatorReturn::StoreDetail(url)) => {
                page.drawer_store_plugin = Some(url);
            }
            None => {}
        }
        ctx.request_repaint();
    } else if close_now {
        page.drawer_creator = None;
        page.creator_return = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(drawer::DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
    }
}

fn creator_external_pill(ui: &mut Ui, palette: &Palette, label: &str, url: &str) -> egui::Response {
    let radius = super::button_corner_radius();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::medium(12.0), palette.text);
    let size = vec2(galley.size().x + 32.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        palette.surface_active
    } else {
        palette.surface_hover
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, palette.hairline()),
        egui::StrokeKind::Inside,
    );
    let tx = rect.left() + 10.0;
    ui.painter().galley(
        pos2(tx, rect.center().y - galley.size().y * 0.5),
        galley,
        palette.text,
    );
    let icon_rect =
        Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(12.0, 12.0));
    Icon::ExternalLink
        .image(palette.secondary, 12.0)
        .paint_at(ui, icon_rect);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url)
}

fn creator_segmented_tabs(
    ui: &mut Ui,
    palette: &Palette,
    width: f32,
    tabs: &[(CreatorTab, &str, usize)],
    active: &mut CreatorTab,
) {
    let track_r = super::pill_track_radius();
    let tile_r = super::pill_tile_radius();
    let track_fill = super::pill_track_fill(palette);
    let tile_fill = super::pill_active_fill(palette);
    let hover_fill = super::pill_hover_fill(palette);
    let track_stroke = crate::native_theme::active()
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or_else(|| Stroke::new(1.0, palette.hairline()));
    let inner_w = (width - 8.0).max(120.0);
    let each_w =
        ((inner_w - 2.0 * (tabs.len().saturating_sub(1) as f32)) / tabs.len() as f32).max(60.0);
    Frame::new()
        .fill(track_fill)
        .stroke(track_stroke)
        .corner_radius(track_r)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w, 28.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for &(val, label, count) in tabs {
                        let selected = *active == val;
                        let text_col = if selected {
                            palette.text
                        } else {
                            palette.secondary
                        };
                        let font = if selected {
                            theme::semibold(12.5)
                        } else {
                            theme::medium(12.5)
                        };
                        let galley = ui
                            .painter()
                            .layout_no_wrap(label.to_string(), font, text_col);
                        let bg = ui.painter().layout_no_wrap(
                            count.to_string(),
                            theme::medium(11.0),
                            if selected { palette.text } else { palette.dim },
                        );
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(each_w, 28.0), Sense::click());
                        if selected {
                            ui.painter().rect_filled(rect, tile_r, tile_fill);
                            if !palette.dark {
                                ui.painter().rect_stroke(
                                    rect,
                                    tile_r,
                                    Stroke::new(1.0, palette.hairline()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, tile_r, hover_fill);
                        }
                        let bw = bg.size().x + 10.0;
                        let total_w = galley.size().x + 6.0 + bw;
                        let start_x = rect.center().x - total_w * 0.5;
                        ui.painter().galley(
                            pos2(start_x, rect.center().y - galley.size().y * 0.5),
                            galley,
                            text_col,
                        );
                        let br = Rect::from_center_size(
                            pos2(start_x + total_w - bw * 0.5, rect.center().y),
                            vec2(bw, 18.0),
                        );
                        let chip_fill = if selected {
                            palette.text.gamma_multiply(0.12)
                        } else {
                            palette.text.gamma_multiply(0.07)
                        };
                        ui.painter().rect_filled(br, 6.0, chip_fill);
                        ui.painter().galley(
                            pos2(
                                br.center().x - bg.size().x * 0.5,
                                br.center().y - bg.size().y * 0.5,
                            ),
                            bg,
                            if selected { palette.text } else { palette.dim },
                        );
                        let acc = format!("{label} ({count})");
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                acc.as_str(),
                            )
                        });
                        if resp.clicked() && !selected {
                            *active = val;
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                },
            );
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_creator_plugin_card(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    item: &CreatorPluginItem,
    now: i64,
    now_s: f64,
    seen_seq: u64,
    width: f32,
    store_pending: &mut HashMap<String, (u64, f64)>,
    store_errors: &mut HashMap<String, String>,
    jump_to_plugin: &mut Option<String>,
    out: &mut Vec<Do>,
) {
    let t = |s: &'static str| gettext(locale, s).into_owned();
    let norm_url =
        crate::luna::normalize_plugin_url(item.installed_url.as_deref().unwrap_or(&item.url));
    let is_pending = store_pending.contains_key(&norm_url);
    let card_h = if item.description.is_empty() {
        76.0
    } else {
        98.0
    };
    let (rect, hover) = ui.allocate_exact_size(vec2(width, card_h), Sense::hover());
    store::paint_card_box(
        ui,
        palette,
        rect,
        hover.hovered() || ui.rect_contains_pointer(rect),
        false,
        store_errors.contains_key(&norm_url),
    );
    let pad = 12.0;
    let x = rect.left() + pad;
    let right = rect.right() - pad;

    // Right-aligned action button vertically centered.
    let btn_area = Rect::from_min_max(
        pos2(right - 108.0, rect.top() + pad),
        pos2(right, rect.bottom() - pad),
    );
    let mut act = ui.new_child(
        UiBuilder::new()
            .max_rect(btn_area)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("creator-plug-act", &item.url)),
    );
    if is_pending {
        theme::spinner(&mut act, 14.0, palette.secondary);
    } else if item.update_available && !item.dev {
        let lbl = t("Update {name}").replace("{name}", &item.display_name);
        if store::store_action_btn(
            &mut act,
            palette,
            &t("Update"),
            &lbl,
            store::ActionTone::Accent,
            None,
        )
        .clicked()
            && let Some(url) = &item.installed_url
        {
            store_pending.insert(norm_url.clone(), (seen_seq, now_s));
            store_errors.remove(&norm_url);
            out.push(Do::Update(url.clone()));
        }
    } else if let Some(inst_name) = &item.installed_name {
        if store::store_action_btn(
            &mut act,
            palette,
            &t("Installed"),
            &format!("{} {}", t("Installed"), item.display_name),
            store::ActionTone::Installed,
            Some(Icon::Settings),
        )
        .on_hover_text("Open settings")
        .clicked()
        {
            *jump_to_plugin = Some(inst_name.clone());
        }
    } else {
        let lbl = t("Install {name}").replace("{name}", &item.display_name);
        if store::store_action_btn(
            &mut act,
            palette,
            &t("Install"),
            &lbl,
            store::ActionTone::Install,
            None,
        )
        .clicked()
        {
            store_pending.insert(norm_url.clone(), (seen_seq, now_s));
            store_errors.remove(&norm_url);
            out.push(Do::Install(item.url.clone()));
        }
    }

    let text_w = (right - x - 114.0).max(80.0);
    let title = store::line(
        ui,
        &item.display_name,
        theme::semibold(14.0),
        palette.text,
        text_w,
    );
    let title_rect = Rect::from_min_size(pos2(x, rect.top() + pad), title.size());
    if title.elided || item.display_name != item.raw_name {
        ui.interact(
            title_rect,
            Id::new(("creator-plug-title", &item.url)),
            Sense::hover(),
        )
        .on_hover_text(&item.raw_name);
    }
    ui.painter().galley(title_rect.min, title, palette.text);

    if !item.description.is_empty() {
        let dg = widgets::ellipsized(
            ui,
            &item.description,
            theme::regular(12.0),
            palette.secondary,
            text_w,
            2,
        );
        ui.painter()
            .galley(pos2(x, title_rect.bottom() + 4.0), dg, palette.secondary);
    }

    // Bottom facts line: `★ N · Updated 3d ago`.
    let mut facts: Vec<String> = Vec::new();
    if item.stars > 0 {
        facts.push(format!(
            "★ {}",
            store::count_text(locale, u64::from(item.stars))
        ));
    }
    if let Some(ts) = item.updated
        && let Some(age) = store::compact_age(now, ts)
    {
        facts.push(format!("Updated {age}"));
    }
    if !facts.is_empty() {
        let fl = facts.join(" · ");
        let fg = store::line(ui, &fl, theme::regular(11.5), palette.dim, text_w);
        let fr = Rect::from_min_size(pos2(x, rect.bottom() - pad - fg.size().y), fg.size());
        if let Some(ts) = item.updated {
            ui.interact(
                fr,
                Id::new(("creator-plug-date", &item.url)),
                Sense::hover(),
            )
            .on_hover_text(store::exact_date_tooltip(now, ts));
        }
        ui.painter().galley(fr.min, fg, palette.dim);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_creator_theme_card(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    item: &CreatorThemeItem,
    now: i64,
    app_dark: bool,
    native: Option<NativeThemesCtx<'_>>,
    width: f32,
    out: &mut Vec<Do>,
) {
    let active = if let Some(nt) = native {
        if let Some(nid) = item.native_id.as_deref() {
            if nid == presets::DEFAULT_ID {
                nt.active_id.is_none() || nt.active_id == Some(presets::DEFAULT_ID)
            } else {
                nt.active_id == Some(nid)
            }
        } else {
            false
        }
    } else if let Some(u) = item.url.as_deref() {
        let tid = themes::identity(u);
        snapshot
            .themes
            .iter()
            .any(|th| th.enabled && themes::identity(&th.url) == tid)
    } else {
        false
    };

    let card_h = 80.0;
    let (rect, hover) = ui.allocate_exact_size(vec2(width, card_h), Sense::hover());
    let fill = store::paint_card_box(
        ui,
        palette,
        rect,
        hover.hovered() || ui.rect_contains_pointer(rect),
        active,
        false,
    );
    let pad = 10.0;
    let thumb_rect =
        Rect::from_min_size(pos2(rect.left() + pad, rect.top() + pad), vec2(84.0, 60.0));
    if let Some(nid) = item.native_id.as_deref()
        && let Some(nt) = native
        && let Some(theme) = nt.store.find(nid)
    {
        crate::ui::theme_preview::paint_native(
            ui,
            thumb_rect,
            theme,
            if theme.builtin {
                0
            } else {
                nt.store.revision()
            },
            app_dark,
            fill,
        );
    } else {
        store::paint_preview_isolated(
            ui,
            palette,
            thumb_rect,
            item.preview.as_deref(),
            false,
            app_dark,
            fill,
        );
    }

    let right = rect.right() - pad;
    let btn_area = Rect::from_min_max(
        pos2(right - 88.0, rect.top() + pad),
        pos2(right, rect.bottom() - pad),
    );
    let mut act = ui.new_child(
        UiBuilder::new()
            .max_rect(btn_area)
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(("creator-theme-act", &item.key)),
    );
    let btn_label = if active { "Applied" } else { "Apply" };
    let tone = if active {
        store::ActionTone::Installed
    } else {
        store::ActionTone::Install
    };
    if store::store_action_btn(
        &mut act,
        palette,
        btn_label,
        &format!("{btn_label} {}", item.name),
        tone,
        active.then_some(Icon::Check),
    )
    .clicked()
    {
        if let Some(nid) = item.native_id.as_deref() {
            if nid == presets::DEFAULT_ID || active {
                out.push(Do::SetNativeTheme(None));
            } else {
                out.push(Do::SetNativeTheme(Some(nid.to_string())));
            }
        } else if let Some(u) = item.url.as_deref() {
            let tid = themes::identity(u);
            let installed = snapshot
                .themes
                .iter()
                .any(|th| themes::identity(&th.url) == tid);
            if active {
                out.push(Do::SetThemeEnabled(u.to_string(), false));
            } else {
                out.push(Do::ApplyTheme(
                    u.to_string(),
                    snapshot
                        .themes
                        .iter()
                        .filter(|th| th.enabled && themes::identity(&th.url) != tid)
                        .map(|th| th.url.clone())
                        .collect(),
                    installed,
                ));
            }
        }
    }

    let tx = thumb_rect.right() + 12.0;
    let tw = (btn_area.left() - tx - 8.0).max(60.0);
    let title = store::line(ui, &item.name, theme::semibold(13.5), palette.text, tw);
    let tr = Rect::from_min_size(pos2(tx, rect.top() + 16.0), title.size());
    ui.painter().galley(tr.min, title, palette.text);

    let mut facts: Vec<String> = Vec::new();
    if item.stars > 0 {
        facts.push(format!(
            "★ {}",
            store::count_text(locale, u64::from(item.stars))
        ));
    }
    if let Some(ts) = item.updated
        && let Some(age) = store::compact_age(now, ts)
    {
        facts.push(format!("Updated {age}"));
    }
    if facts.is_empty() && !item.description.is_empty() {
        facts.push(item.description.clone());
    }
    if !facts.is_empty() {
        let fl = facts.join(" · ");
        let fg = store::line(ui, &fl, theme::regular(11.5), palette.dim, tw);
        let fr = Rect::from_min_size(pos2(tx, tr.bottom() + 6.0), fg.size());
        if let Some(ts) = item.updated {
            ui.interact(
                fr,
                Id::new(("creator-theme-date", &item.key)),
                Sense::hover(),
            )
            .on_hover_text(store::exact_date_tooltip(now, ts));
        }
        ui.painter().galley(fr.min, fg, palette.dim);
    }
}

/// Renders the Store Plugin Detail slide-over drawer when a user clicks a
/// Store plugin card body.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_store_detail_drawer(
    ctx: &egui::Context,
    palette: &Palette,
    locale: Locale,
    snapshot: &LunaSnapshot,
    index: &Index,
    creators: &CreatorIndex,
    now: i64,
    page: &mut PageState,
    art: Option<&crate::images::ArtLoader>,
    higher_modal_open: bool,
    out: &mut Vec<Do>,
) {
    let Some(target_url) = page.drawer_store_plugin.clone() else {
        return;
    };
    let found = snapshot
        .stores
        .iter()
        .chain(snapshot.dev_store.iter())
        .find_map(|s| {
            s.plugins
                .iter()
                .find(|p| p.url == target_url)
                .map(|p| (s, p))
        });
    let Some((store_info, plugin)) = found else {
        page.drawer_store_plugin = None;
        return;
    };

    let (can_escape, popup_open) = can_handle_escape(ctx, higher_modal_open);
    if can_escape && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        page.drawer_store_plugin = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(drawer::DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
        return;
    }

    let pass_nr = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::new(drawer::DRAWER_OPEN_PASS_KEY), pass_nr));

    let scr = ctx.content_rect();
    let rect = slide_drawer_rect(ctx);
    let mut close_now = paint_scrim(
        ctx,
        palette,
        scr,
        rect,
        "luna-store-detail-scrim",
        popup_open,
    );
    let palette = &super::super::on_region::beside_page(palette);
    let mut open_creator_id: Option<AuthorId> = None;
    let mut open_settings_for: Option<String> = None;

    let raw_name = plugin.name.clone().unwrap_or_else(|| plugin.file.clone());
    let display_name = author::format_plugin_display_name(&raw_name);
    let desc = plugin
        .description
        .as_deref()
        .map(strip_html)
        .unwrap_or_default();
    let dates = index.dates(&plugin.url);
    let compat = crate::luna::compat_note(&plugin.url, plugin.name.as_deref());
    let repo = super::repo_link(&plugin.url).or_else(|| plugin.homepage.clone());
    let creator_id = creators.creator_for_plugin(&plugin.url, &raw_name).cloned();
    let installed = snapshot.plugins.iter().find(|i| {
        i.url == plugin.url
            || crate::luna::plugin_identity(&i.url) == crate::luna::plugin_identity(&plugin.url)
            || i.name == raw_name
    });
    let norm_url = crate::luna::normalize_plugin_url(installed.map_or(&plugin.url, |i| &i.url));
    let is_pending = page.store_pending.contains_key(&norm_url)
        || installed
            .is_some_and(|i| matches!(i.status, PluginStatus::Installing | PluginStatus::Loading));
    let now_s = ctx.input(|i| i.time);
    let seen_seq = snapshot.install_outcomes.last().map_or(0, |o| o.seq);
    let t = |s: &'static str| gettext(locale, s).into_owned();

    egui::Area::new(Id::new("luna-store-detail-drawer"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            ui.set_clip_rect(rect);
            paint_drawer_shell(ui, palette, scr, rect);
            let _ = ui.interact(
                rect,
                Id::new("luna-store-detail-block"),
                Sense::click_and_drag(),
            );

            let pad_x = 18.0;
            let content = Rect::from_min_max(
                pos2(rect.left() + pad_x, rect.top() + 14.0),
                pos2(rect.right() - pad_x, rect.bottom() - 14.0),
            );
            let inner_w = content.width().max(200.0);
            let footer_h = 46.0;
            let body_bottom = content.bottom() - footer_h;

            ui.scope_builder(
                UiBuilder::new().max_rect(Rect::from_min_max(
                    content.min,
                    pos2(content.right(), body_bottom),
                )),
                |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 8.0;

                    // Header: clean display name + version chip + X close.
                    ui.horizontal(|ui| {
                        let ver = plugin
                            .version
                            .as_deref()
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(|v| format!("v{}", v.trim_start_matches('v')));
                        let ver_w = ver.as_deref().map_or(0.0, |v| {
                            ui.painter()
                                .layout_no_wrap(
                                    v.to_string(),
                                    theme::medium(11.0),
                                    palette.secondary,
                                )
                                .size()
                                .x
                                + 20.0
                        });
                        let title_w = (inner_w - ver_w - 36.0).max(80.0);
                        let tg = store::line(
                            ui,
                            &display_name,
                            theme::bold(17.5),
                            palette.text,
                            title_w,
                        );
                        let (tr, _) = ui.allocate_exact_size(tg.size(), Sense::hover());
                        ui.painter().galley(tr.min, tg, palette.text);
                        if let Some(v) = ver {
                            let vg = ui.painter().layout_no_wrap(
                                v,
                                theme::medium(11.0),
                                palette.secondary,
                            );
                            let (vr, _) =
                                ui.allocate_exact_size(vg.size() + vec2(12.0, 4.0), Sense::hover());
                            ui.painter().rect_filled(vr, 6.0, palette.surface_hover);
                            ui.painter().galley(
                                pos2(vr.left() + 6.0, vr.top() + 2.0),
                                vg,
                                palette.secondary,
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::icon_button(
                                ui,
                                Icon::X,
                                18.0,
                                palette.secondary,
                                palette.text,
                                "Close",
                            )
                            .clicked()
                            {
                                close_now = true;
                            }
                        });
                    });

                    // Package slug when different from formatted display title.
                    if display_name != raw_name {
                        ui.label(
                            RichText::new(&raw_name)
                                .font(egui::FontId::monospace(11.5))
                                .color(palette.dim),
                        );
                    }

                    // Clickable author row with 20px round avatar -> Creator Profile.
                    if let Some(cid) = &creator_id {
                        let handle = creators
                            .display_handle_for(cid)
                            .or_else(|| plugin.author.as_deref().and_then(author::format_handle))
                            .unwrap_or_default();
                        if !handle.is_empty() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (av_r, _) =
                                    ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                                paint_author_avatar(
                                    ui,
                                    palette,
                                    av_r,
                                    creators.avatar_for(cid),
                                    &handle,
                                    matches!(cid, AuthorId::Builtin(_)),
                                    art,
                                );
                                let link = theme::link(
                                    ui,
                                    &handle,
                                    theme::medium(13.0),
                                    palette.secondary,
                                );
                                if link.on_hover_text("View creator profile").clicked() {
                                    open_creator_id = Some(cid.clone());
                                }
                            });
                        }
                    }

                    let (dr, _) = ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                    ui.painter().rect_filled(dr, 0.0, palette.hairline());

                    let scroll_h = (body_bottom - ui.cursor().top() - 6.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("luna-store-detail-scroll", &plugin.url))
                        .min_scrolled_height(scroll_h)
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width((inner_w - 8.0).max(160.0));
                            ui.spacing_mut().item_spacing.y = 12.0;

                            if let Some(note) = compat {
                                let tint = match note.level {
                                    crate::luna::Compat::NotSupported => palette.danger,
                                    crate::luna::Compat::PartlySupported => palette.warning,
                                    crate::luna::Compat::NeedsPermission => {
                                        super::ui_accent(palette)
                                    }
                                };
                                Frame::new()
                                    .fill(palette.surface.lerp_to_gamma(tint, 0.12))
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(12, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!(
                                                "{}: {}",
                                                note.level.label(locale),
                                                note.reason_in(locale)
                                            ))
                                            .font(theme::regular(12.0))
                                            .color(palette.text),
                                        );
                                    });
                            }

                            if !desc.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&desc)
                                            .font(theme::regular(13.5))
                                            .color(palette.text),
                                    )
                                    .wrap(),
                                );
                            }

                            // Clean tonal facts summary card.
                            Frame::new()
                                .fill(palette.surface)
                                .stroke(Stroke::new(1.0, palette.hairline()))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    if dates.stars > 0 {
                                        detail_fact_row(
                                            ui,
                                            palette,
                                            "Stars",
                                            &format!(
                                                "★ {}",
                                                store::count_text(locale, u64::from(dates.stars))
                                            ),
                                        );
                                    }
                                    if let Some(ts) = dates.updated {
                                        let tip = store::exact_date_tooltip(now, ts);
                                        detail_fact_row(
                                            ui,
                                            palette,
                                            "Updated",
                                            tip.trim_start_matches("Updated "),
                                        );
                                    }
                                    let store_label = store_info
                                        .name
                                        .clone()
                                        .unwrap_or_else(|| store::short_url_label(&store_info.url));
                                    detail_fact_row(ui, palette, "Store", &store_label);
                                    detail_fact_row(ui, palette, "Package", &raw_name);
                                });
                        });
                },
            );

            // Bottom-docked sticky action bar (mathematically guaranteed never to clip).
            let foot_rect =
                Rect::from_min_max(pos2(content.left(), body_bottom + 4.0), content.max);
            ui.scope_builder(UiBuilder::new().max_rect(foot_rect), |ui| {
                ui.set_width(inner_w);
                let (dr, _) = ui.allocate_exact_size(vec2(inner_w, 1.0), Sense::hover());
                ui.painter().rect_filled(dr, 0.0, palette.hairline());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if is_pending {
                        theme::spinner(ui, 14.0, palette.secondary);
                        caption(ui, "Installing...", palette.secondary);
                    } else if let Some(inst) = installed {
                        if inst.update_available
                            && !super::is_dev(inst)
                            && store::store_action_btn(
                                ui,
                                palette,
                                &t("Update"),
                                &t("Update {name}").replace("{name}", &display_name),
                                store::ActionTone::Accent,
                                None,
                            )
                            .clicked()
                        {
                            page.store_pending
                                .insert(norm_url.clone(), (seen_seq, now_s));
                            page.store_errors.remove(&norm_url);
                            out.push(Do::Update(inst.url.clone()));
                        }
                        if store::store_action_btn(
                            ui,
                            palette,
                            "Configure",
                            &format!("Configure {display_name}"),
                            store::ActionTone::Install,
                            Some(Icon::Settings),
                        )
                        .clicked()
                        {
                            open_settings_for = Some(inst.name.clone());
                        }
                        if store::store_action_btn(
                            ui,
                            palette,
                            "Uninstall",
                            &t("Uninstall {name}").replace("{name}", &inst.name),
                            store::ActionTone::Installed,
                            Some(Icon::Trash),
                        )
                        .clicked()
                        {
                            out.push(Do::Uninstall(inst.name.clone()));
                            close_now = true;
                        }
                    } else if store::store_action_btn(
                        ui,
                        palette,
                        &t("Install"),
                        &t("Install {name}").replace("{name}", &display_name),
                        store::ActionTone::Install,
                        None,
                    )
                    .clicked()
                    {
                        page.store_pending
                            .insert(norm_url.clone(), (seen_seq, now_s));
                        page.store_errors.remove(&norm_url);
                        out.push(Do::Install(plugin.url.clone()));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(link) = &repo
                            && creator_external_pill(ui, palette, "GitHub", link).clicked()
                        {
                            out.push(Do::OpenUrl(link.clone()));
                        }
                    });
                });
            });
        });

    if let Some(cid) = open_creator_id {
        open_creator(
            page,
            creators,
            cid,
            Some(CreatorReturn::StoreDetail(target_url)),
        );
        ctx.request_repaint();
    } else if let Some(name) = open_settings_for {
        page.drawer_store_plugin = None;
        page.drawer_plugin = Some(name);
        page.drawer_view = drawer::DrawerView::Settings;
        ctx.request_repaint();
    } else if close_now {
        page.drawer_store_plugin = None;
        ctx.data_mut(|d| d.remove::<u64>(Id::new(drawer::DRAWER_OPEN_PASS_KEY)));
        ctx.request_repaint();
    }
}

fn detail_fact_row(ui: &mut Ui, palette: &Palette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(key)
                .font(theme::medium(12.0))
                .color(palette.dim),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let g = store::line(
                ui,
                value,
                theme::regular(12.0),
                palette.secondary,
                (ui.available_width() - 8.0).max(80.0),
            );
            let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
            if g.elided {
                resp.on_hover_text(value);
            }
            ui.painter().galley(r.min, g, palette.secondary);
        });
    });
}
