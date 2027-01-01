//! The author of a plugin, store or theme as its package or manifest gives
//! it: a plain name, or `{ name, url, avatarUrl }` as TidaLuna packages write
//! it. Only `https` links are kept, and a picture only from GitHub.

use serde_json::Value;

/// An author as a package or manifest names them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Author {
    pub name: Option<String>,
    /// Where the author's name leads (`https` only).
    pub url: Option<String>,
    /// The author's profile picture (GitHub's only).
    pub avatar: Option<String>,
}

/// Canonical creator identity used to group plugins and themes without false
/// merges across multi-author stores.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AuthorId {
    Builtin(String),
    GitHub(String),
    GitHubUid(u64),
    Site(String),
    Name(String),
}

/// Metadata supplied when resolving a plugin, theme, or built-in item to its
/// canonical [`AuthorId`].
#[derive(Clone, Copy, Debug, Default)]
pub struct AuthorInput<'a> {
    pub name: Option<&'a str>,
    pub url: Option<&'a str>,
    pub avatar: Option<&'a str>,
    pub source_url: &'a str,
    pub package_name: Option<&'a str>,
    pub store_author: Option<&'a str>,
    pub store_is_multi_author: bool,
    pub is_plugin: bool,
    pub in_catalog: bool,
    pub builtin: bool,
}

/// Trims whitespace and any leading `@` prefixes from an author string.
pub fn clean_name(raw: &str) -> Option<String> {
    let s = raw.trim().trim_start_matches('@').trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Formats an author display label cleanly without ever producing `@@` or
/// awkwardly prefixing `@` onto multi-word names like `Nick Oates`.
pub fn format_handle(raw: &str) -> Option<String> {
    let clean = clean_name(raw)?;
    if clean.contains(' ') {
        Some(clean)
    } else {
        Some(format!("@{clean}"))
    }
}

/// The `author` of a package: a string, or an object with `name`, `url` and
/// `avatarUrl`.
pub fn parse(v: &Value) -> Author {
    match v {
        Value::String(s) => Author {
            name: clean_name(s),
            ..Author::default()
        },
        Value::Object(o) => {
            let text = |k: &str| o.get(k).and_then(Value::as_str);
            Author {
                name: text("name").and_then(clean_name),
                url: text("url").and_then(https_url),
                avatar: text("avatarUrl").and_then(avatar_url),
            }
        }
        _ => Author::default(),
    }
}

/// `s` as a link the app may open: `https`, a host, no credentials.
/// Repairs accidental repeated schemes such as `https://https://github.com/...`.
pub fn https_url(s: &str) -> Option<String> {
    let mut trimmed = s.trim();
    // `get`, not a slice: other than ASCII, byte 8 may be inside a letter.
    let starts = |s: &str, scheme: &str| {
        s.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    };
    if starts(trimmed, "https://") {
        loop {
            let rest = &trimmed[8..];
            if starts(rest, "https://") {
                trimmed = rest;
            } else if starts(rest, "http://") {
                let mut fixed = String::with_capacity(8 + rest.len() - 7);
                fixed.push_str("https://");
                fixed.push_str(&rest[7..]);
                return parse_strict_https(&fixed);
            } else {
                break;
            }
        }
    }
    parse_strict_https(trimmed)
}

fn parse_strict_https(s: &str) -> Option<String> {
    let u = url::Url::parse(s).ok()?;
    let host = u.host_str()?;
    // Reject single-word pseudo-hosts left behind by malformed inputs like `https://https`.
    if !host.contains('.') {
        return None;
    }
    (u.scheme() == "https" && u.username().is_empty()).then(|| u.to_string())
}

/// The size, in pixels, a profile picture is asked for: well above the
/// largest place it is drawn (48 points, on a screen of up to 2x).
const AVATAR_PX: &str = "80";

/// A profile picture link, kept only when it is on GitHub (`github.com` or
/// `avatars.githubusercontent.com`), so a package cannot make the app
/// contact another host. A link without a size (`s` or `size`) is asked for
/// a small one, whatever else its query holds.
pub fn avatar_url(s: &str) -> Option<String> {
    let mut u = url::Url::parse(&https_url(s)?).ok()?;
    let key = match u.host_str()? {
        "github.com" => "size",
        "avatars.githubusercontent.com" => "s",
        _ => return None,
    };
    // GitHub's own links end in `?v=4`, which is not a size: they would be
    // fetched at 460 pixels (280 KB for some) to draw 40 points.
    if !u.query_pairs().any(|(k, _)| k == "s" || k == "size") {
        u.query_pairs_mut().append_pair(key, AVATAR_PX);
    }
    Some(u.to_string())
}

/// The picture of a GitHub account by its login.
pub fn github_avatar(login: &str) -> String {
    format!("https://github.com/{login}.png?size={AVATAR_PX}")
}

/// Reserved top-level GitHub paths that are never user/org logins.
const RESERVED_GITHUB_PATHS: &[&str] = &[
    "about",
    "advisories",
    "apps",
    "codespaces",
    "collections",
    "copilot",
    "customer-stories",
    "enterprise",
    "events",
    "explore",
    "features",
    "gist",
    "issues",
    "join",
    "login",
    "marketplace",
    "new",
    "notifications",
    "organizations",
    "orgs",
    "packages",
    "pricing",
    "pulls",
    "readme",
    "search",
    "security",
    "settings",
    "site",
    "sponsors",
    "team",
    "topics",
    "trending",
    "u",
    "users",
];

/// Extracts `(login, is_profile_url)` from a `github.com`, `www.github.com`,
/// or `raw.githubusercontent.com` URL.
pub fn github_from_url(raw: &str) -> Option<(String, bool)> {
    let clean = https_url(raw)?;
    let u = url::Url::parse(&clean).ok()?;
    let host = u.host_str()?;
    let is_raw = host.eq_ignore_ascii_case("raw.githubusercontent.com");
    if !is_raw
        && !host.eq_ignore_ascii_case("github.com")
        && !host.eq_ignore_ascii_case("www.github.com")
    {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let login = *segs.first()?;
    if !valid_login(login)
        || RESERVED_GITHUB_PATHS
            .iter()
            .any(|r| r.eq_ignore_ascii_case(login))
    {
        return None;
    }
    let is_profile = !is_raw && segs.len() == 1;
    Some((login.to_string(), is_profile))
}

/// Extracts `(Option<login>, Option<uid>)` from a GitHub avatar URL.
pub fn github_from_avatar(raw: &str) -> (Option<String>, Option<u64>) {
    let Some(clean) = https_url(raw) else {
        return (None, None);
    };
    let Ok(u) = url::Url::parse(&clean) else {
        return (None, None);
    };
    let Some(host) = u.host_str() else {
        return (None, None);
    };
    let segs: Vec<&str> = u
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    if host.eq_ignore_ascii_case("avatars.githubusercontent.com") {
        if segs.len() >= 2 && segs[0] == "u" {
            return (None, segs[1].parse::<u64>().ok());
        }
        if let Some(first) = segs.first()
            && valid_login(first)
            && !RESERVED_GITHUB_PATHS
                .iter()
                .any(|r| r.eq_ignore_ascii_case(first))
        {
            return (Some((*first).to_string()), None);
        }
    } else if (host.eq_ignore_ascii_case("github.com")
        || host.eq_ignore_ascii_case("www.github.com"))
        && segs.len() == 1
        && let Some(login) = segs[0].strip_suffix(".png")
        && valid_login(login)
        && !RESERVED_GITHUB_PATHS
            .iter()
            .any(|r| r.eq_ignore_ascii_case(login))
    {
        return (Some(login.to_string()), None);
    }
    (None, None)
}

/// The GitHub login a profile link names (`https://github.com/<login>`).
pub fn github_login(url: &str) -> Option<String> {
    let (login, is_profile) = github_from_url(url)?;
    is_profile.then_some(login)
}

/// GitHub logins are letters, digits and hyphens.
pub fn valid_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Folds common Latin diacritics, lowercases, and strips spaces, `-`, `_`, `@`, `.`.
pub fn fold_login(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars().flat_map(char::to_lowercase) {
        if matches!(ch, ' ' | '-' | '_' | '@' | '.') {
            continue;
        }
        match ch {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' | 'ē' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ñ' => out.push('n'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'ý' | 'ÿ' => out.push('y'),
            'ś' | 'š' => out.push('s'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            'ł' => out.push('l'),
            'ß' => out.push_str("ss"),
            other => out.push(other),
        }
    }
    out
}

/// Whether an author's name is the GitHub account `login`: equal ignoring
/// case, Latin diacritics, spaces, `-`, `_`, `.` and `@`.
pub fn is_login(name: &str, login: &str) -> bool {
    let name = fold_login(name);
    !name.is_empty() && name == fold_login(login)
}

fn normalized_site_key(raw: &str) -> Option<String> {
    let clean = https_url(raw)?;
    let u = url::Url::parse(&clean).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = u.path().trim_end_matches('/').to_ascii_lowercase();
    if path.is_empty() {
        Some(host.to_string())
    } else {
        Some(format!("{host}{path}"))
    }
}

fn package_scope(pkg: &str) -> Option<&str> {
    let rest = pkg.trim().strip_prefix('@')?;
    let (scope, _) = rest.split_once('/')?;
    (!scope.is_empty() && !scope.chars().any(char::is_whitespace)).then_some(scope)
}

/// Strict 8-step zero-false-positive creator resolver.
pub fn resolve_author_id(input: &AuthorInput<'_>) -> Option<AuthorId> {
    if input.builtin {
        return Some(AuthorId::Builtin("tidalfast".into()));
    }
    let clean = input.name.and_then(clean_name);
    let clean_ref = clean.as_deref();
    let source_owner = github_from_url(input.source_url).map(|(owner, _)| owner);

    // 2. Explicit GitHub profile URL in `author_url`.
    if let Some(u) = input.url
        && let Some((login, is_profile)) = github_from_url(u)
    {
        if is_profile {
            return Some(AuthorId::GitHub(login.to_ascii_lowercase()));
        }
        // 3. GitHub repo URL in `author_url`: guarded against multi-author stores.
        let matches_name = clean_ref.is_none_or(|n| is_login(n, &login));
        let matches_single_store = input.is_plugin
            && !input.store_is_multi_author
            && source_owner
                .as_deref()
                .is_some_and(|o| o.eq_ignore_ascii_case(&login));
        if matches_name || matches_single_store {
            return Some(AuthorId::GitHub(login.to_ascii_lowercase()));
        }
    }

    // 4. Avatar-embedded GitHub login.
    let (av_login, av_uid) = input.avatar.map(github_from_avatar).unwrap_or((None, None));
    if let Some(login) = av_login
        && clean_ref.is_none_or(|n| is_login(n, &login))
    {
        return Some(AuthorId::GitHub(login.to_ascii_lowercase()));
    }

    // 5. Source URL GitHub owner (strictly guarded).
    if let Some(owner) = source_owner.as_deref() {
        if !input.is_plugin {
            if input.in_catalog {
                // Curated catalog themes belong to their catalog repository owner unless an
                // explicit non-matching GitHub author_url was handled in step 2.
                return Some(AuthorId::GitHub(owner.to_ascii_lowercase()));
            }
            if clean_ref.is_none_or(|n| is_login(n, owner)) {
                return Some(AuthorId::GitHub(owner.to_ascii_lowercase()));
            }
        } else {
            // 5a: Author name matches store owner login.
            if let Some(n) = clean_ref
                && is_login(n, owner)
            {
                return Some(AuthorId::GitHub(owner.to_ascii_lowercase()));
            }
            // 5b: Missing author in package.json, but `@scope/pkg` matches store owner.
            if clean_ref.is_none()
                && let Some(scope) = input.package_name.and_then(package_scope)
                && is_login(scope, owner)
            {
                return Some(AuthorId::GitHub(owner.to_ascii_lowercase()));
            }
            // 5c: Single-author store where store author matches plugin author and
            // owner/name share a >= 4-char folded prefix (e.g. vMohammad -> vMohammad24).
            if !input.store_is_multi_author
                && let (Some(n), Some(sa)) = (clean_ref, input.store_author.and_then(clean_name))
            {
                let fn_name = fold_login(n);
                let fn_store = fold_login(&sa);
                let fn_owner = fold_login(owner);
                let min_len = fn_name.len().min(fn_owner.len());
                if !fn_name.is_empty()
                    && fn_name == fn_store
                    && min_len >= 4
                    && (fn_owner.starts_with(&fn_name) || fn_name.starts_with(&fn_owner))
                {
                    return Some(AuthorId::GitHub(owner.to_ascii_lowercase()));
                }
            }
        }
    }

    // 6. Numeric GitHub UID from `author_avatar`.
    if let Some(uid) = av_uid {
        return Some(AuthorId::GitHubUid(uid));
    }

    // 7. Normalized non-GitHub `author_url`.
    if let Some(u) = input.url
        && let Some(site) = normalized_site_key(u)
    {
        return Some(AuthorId::Site(site));
    }

    // 8. Fallback normalized name.
    clean_ref
        .map(fold_login)
        .filter(|f| !f.is_empty())
        .map(AuthorId::Name)
}

/// Technical acronyms uppercased when formatting lowercase plugin slugs.
const UPPER_ACRONYMS: &[&str] = &[
    "2d", "3d", "ai", "api", "css", "dj", "eq", "hd", "hq", "id", "ip", "lp", "mpv", "os", "qr",
    "rpc", "sdk", "smtc", "tui", "tv", "ui", "url",
];

/// Formats a plugin's display title cleanly without changing its underlying
/// `package.json` identifier. Strips `@scope/` prefixes and title-cases
/// lowercase slugs while preserving intentional mixed-case brand names.
pub fn format_plugin_display_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let body = if let Some(rest) = trimmed.strip_prefix('@')
        && let Some((scope, pkg)) = rest.split_once('/')
        && !scope.is_empty()
        && !pkg.is_empty()
        && !scope.chars().any(char::is_whitespace)
    {
        pkg.trim()
    } else {
        trimmed
    };

    if body.chars().any(char::is_uppercase) {
        let mut chars = body.chars();
        if let Some(first) = chars.next()
            && first.is_ascii_lowercase()
            && !body.contains([' ', '-', '_'])
        {
            let mut out = String::with_capacity(body.len());
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
            return out;
        }
        return body.to_string();
    }

    let words: Vec<String> = body
        .split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            if UPPER_ACRONYMS.contains(&w) {
                w.to_ascii_uppercase()
            } else {
                let mut chars = w.chars();
                match chars.next() {
                    Some(c) => {
                        let mut s = String::with_capacity(w.len());
                        for u in c.to_uppercase() {
                            s.push(u);
                        }
                        s.push_str(chars.as_str());
                        s
                    }
                    None => String::new(),
                }
            }
        })
        .collect();
    if words.is_empty() {
        body.to_string()
    } else {
        words.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_name_and_format_handle_prevent_double_at_and_spaced_at() {
        assert_eq!(clean_name(" @JayTheXXVII ").as_deref(), Some("JayTheXXVII"));
        assert_eq!(clean_name("@@itzzexcel").as_deref(), Some("itzzexcel"));
        assert_eq!(clean_name("  @  "), None);
        assert_eq!(
            format_handle("@JayTheXXVII").as_deref(),
            Some("@JayTheXXVII")
        );
        assert_eq!(format_handle("visiuun").as_deref(), Some("@visiuun"));
        assert_eq!(format_handle("Nick Oates").as_deref(), Some("Nick Oates"));
        assert_eq!(format_handle("Rosé Pine").as_deref(), Some("Rosé Pine"));
    }

    #[test]
    fn https_url_repairs_double_scheme_and_rejects_plain_http() {
        assert_eq!(
            https_url("https://https://github.com/Henr1ES").as_deref(),
            Some("https://github.com/Henr1ES")
        );
        assert_eq!(
            https_url("https://http://github.com/Henr1ES").as_deref(),
            Some("https://github.com/Henr1ES")
        );
        assert_eq!(https_url("http://example.com"), None);
        assert_eq!(https_url("https://u:p@github.com/x"), None);
        assert_eq!(https_url("javascript:alert(1)"), None);
    }

    #[test]
    fn avatar_url_respects_both_s_and_size_params() {
        assert_eq!(
            avatar_url("https://avatars.githubusercontent.com/u/89498338?v=4&size=64").as_deref(),
            Some("https://avatars.githubusercontent.com/u/89498338?v=4&size=64")
        );
        assert_eq!(
            avatar_url("https://avatars.githubusercontent.com/u/1?v=4").as_deref(),
            Some("https://avatars.githubusercontent.com/u/1?v=4&s=80")
        );
        assert_eq!(
            avatar_url("https://github.com/visiuun.png").as_deref(),
            Some("https://github.com/visiuun.png?size=80")
        );
    }

    #[test]
    fn fold_login_and_is_login_handle_diacritics() {
        assert!(is_login("Rosé Pine", "rose-pine"));
        assert!(is_login("Aya_ZZZ zzz", "aya-zzz-zzz"));
        assert!(is_login("@Inrixia", "inrixia"));
        assert!(!is_login("Nick Oates", "Inrixia"));
    }

    #[test]
    fn github_from_url_and_avatar_extract_logins_and_uids() {
        assert_eq!(
            github_from_url("https://github.com/visiuun"),
            Some(("visiuun".into(), true))
        );
        assert_eq!(
            github_from_url("https://github.com/visiuun/tidaluna-plugins"),
            Some(("visiuun".into(), false))
        );
        assert_eq!(
            github_from_url("https://https://github.com/Henr1ES"),
            Some(("Henr1ES".into(), true))
        );
        assert_eq!(github_from_url("https://github.com/orgs/tidal"), None);
        assert_eq!(
            github_from_avatar("https://avatars.githubusercontent.com/u/62218284?v=4"),
            (None, Some(62218284))
        );
        assert_eq!(
            github_from_avatar("https://github.com/visiuun.png?size=80"),
            (Some("visiuun".into()), None)
        );
    }

    #[test]
    fn resolve_author_id_zero_false_positives_across_edge_cases() {
        // Multi-author store: Nick Oates in Inrixia's store MUST NOT merge into Inrixia.
        let nick_plain = resolve_author_id(&AuthorInput {
            name: Some("Nick Oates"),
            source_url: "https://github.com/Inrixia/luna-plugins/releases/download/latest/CoverTheme",
            is_plugin: true,
            store_author: Some("Inrixia"),
            store_is_multi_author: true,
            ..Default::default()
        });
        assert_eq!(nick_plain, Some(AuthorId::Name("nickoates".into())));

        // Nick Oates with explicit GitHub profile URL resolves to n1ckoates.
        let nick_gh = resolve_author_id(&AuthorInput {
            name: Some("Nick Oates"),
            url: Some("https://github.com/n1ckoates"),
            source_url: "https://github.com/Inrixia/luna-plugins/releases/download/latest/CoverTheme",
            is_plugin: true,
            store_author: Some("Inrixia"),
            store_is_multi_author: true,
            ..Default::default()
        });
        assert_eq!(nick_gh, Some(AuthorId::GitHub("n1ckoates".into())));

        // Repo URL author_url (visiuun) resolves cleanly to visiuun.
        let visiuun = resolve_author_id(&AuthorInput {
            name: Some("visiuun"),
            url: Some("https://github.com/visiuun/tidaluna-plugins"),
            source_url: "https://github.com/visiuun/tidaluna-plugins/releases/download/latest/true-taste",
            is_plugin: true,
            store_author: Some("visiuun"),
            store_is_multi_author: false,
            ..Default::default()
        });
        assert_eq!(visiuun, Some(AuthorId::GitHub("visiuun".into())));

        // Double-scheme URL (@Henr1ES/LangRomanizer).
        let henries = resolve_author_id(&AuthorInput {
            name: Some("Henr1ES"),
            url: Some("https://https://github.com/Henr1ES"),
            source_url: "https://github.com/Henr1ES/luna-plugins/releases/download/latest/lang",
            is_plugin: true,
            ..Default::default()
        });
        assert_eq!(henries, Some(AuthorId::GitHub("henr1es".into())));

        // Missing author in package.json recovered from matching @scope/pkg + store owner.
        let minseok = resolve_author_id(&AuthorInput {
            name: None,
            package_name: Some("@minseokk7/korean-translation"),
            source_url: "https://github.com/minseokk7/luna-plugins/releases/download/latest/kr",
            is_plugin: true,
            ..Default::default()
        });
        assert_eq!(minseok, Some(AuthorId::GitHub("minseokk7".into())));

        // vMohammad -> vMohammad24 via single-author store prefix rule (5c).
        let vmohammad = resolve_author_id(&AuthorInput {
            name: Some("vMohammad"),
            url: Some("https://vmohammad.dev"),
            avatar: Some("https://avatars.githubusercontent.com/u/62218284?v=4"),
            source_url: "https://github.com/vMohammad24/luna-plugins/releases/download/latest/p",
            is_plugin: true,
            store_author: Some("vMohammad"),
            store_is_multi_author: false,
            ..Default::default()
        });
        assert_eq!(vmohammad, Some(AuthorId::GitHub("vmohammad24".into())));

        // Non-catalog theme hosted in Inrixia's repo by Nick Oates stays unlinked.
        let cover_css = resolve_author_id(&AuthorInput {
            name: Some("Nick Oates"),
            source_url: "https://raw.githubusercontent.com/Inrixia/TidaLuna-Plugins/HEAD/cover.css",
            is_plugin: false,
            in_catalog: false,
            ..Default::default()
        });
        assert_eq!(cover_css, Some(AuthorId::Name("nickoates".into())));

        // Curated catalog theme unifies Interstellar_1 into InterstellarOne.
        let tidal_light = resolve_author_id(&AuthorInput {
            name: Some("Interstellar_1"),
            source_url: "https://raw.githubusercontent.com/InterstellarOne/Tidal-Light/HEAD/theme.css",
            is_plugin: false,
            in_catalog: true,
            ..Default::default()
        });
        assert_eq!(
            tidal_light,
            Some(AuthorId::GitHub("interstellarone".into()))
        );

        // Built-in theme resolves to Builtin("tidalfast").
        let builtin = resolve_author_id(&AuthorInput {
            name: Some("Tidalfast"),
            builtin: true,
            ..Default::default()
        });
        assert_eq!(builtin, Some(AuthorId::Builtin("tidalfast".into())));
    }

    #[test]
    fn format_plugin_display_name_handles_scopes_acronyms_and_brands() {
        assert_eq!(
            format_plugin_display_name("@visiuun/true-taste"),
            "True Taste"
        );
        assert_eq!(
            format_plugin_display_name("@visiuun/immersive-bloom"),
            "Immersive Bloom"
        );
        assert_eq!(
            format_plugin_display_name("@jxnxsdev/total-play-time"),
            "Total Play Time"
        );
        assert_eq!(format_plugin_display_name("@akasiek/LuckyLP"), "LuckyLP");
        assert_eq!(format_plugin_display_name("DiscordRPC"), "DiscordRPC");
        assert_eq!(format_plugin_display_name("TIDALIFY"), "TIDALIFY");
        assert_eq!(format_plugin_display_name("RealMAX"), "RealMAX");
        assert_eq!(
            format_plugin_display_name("betterFullscreen"),
            "BetterFullscreen"
        );
        assert_eq!(
            format_plugin_display_name("quickExclusiveMode"),
            "QuickExclusiveMode"
        );
        assert_eq!(format_plugin_display_name("@user/3d-cover"), "3D Cover");
        assert_eq!(format_plugin_display_name("@user/dj"), "DJ");
        assert_eq!(format_plugin_display_name("@user/qr-share"), "QR Share");
        assert_eq!(format_plugin_display_name("@user/lunatic-ui"), "Lunatic UI");
        assert_eq!(format_plugin_display_name("@otomir23/oneko"), "Oneko");
    }

    #[test]
    fn a_link_with_other_than_ascii_text_is_no_link_and_no_crash() {
        assert_eq!(https_url("GitHub\u{306e}\u{30da}\u{30fc}\u{30b8}"), None);
        assert_eq!(https_url("https://abcdefg\u{e9}"), None);
        let a = parse(&serde_json::json!({ "name": "x", "url": "GitHub\u{306e}" }));
        assert_eq!((a.name.as_deref(), a.url), (Some("x"), None));
    }
}
