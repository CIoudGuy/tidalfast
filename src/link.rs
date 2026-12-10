//! TIDAL links as they arrive from outside: the desktop's URL handler, the
//! command line, and a second launch handing one to the running instance.
//!
//! Every shape TIDAL hands out comes back as the one canonical URI,
//! `tidal:<kind>:<id>` or `tidal:search:<encoded query>`, or nothing when it
//! is not something the app can open.

/// Resource pages. Search links carry text instead of a resource id.
const KINDS: [&str; 9] = [
    "track",
    "album",
    "artist",
    "playlist",
    "mix",
    "upload",
    "video",
    "user",
    "albumcredits",
];

const COLLECTION_SECTIONS: [&str; 9] = [
    "tracks",
    "albums",
    "artists",
    "playlists",
    "mixes",
    "videos",
    "downloaded",
    "save-for-later",
    "purchases",
];

/// The canonical form of a context URI reported as playing. TIDAL contexts
/// already have the one shape; this keeps call sites that compare contexts
/// strict.
pub fn canonical_context_uri(uri: &str) -> String {
    uri.to_owned()
}

/// The longest `tidaluna:` link handed to plugins. An OAuth redirect carries a
/// code and a state, a few hundred bytes; this leaves room and stops a
/// runaway link from filling the control channel or a plugin's memory.
pub const PLUGIN_LINK_MAX: usize = 2048;

const PLUGIN_SCHEME: &str = "tidaluna://";

/// Whether `text` is a `tidaluna://` link (the scheme in any case, as URL
/// schemes are case-insensitive), whatever follows it.
pub fn is_plugin_link(text: &str) -> bool {
    text.trim()
        .get(..PLUGIN_SCHEME.len())
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case(PLUGIN_SCHEME))
}

/// A `tidaluna://` link for plugins (TidaLuna's own scheme: a plugin
/// waits on `tidaLuna://login-callback?code=...` after an
/// OAuth sign-in), exactly as it arrived, or `None` when it is something
/// else, empty after the scheme, longer than [`PLUGIN_LINK_MAX`], or holds a
/// space or control character. It is never a TIDAL link, and its query
/// (which can carry a sign-in code) must stay out of every log.
pub fn plugin_link(text: &str) -> Option<String> {
    let text = text.trim();
    let valid = is_plugin_link(text)
        && text.len() > PLUGIN_SCHEME.len()
        && text.len() <= PLUGIN_LINK_MAX
        && !text.chars().any(|c| c.is_control() || c.is_whitespace());
    valid.then(|| text.to_owned())
}

/// The canonical `tidal:<kind>:<id>` behind `text`, or `None` when it is not
/// a link to a track, album, artist, playlist, mix, or search.
///
/// Accepted: `tidal:track:ID`, `tidal://track/ID`, `tidal://browse/track/ID`,
/// `https://tidal.com/browse/track/ID`, `https://tidal.com/track/ID`,
/// `https://tidal.com/upload/ID` (a release of the account's own Upload page),
/// `https://listen.tidal.com/track/ID`, each with or without a query string,
/// and `…/album/ID/track/ID`, which is the track.
pub fn parse(text: &str) -> Option<String> {
    if let Some(query) = search_query(text) {
        return Some(format!(
            "tidal:search:{}",
            percent_encoding::utf8_percent_encode(&query, percent_encoding::NON_ALPHANUMERIC)
        ));
    }
    let text = text.trim();
    let mut segments: Vec<&str> =
        if let Some(rest) = strip_prefix_ignore_ascii_case(text, "tidal://") {
            let mut segments = path_segments(rest);
            if segments.first().is_some_and(|host| is_web_host(host)) {
                segments.remove(0);
            }
            segments
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(text, "tidal:") {
            rest.split(':').filter(|part| !part.is_empty()).collect()
        } else {
            let rest = strip_prefix_ignore_ascii_case(text, "https://")
                .or_else(|| strip_prefix_ignore_ascii_case(text, "http://"))?;
            let mut segments = path_segments(rest);
            if !segments.first().is_some_and(|host| is_web_host(host)) {
                return None;
            }
            segments.remove(0);
            segments
        };
    // tidal.com/browse/track/ID
    if segments
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case("browse"))
    {
        segments.remove(0);
    }
    // listen.tidal.com/album/ID/track/ID names the track.
    if segments.len() >= 4 && segments[2].eq_ignore_ascii_case("track") {
        segments.drain(..2);
    }
    if let Some(extended) = parse_extended_segments(&segments) {
        return Some(extended);
    }
    let [kind, id, ..] = segments.as_slice() else {
        return None;
    };
    let kind = kind.to_ascii_lowercase();
    if !KINDS.contains(&kind.as_str()) || !is_id(id) {
        return None;
    }
    Some(format!("tidal:{kind}:{id}"))
}

/// Parses extended TIDAL routes: stations/radio, album credits, Explore, Feed,
/// My Collection subpages, `/view/pages/*` shelves, and artist sub-sections.
fn parse_extended_segments(segments: &[&str]) -> Option<String> {
    let first = segments.first()?.to_ascii_lowercase();
    match first.as_str() {
        "station" | "radio" => {
            if segments.len() >= 3 {
                let seed_kind = segments[1].to_ascii_lowercase();
                let seed_id = segments[2];
                if matches!(
                    seed_kind.as_str(),
                    "track" | "album" | "artist" | "playlist"
                ) && is_id(seed_id)
                {
                    return Some(format!("tidal:station:{seed_kind}:{seed_id}"));
                }
            }
            None
        }
        "album" if segments.len() >= 3 && segments[2].eq_ignore_ascii_case("credits") => {
            let id = segments[1];
            is_id(id).then(|| format!("tidal:albumcredits:{id}"))
        }
        "explore" if segments.len() == 1 => Some("tidal:page:explore".into()),
        "feed" if segments.len() == 1 => Some("tidal:page:feed".into()),
        "page" if segments.len() == 2 => {
            let page = segments[1].to_ascii_lowercase();
            matches!(page.as_str(), "explore" | "feed").then(|| format!("tidal:page:{page}"))
        }
        "my-collection" | "collection" => {
            let section = segments
                .get(1)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_else(|| "tracks".into());
            COLLECTION_SECTIONS
                .contains(&section.as_str())
                .then(|| format!("tidal:collection:{section}"))
        }
        "view" if segments.len() >= 3 && segments[1].eq_ignore_ascii_case("pages") => {
            let rest = &segments[2..];
            if rest.len() <= 4 && rest.iter().all(|seg| is_path_segment(seg)) {
                return Some(format!("tidal:shelf:pages/{}", rest.join("/")));
            }
            None
        }
        "shelf" if segments.len() >= 2 => {
            let rest = segments[1..].join("/");
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() >= 2
                && parts.len() <= 5
                && parts[0].eq_ignore_ascii_case("pages")
                && parts[1..].iter().all(|seg| is_path_segment(seg))
            {
                return Some(format!("tidal:shelf:pages/{}", parts[1..].join("/")));
            }
            None
        }
        "toptracks" if segments.len() == 2 && is_id(segments[1]) => {
            Some(format!("tidal:toptracks:{}", segments[1]))
        }
        "artistsection" if segments.len() == 3 && is_id(segments[1]) => {
            let section = normalize_artist_section(segments[2])?;
            Some(format!("tidal:artistsection:{}:{section}", segments[1]))
        }
        "artist" if segments.len() >= 3 && is_id(segments[1]) => {
            let id = segments[1];
            let sub = segments[2].to_ascii_lowercase();
            if matches!(sub.as_str(), "top-tracks" | "toptracks") {
                return Some(format!("tidal:toptracks:{id}"));
            }
            let section = normalize_artist_section(&sub)?;
            Some(format!("tidal:artistsection:{id}:{section}"))
        }
        _ => None,
    }
}

fn normalize_artist_section(segment: &str) -> Option<&'static str> {
    match segment.to_ascii_lowercase().as_str() {
        "albums" => Some("albums"),
        "singles" | "eps-singles" | "eps" => Some("singles"),
        "compilations" => Some("compilations"),
        "live-albums" | "live" => Some("live-albums"),
        "appears-on" => Some("appears-on"),
        "videos" => Some("videos"),
        "related" | "similar-artists" => Some("related"),
        "playlists" => Some("playlists"),
        "credits" => Some("credits"),
        _ => None,
    }
}

fn is_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 64
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Decodes a search link once: `tidal:search:<encoded>`, or a web search
/// address with its words in `q=` (`listen.tidal.com/search?q=…`) or in the
/// path (`tidal.com/search/…`). A path's `+` is literal, not a form-encoded
/// space. Canonical links encode the whole query so delimiters and Unicode
/// survive command-line, D-Bus, Apple Event and line-based socket delivery.
pub fn search_query(text: &str) -> Option<String> {
    let text = text.trim();
    let encoded = if let Some(rest) = strip_prefix_ignore_ascii_case(text, "tidal:")
        && !rest.starts_with("//")
    {
        let (kind, query) = rest.split_once(':')?;
        if !kind.eq_ignore_ascii_case("search") {
            return None;
        }
        query.to_owned()
    } else {
        let address = if let Some(rest) = strip_prefix_ignore_ascii_case(text, "tidal://") {
            match rest.split_once('/') {
                Some((host, path)) if is_web_host(host) => path,
                _ => rest,
            }
        } else {
            let rest = strip_prefix_ignore_ascii_case(text, "https://")
                .or_else(|| strip_prefix_ignore_ascii_case(text, "http://"))?;
            let (host, path) = rest.split_once('/')?;
            if !is_web_host(host) {
                return None;
            }
            path
        };
        let path_end = address.find(['?', '#']).unwrap_or(address.len());
        let path = &address[..path_end];
        let path = strip_prefix_ignore_ascii_case(path, "browse/")
            .unwrap_or(path)
            .trim_end_matches('/');
        let (kind, rest) = path.split_once('/').unwrap_or((path, ""));
        if !kind.eq_ignore_ascii_case("search") {
            return None;
        }
        let from_query = address[path_end..]
            .trim_start_matches('?')
            .split(['&', '#'])
            .find_map(|pair| pair.strip_prefix("q="))
            .map(|query| query.replace('+', " "));
        // `search/tracks?q=...` names a filter, not the words.
        from_query.unwrap_or_else(|| rest.to_owned())
    };
    let query = percent_encoding::percent_decode_str(&encoded)
        .decode_utf8()
        .ok()?;
    (!query.chars().any(char::is_control)).then(|| query.into_owned())
}

/// Strips `prefix` from `text` comparing ASCII characters case-insensitively.
fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// The path of a web address split at slashes, its query and fragment
/// dropped, empty segments (a trailing slash) with them.
fn path_segments(rest: &str) -> Vec<&str> {
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest[..end]
        .split('/')
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_web_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "tidal.com" | "www.tidal.com" | "listen.tidal.com" | "desktop.tidal.com"
    )
}

/// TIDAL ids are numbers (tracks, albums, artists), UUIDs (playlists) or
/// alphanumeric strings (mixes); anything else on a link is not one.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tidaluna_link_is_for_plugins_and_never_a_tidal_link() {
        let callback = "tidaLuna://login-callback?code=abc&state=xyz";
        assert_eq!(plugin_link(callback).as_deref(), Some(callback));
        assert_eq!(
            plugin_link("  TIDALUNA://login-callback?code=1\n").as_deref(),
            Some("TIDALUNA://login-callback?code=1")
        );
        assert!(is_plugin_link(callback));
        assert!(parse(callback).is_none());
        for bad in [
            "tidaluna://",
            "tidaluna:login-callback",
            "tidal://login-callback",
            "https://tidaluna.example/login-callback",
            "tidaluna://a b",
            "tidaluna://a\nb",
            "",
        ] {
            assert!(plugin_link(bad).is_none(), "{bad:?}");
        }
        let long = format!("tidaluna://x?code={}", "a".repeat(PLUGIN_LINK_MAX));
        assert!(plugin_link(&long).is_none());
        // A multi-byte character across the scheme's length does not panic.
        assert!(!is_plugin_link("tidalun\u{e9}\u{e9}\u{e9}"));
    }

    /// Every shape TIDAL's apps and site hand out lands on the one URI the
    /// app navigates by.
    #[test]
    fn every_link_shape_becomes_the_one_uri() {
        for (link, uri) in [
            ("tidal:track:77646170", "tidal:track:77646170"),
            ("tidal://track/77646170", "tidal:track:77646170"),
            ("tidal://browse/album/77646168", "tidal:album:77646168"),
            (
                "https://tidal.com/browse/track/77646170?u",
                "tidal:track:77646170",
            ),
            ("https://tidal.com/track/77646170", "tidal:track:77646170"),
            (
                "https://listen.tidal.com/album/77646168/track/77646170",
                "tidal:track:77646170",
            ),
            ("https://listen.tidal.com/artist/3346", "tidal:artist:3346"),
            (
                "https://tidal.com/browse/playlist/0e5f6c2a-1b2c-4d3e-9f40-123456789abc",
                "tidal:playlist:0e5f6c2a-1b2c-4d3e-9f40-123456789abc",
            ),
            (
                "https://listen.tidal.com/mix/0123456789abcdef0123456789abcd",
                "tidal:mix:0123456789abcdef0123456789abcd",
            ),
            ("  tidal:album:77646168\n", "tidal:album:77646168"),
            (
                "https://tidal.com/upload/12345678-90ab-4cde-8f01-234567890abc",
                "tidal:upload:12345678-90ab-4cde-8f01-234567890abc",
            ),
            ("tidal:video:441699021", "tidal:video:441699021"),
            ("https://tidal.com/video/441699021", "tidal:video:441699021"),
            (
                "https://tidal.com/browse/video/441699021",
                "tidal:video:441699021",
            ),
            ("tidal:user:12345", "tidal:user:12345"),
            ("https://tidal.com/user/12345", "tidal:user:12345"),
            ("https://listen.tidal.com/user/12345", "tidal:user:12345"),
        ] {
            assert_eq!(parse(link).as_deref(), Some(uri), "{link}");
        }
    }

    #[test]
    fn other_links_are_refused() {
        for link in [
            "",
            "tidal:track:",
            "tidal:track:12 34",
            "https://example.com/browse/track/1",
            "https://example.com/track/4uLU6hMCjMI75M1A2tKUQC",
            "other:track:4uLU6hMCjMI75M1A2tKUQC",
            "https://tidal.com/",
            "https://tidal.com/browse/track/1;rm",
        ] {
            assert!(parse(link).is_none(), "{link}");
        }
    }

    #[test]
    fn search_links_keep_their_words() {
        assert_eq!(
            search_query("https://listen.tidal.com/search?q=daft+punk").as_deref(),
            Some("daft punk")
        );
        assert_eq!(
            search_query("https://tidal.com/search/%E6%9D%B1%E4%BA%AC").as_deref(),
            Some("東京")
        );
        assert_eq!(
            parse("https://listen.tidal.com/search/tracks?q=a%26b").as_deref(),
            Some("tidal:search:a%26b")
        );
        let canonical = parse("tidal:search:what%20a%20day").unwrap();
        assert_eq!(search_query(&canonical).as_deref(), Some("what a day"));
        // A bare search page clears the search.
        assert_eq!(
            search_query("https://listen.tidal.com/search").as_deref(),
            Some("")
        );
        assert!(search_query("tidal:search:a%0Ab").is_none());
    }

    #[test]
    fn contexts_compare_as_they_are() {
        assert_eq!(
            canonical_context_uri("tidal:playlist:abc"),
            "tidal:playlist:abc"
        );
    }

    #[test]
    fn schemes_and_browse_prefix_are_ascii_case_insensitive() {
        for (link, uri) in [
            ("TIDAL://track/77646170", "tidal:track:77646170"),
            ("Tidal://BROWSE/album/77646168", "tidal:album:77646168"),
            ("TIDAL:track:77646170", "tidal:track:77646170"),
            (
                "HTTPS://TIDAL.COM/BROWSE/track/77646170",
                "tidal:track:77646170",
            ),
            (
                "HTTP://LISTEN.TIDAL.COM/video/441699021",
                "tidal:video:441699021",
            ),
            (
                "HTTPS://tidal.com/BROWSE/search?q=daft+punk",
                "tidal:search:daft%20punk",
            ),
            (
                "HTTP://listen.tidal.com/Browse/search/daft%20punk",
                "tidal:search:daft%20punk",
            ),
            (
                "TIDAL://BROWSE/search/daft%20punk",
                "tidal:search:daft%20punk",
            ),
            ("TIDAL:SEARCH:daft%20punk", "tidal:search:daft%20punk"),
        ] {
            assert_eq!(parse(link).as_deref(), Some(uri), "{link}");
        }
        assert_eq!(
            search_query("HTTPS://tidal.com/BROWSE/search?q=hello+world").as_deref(),
            Some("hello world")
        );
        // A multi-byte character across a scheme boundary does not panic.
        assert!(parse("t\u{e9}dal://track/1").is_none());
    }

    #[test]
    fn extended_routes_parse_to_canonical_uris() {
        for (link, uri) in [
            (
                "tidal:station:track:77646170",
                "tidal:station:track:77646170",
            ),
            (
                "https://listen.tidal.com/station/artist/3346",
                "tidal:station:artist:3346",
            ),
            (
                "https://tidal.com/album/77646168/credits",
                "tidal:albumcredits:77646168",
            ),
            (
                "https://listen.tidal.com/browse/album/77646168/credits",
                "tidal:albumcredits:77646168",
            ),
            ("https://listen.tidal.com/explore", "tidal:page:explore"),
            ("tidal://explore", "tidal:page:explore"),
            ("https://listen.tidal.com/feed", "tidal:page:feed"),
            (
                "https://listen.tidal.com/my-collection/albums",
                "tidal:collection:albums",
            ),
            (
                "https://listen.tidal.com/my-collection/save-for-later",
                "tidal:collection:save-for-later",
            ),
            (
                "https://listen.tidal.com/my-collection",
                "tidal:collection:tracks",
            ),
            (
                "https://listen.tidal.com/view/pages/genre_pop",
                "tidal:shelf:pages/genre_pop",
            ),
            (
                "tidal://view/pages/new_arrivals",
                "tidal:shelf:pages/new_arrivals",
            ),
            (
                "https://listen.tidal.com/artist/3346/credits",
                "tidal:artistsection:3346:credits",
            ),
            (
                "https://listen.tidal.com/artist/3346/top-tracks",
                "tidal:toptracks:3346",
            ),
            (
                "https://tidal.com/artist/3346/live-albums",
                "tidal:artistsection:3346:live-albums",
            ),
        ] {
            assert_eq!(parse(link).as_deref(), Some(uri), "{link}");
        }
        assert!(parse("https://listen.tidal.com/view/pages/../secret").is_none());
        assert!(parse("https://listen.tidal.com/my-collection/unknown").is_none());
        assert!(parse("https://listen.tidal.com/station/mix/123").is_none());
    }
}
