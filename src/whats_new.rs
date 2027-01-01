//! The release notes shipped inside the app, for the What's new page and the
//! update popup. `build.rs` embeds `packaging/release-notes/v*.md`.

use std::sync::OnceLock;

use crate::settings::UpdateChannel;
use crate::updates::Semver;

include!(concat!(env!("OUT_DIR"), "/release_notes.rs"));

/// Semantic category derived from a release-notes section heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Performance,
    New,
    Improved,
    Fixed,
    Changed,
    Other,
}

impl Category {
    pub fn from_heading(heading: &str) -> Self {
        let normalized = heading.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "performance" | "speed" | "optimization" | "optimizations" => Self::Performance,
            "new" | "added" | "features" | "highlights" | "what's new" => Self::New,
            "improved" | "improvements" | "enhanced" | "enhancements" | "polish" => Self::Improved,
            "fixed" | "fixes" | "bug fixes" | "bugfixes" => Self::Fixed,
            "changed" | "changes" | "breaking" | "security" | "removed" | "deprecated" => {
                Self::Changed
            }
            _ if normalized.contains("perf") => Self::Performance,
            _ if normalized.contains("fix") => Self::Fixed,
            _ if normalized.contains("new") || normalized.contains("add") => Self::New,
            _ if normalized.contains("improv") => Self::Improved,
            _ if normalized.contains("chang") || normalized.contains("secur") => Self::Changed,
            _ => Self::Other,
        }
    }
}

/// Visual role of a parsed inline span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpanKind {
    #[default]
    Plain,
    Link,
    PrRef,
    UserMention,
    CompareLink,
}

/// A run of text inside a line of release notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// The address this run opens when clicked.
    pub link: Option<String>,
    pub kind: SpanKind,
}

/// One block of release notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A section line such as **New** or **Fixed**, or a `#` heading.
    Heading(String),
    Paragraph(Vec<Span>),
    Bullet(Vec<Span>),
    SubBullet(Vec<Span>),
}

/// One release and its notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub version: String,
    /// `YYYY-MM-DD`, from the Flatpak metainfo.
    pub date: Option<String>,
    pub blocks: Vec<Block>,
}

/// Notes parsed from Markdown, without the affiliation line (the release
/// notes on GitHub keep it; the app does not show it).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub blocks: Vec<Block>,
    /// The line saying the project is not affiliated with TIDAL, if present.
    pub footer: Option<String>,
}

/// Cached embedded releases, newest first, parsed once per process.
pub fn all_entries() -> &'static [Entry] {
    static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();
    ENTRIES
        .get_or_init(|| {
            let mut found: Vec<(Semver, Entry)> = RELEASE_NOTES
                .iter()
                .filter_map(|(version, notes)| {
                    Some((
                        Semver::parse(version)?,
                        Entry {
                            version: (*version).to_string(),
                            date: RELEASE_DATES
                                .iter()
                                .find(|(found, _)| found == version)
                                .map(|(_, date)| (*date).to_string()),
                            blocks: parse(notes).blocks,
                        },
                    ))
                })
                .collect();
            found.sort_by(|a, b| b.0.cmp(&a.0));
            found.into_iter().map(|(_, entry)| entry).collect()
        })
        .as_slice()
}

/// Every embedded release, newest first.
pub fn entries() -> Vec<Entry> {
    all_entries().to_vec()
}

/// The releases a person missed: those after `since` up to the running
/// version, newest first. Without `since`, every release.
pub fn entries_since(since: Option<&str>) -> Vec<Entry> {
    missed(entries(), since, env!("CARGO_PKG_VERSION"))
}

/// Whether a release on `release_ch` belongs in a user's `selected` update
/// channel feed: Stable sees only Stable, Beta sees Beta + Stable, and Dev
/// sees Dev + Beta + Stable.
pub fn channel_allows(release_ch: UpdateChannel, selected: UpdateChannel) -> bool {
    match selected {
        UpdateChannel::Stable => release_ch == UpdateChannel::Stable,
        UpdateChannel::Beta => matches!(release_ch, UpdateChannel::Stable | UpdateChannel::Beta),
        UpdateChannel::Dev => true,
    }
}

/// Borrowed slice view of embedded releases filtered by `since` and the user's
/// active update channel so Stable users never see Beta/Dev entries and Beta
/// users never see Dev entries.
pub fn entries_for_channel(since: Option<&str>, channel: UpdateChannel) -> Vec<&'static Entry> {
    let current = Semver::parse(env!("CARGO_PKG_VERSION"));
    let since_ver = since.and_then(Semver::parse);
    all_entries()
        .iter()
        .filter(|entry| {
            let version = Semver::parse(&entry.version);
            since_ver
                .as_ref()
                .is_none_or(|s| version.as_ref() > Some(s))
                && (since_ver.is_none() || current.is_none() || version <= current)
                && channel_allows(release_channel(&entry.version), channel)
        })
        .collect()
}

/// Borrowed slice view of embedded releases filtered by `since` and prerelease
/// visibility without cloning or re-parsing on every frame.
#[allow(dead_code)]
pub fn entries_for_view(since: Option<&str>, include_prereleases: bool) -> Vec<&'static Entry> {
    entries_for_channel(
        since,
        if include_prereleases {
            UpdateChannel::Dev
        } else {
            UpdateChannel::Stable
        },
    )
}

/// Best-fit update channel badge for a version string.
pub fn release_channel(version: &str) -> UpdateChannel {
    let Some((_, pre)) = version.split_once('-') else {
        return UpdateChannel::Stable;
    };
    let has_dev_stage = pre.split('.').any(|part| {
        let stem = part.trim_end_matches(|c: char| c.is_ascii_digit());
        matches!(
            stem.to_ascii_lowercase().as_str(),
            "dev" | "alpha" | "nightly" | "canary" | "snapshot"
        )
    });
    if has_dev_stage {
        return UpdateChannel::Dev;
    }
    let lower = pre.to_ascii_lowercase();
    if lower.starts_with("beta") || lower.starts_with("rc") {
        UpdateChannel::Beta
    } else {
        UpdateChannel::Dev
    }
}

/// Public GitHub page for a release version.
pub fn github_release_url(version: &str) -> String {
    if matches!(
        release_channel(version),
        UpdateChannel::Stable | UpdateChannel::Beta
    ) {
        format!("https://github.com/CIoudGuy/tidalfast/releases/tag/v{version}")
    } else {
        "https://github.com/CIoudGuy/tidalfast/releases".to_owned()
    }
}

/// Compact display label for a GitHub compare URL (`Compare v1.5.2...v1.5.3`).
pub fn compare_label(url: &str) -> Option<String> {
    let (_, range) = url.split_once("/compare/")?;
    let range = range.trim_end_matches('/');
    (!range.is_empty()).then(|| format!("Compare {range}"))
}

/// Extracts up to `max` plain-text highlight lines from parsed blocks.
pub fn highlights(blocks: &[Block], max: usize) -> Vec<String> {
    if max == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(max);
    for block in blocks {
        let Block::Bullet(items) = block else {
            continue;
        };
        let text = spans_text(items);
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("full changelog") {
            continue;
        }
        out.push(trimmed.to_owned());
        if out.len() >= max {
            break;
        }
    }
    if out.is_empty() {
        for block in blocks {
            let Block::Paragraph(items) = block else {
                continue;
            };
            let text = spans_text(items);
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("full changelog") {
                continue;
            }
            out.push(trimmed.to_owned());
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// [`entries_since`] for the release `running`. A stable release lists only
/// stable releases: the dev and beta builds' notes are for those channels.
fn missed(all: Vec<Entry>, since: Option<&str>, running: &str) -> Vec<Entry> {
    let current = Semver::parse(running);
    let stable = current
        .as_ref()
        .is_some_and(|current| !current.is_prerelease());
    let since = since.and_then(Semver::parse);
    all.into_iter()
        .filter(|entry| {
            let version = Semver::parse(&entry.version);
            since
                .as_ref()
                .is_none_or(|since| version.as_ref() > Some(since))
                && (since.is_none() || current.is_none() || version <= current)
                && !(stable && version.as_ref().is_some_and(Semver::is_prerelease))
        })
        .collect()
}

/// `14 Oct 2026` for `2026-10-14`.
pub fn display_date(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = date.split('T').next().unwrap_or(date).trim();
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<u32>().ok()?;
    let month = parts.next()?.parse::<usize>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    Some(format!(
        "{day} {} {year}",
        MONTHS.get(month.checked_sub(1)?)?
    ))
}

/// `Dec 27, 2026` for `2026-12-27` or an ISO-8601 timestamp.
pub fn display_date_long(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = date.split('T').next().unwrap_or(date).trim();
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<u32>().ok()?;
    let month = parts.next()?.parse::<usize>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    Some(format!(
        "{} {day}, {year}",
        MONTHS.get(month.checked_sub(1)?)?
    ))
}

/// The small Markdown subset the notes use: paragraphs, `- ` bullets, indented
/// sub-bullets, `#` headings, a line that is all bold as a section heading,
/// `**bold**`, `*italic*`, `` `code` ``, `[label](address)` links, bare
/// `https://` addresses, `#PR` issue references, and `@handle` mentions.
pub fn parse(notes: &str) -> Notes {
    let mut out = Notes::default();
    let mut last_open = false;
    for raw in notes.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("<!--") {
            last_open = false;
            continue;
        }
        if line.contains("not affiliated with TIDAL") {
            out.footer = Some(spans_text(&spans(line)));
            last_open = false;
            continue;
        }
        if raw.starts_with(char::is_whitespace) {
            if let Some(sub) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                last_open = true;
                out.blocks.push(Block::SubBullet(spans(sub)));
                continue;
            }
            if last_open
                && let Some(
                    Block::Bullet(items) | Block::SubBullet(items) | Block::Paragraph(items),
                ) = out.blocks.last_mut()
            {
                items.push(Span {
                    text: " ".into(),
                    bold: false,
                    italic: false,
                    code: false,
                    link: None,
                    kind: SpanKind::Plain,
                });
                items.extend(spans(line));
                continue;
            }
        }
        last_open = true;
        if line.starts_with('#') {
            out.blocks.push(Block::Heading(spans_text(&spans(
                line.trim_start_matches('#').trim_start(),
            ))));
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.blocks.push(Block::Bullet(spans(item)));
        } else {
            let parsed = spans(line);
            if parsed.len() == 1 && parsed[0].bold && parsed[0].link.is_none() {
                last_open = false;
                out.blocks
                    .push(Block::Heading(parsed.into_iter().next().unwrap().text));
            } else {
                out.blocks.push(Block::Paragraph(parsed));
            }
        }
    }
    out
}

pub fn spans_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

/// Splits a line at `**`, `*`, and `` ` `` marks.
fn spans(line: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let (mut bold, mut italic, mut code) = (false, false, false);
    let mut text = String::new();
    let flush = |out: &mut Vec<Span>, text: &mut String, bold: bool, italic: bool, code: bool| {
        if text.is_empty() {
            return;
        }
        let text = std::mem::take(text);
        if code {
            out.push(Span {
                text,
                bold,
                italic,
                code,
                link: None,
                kind: SpanKind::Plain,
            });
        } else {
            out.extend(links(&text, bold, italic));
        }
    };
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let ch = line[index..].chars().next().unwrap();
        let next_idx = index + ch.len_utf8();
        if ch == '`' {
            flush(&mut out, &mut text, bold, italic, code);
            code = !code;
            index = next_idx;
        } else if ch == '*' && !code && bytes.get(next_idx) == Some(&b'*') {
            flush(&mut out, &mut text, bold, italic, code);
            bold = !bold;
            index = next_idx + 1;
        } else if ch == '*' && !code {
            let can_toggle = if italic {
                true
            } else {
                let after_ok = line[next_idx..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_whitespace() && c != '*');
                let has_closing = has_closing_italic(&line[next_idx..]);
                after_ok && has_closing
            };
            if can_toggle {
                flush(&mut out, &mut text, bold, italic, code);
                italic = !italic;
                index = next_idx;
            } else {
                text.push(ch);
                index = next_idx;
            }
        } else {
            text.push(ch);
            index = next_idx;
        }
    }
    flush(&mut out, &mut text, bold, italic, code);
    out
}

fn has_closing_italic(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            return false;
        }
        if bytes[i] == b'*' {
            if bytes.get(i + 1) == Some(&b'*') {
                i += 2;
                continue;
            }
            return i > 0 && !bytes[i - 1].is_ascii_whitespace();
        }
        i += 1;
    }
    false
}

/// Splits `text` into plain runs, markdown/bare links, `#PR` refs, and
/// `@handle` mentions. Punctuation that ends a sentence after a bare address
/// (`.`, `,`, `)` and the like) is not part of it.
fn links(text: &str, bold: bool, italic: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let markdown = rest.find('[').and_then(|open| {
            let close = open + rest[open..].find("](")?;
            let end = close + 2 + rest[close + 2..].find(')')?;
            let address = &rest[close + 2..end];
            is_address(address).then_some((open, end + 1, &rest[open + 1..close], address))
        });
        let bare = ["https://", "http://"]
            .iter()
            .filter_map(|scheme| rest.find(scheme))
            .min()
            .map(|start| {
                let len = rest[start..]
                    .find(char::is_whitespace)
                    .unwrap_or(rest.len() - start);
                let address = rest[start..start + len]
                    .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '"']);
                (start, start + address.len(), address, address)
            });
        let next = match (markdown, bare) {
            (Some(m), Some(b)) => Some(if m.0 <= b.0 { m } else { b }),
            (m, b) => m.or(b),
        };
        let Some((start, end, label, address)) = next else {
            break;
        };
        if start > 0 {
            out.extend(enrich_references(&rest[..start], bold, italic));
        }
        let kind = if address.contains("github.com/") && address.contains("/compare/") {
            SpanKind::CompareLink
        } else {
            SpanKind::Link
        };
        out.push(Span {
            text: label.to_string(),
            bold,
            italic,
            code: false,
            link: Some(address.to_string()),
            kind,
        });
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.extend(enrich_references(rest, bold, italic));
    }
    out
}

const CSS_OR_RESERVED_AT_TOKENS: &[&str] = &[
    "import",
    "media",
    "supports",
    "property",
    "container",
    "keyframes",
    "font-face",
    "layer",
    "scope",
    "page",
    "charset",
    "namespace",
    "starting-style",
    "counter-style",
    "document",
    "viewport",
    "all",
    "here",
    "channel",
];

fn enrich_references(text: &str, bold: bool, italic: bool) -> Vec<Span> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut plain_start = 0;
    let mut i = 0;
    let push_plain = |out: &mut Vec<Span>, slice: &str| {
        if !slice.is_empty() {
            out.push(Span {
                text: slice.to_string(),
                bold,
                italic,
                code: false,
                link: None,
                kind: SpanKind::Plain,
            });
        }
    };
    while i < bytes.len() {
        let prev_ok = i == 0
            || matches!(
                bytes[i - 1],
                b' ' | b'\t' | b'(' | b'[' | b',' | b':' | b';' | b'/'
            );
        if prev_ok && bytes[i] == b'#' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let len = end - start;
            let after_ok =
                end == bytes.len() || (!bytes[end].is_ascii_alphanumeric() && bytes[end] != b'_');
            if (1..=6).contains(&len) && after_ok {
                let digits = &text[start..end];
                push_plain(&mut out, &text[plain_start..i]);
                out.push(Span {
                    text: format!("#{digits}"),
                    bold,
                    italic,
                    code: false,
                    link: Some(format!(
                        "https://github.com/CIoudGuy/tidalfast/issues/{digits}"
                    )),
                    kind: SpanKind::PrRef,
                });
                i = end;
                plain_start = end;
                continue;
            }
        } else if prev_ok && bytes[i] == b'@' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-') {
                end += 1;
            }
            let handle = &text[start..end];
            let valid_handle = !handle.is_empty()
                && handle.len() <= 39
                && handle.as_bytes()[0].is_ascii_alphanumeric()
                && handle.as_bytes()[handle.len() - 1].is_ascii_alphanumeric()
                && !handle.contains("--")
                && !CSS_OR_RESERVED_AT_TOKENS
                    .iter()
                    .any(|token| token.eq_ignore_ascii_case(handle));
            // Skip scoped packages (`@scope/pkg`) and host-like tokens (`@host.tld`).
            let next_byte = bytes.get(end).copied();
            let scoped_or_host = next_byte == Some(b'/')
                || (next_byte == Some(b'.')
                    && bytes.get(end + 1).is_some_and(u8::is_ascii_alphanumeric))
                || next_byte.is_some_and(|b| b == b'_');
            if valid_handle && !scoped_or_host {
                push_plain(&mut out, &text[plain_start..i]);
                out.push(Span {
                    text: format!("@{handle}"),
                    bold,
                    italic,
                    code: false,
                    link: Some(format!("https://github.com/{handle}")),
                    kind: SpanKind::UserMention,
                });
                i = end;
                plain_start = end;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        i += ch.len_utf8();
    }
    push_plain(&mut out, &text[plain_start..]);
    out
}

fn is_address(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// Whether `current` is a newer version than `last_run`.
pub fn is_newer(current: &str, last_run: &str) -> bool {
    match (Semver::parse(current), Semver::parse(last_run)) {
        (Some(current), Some(last)) => current > last,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_embedded_newest_first() {
        let all = entries();
        assert!(!all.is_empty());
        for pair in all.windows(2) {
            assert!(
                Semver::parse(&pair[0].version) > Semver::parse(&pair[1].version),
                "{} before {}",
                pair[0].version,
                pair[1].version
            );
        }
    }

    /// The notes are found from the crate being compiled, not from the
    /// checkout the build script last ran in: a build folder reused after
    /// that checkout was deleted named notes that no longer existed.
    #[test]
    fn the_notes_are_included_from_this_crate() {
        let generated = include_str!(concat!(env!("OUT_DIR"), "/release_notes.rs"));
        assert!(
            generated.contains("env!(\"CARGO_MANIFEST_DIR\")"),
            "{generated}"
        );
        let here = env!("CARGO_MANIFEST_DIR").replace('\\', "/");
        assert!(
            !generated.replace("\\\\", "/").contains(&here),
            "the generated list names this checkout's path: {generated}"
        );
    }

    #[test]
    fn a_bold_lead_in_stays_bold_and_the_rest_does_not() {
        let notes = parse("- **Music videos.** Play `videos` here.");
        let [Block::Bullet(items)] = notes.blocks.as_slice() else {
            panic!("{:?}", notes.blocks);
        };
        assert!(items[0].bold && items[0].text == "Music videos.");
        assert!(!items[1].bold && items[1].text == " Play ");
        assert!(items[2].code && items[2].text == "videos");
        assert_eq!(spans_text(items), "Music videos. Play videos here.");
    }

    #[test]
    fn sections_paragraphs_and_bullets_are_told_apart() {
        let notes = parse("Intro line.\n\n**New**\n- One\n  more\n* Two\n\n# Fixed\n");
        assert_eq!(notes.blocks.len(), 5);
        assert!(matches!(&notes.blocks[0], Block::Paragraph(_)));
        assert_eq!(notes.blocks[1], Block::Heading("New".into()));
        let Block::Bullet(first) = &notes.blocks[2] else {
            panic!()
        };
        assert_eq!(spans_text(first), "One more");
        assert!(matches!(&notes.blocks[3], Block::Bullet(_)));
        assert_eq!(notes.blocks[4], Block::Heading("Fixed".into()));
    }

    #[test]
    fn the_affiliation_line_is_left_out_of_the_body() {
        let line = "Tidalfast is an independent project and is not affiliated with TIDAL.";
        let notes = parse(&format!("Hi.\n\n{line}\n"));
        assert_eq!(notes.blocks.len(), 1);
        assert_eq!(notes.footer.as_deref(), Some(line));
        for entry in entries() {
            assert!(!entry.blocks.iter().any(|block| matches!(block,
                Block::Paragraph(s) | Block::Bullet(s) | Block::SubBullet(s) if spans_text(s).contains("not affiliated"))));
        }
    }

    /// A bare address and a `[label](address)` link are links; the rest of
    /// the line stays text.
    #[test]
    fn addresses_and_markdown_links_become_links() {
        let notes = parse(
            "**Full changelog:** https://github.com/o/r/compare/v1.0.0...v1.0.1\n\n\
             Which file is under [Install](https://github.com/o/r#install) in the README.",
        );
        let [Block::Paragraph(first), Block::Paragraph(second)] = notes.blocks.as_slice() else {
            panic!("{:?}", notes.blocks);
        };
        let link = first
            .iter()
            .find(|span| span.link.is_some())
            .expect("a link");
        assert_eq!(link.text, "https://github.com/o/r/compare/v1.0.0...v1.0.1");
        assert_eq!(link.link.as_deref(), Some(link.text.as_str()));
        assert_eq!(link.kind, SpanKind::CompareLink);
        assert_eq!(
            compare_label(link.link.as_deref().unwrap()).as_deref(),
            Some("Compare v1.0.0...v1.0.1")
        );
        assert!(first[0].bold && first[0].link.is_none());
        let install = second
            .iter()
            .find(|span| span.link.is_some())
            .expect("a link");
        assert_eq!(install.text, "Install");
        assert_eq!(
            install.link.as_deref(),
            Some("https://github.com/o/r#install")
        );
        assert_eq!(
            spans_text(second),
            "Which file is under Install in the README."
        );
        // A full stop after an address ends the sentence, not the address.
        let Block::Paragraph(dot) = &parse("See https://example.com/a.").blocks[0] else {
            panic!()
        };
        assert_eq!(dot[1].link.as_deref(), Some("https://example.com/a"));
        assert_eq!(dot[2].text, ".");
    }

    /// A stable release lists only the stable releases a person missed; a
    /// dev or beta build lists every release, its own channel's included.
    #[test]
    fn a_stable_release_leaves_out_the_dev_builds_notes() {
        let entry = |version: &str| Entry {
            version: version.to_string(),
            date: None,
            blocks: Vec::new(),
        };
        let all = || {
            vec![
                entry("1.1.0"),
                entry("1.0.2-alpha.3"),
                entry("1.0.2-alpha.1"),
                entry("1.0.1"),
            ]
        };
        let versions = |list: Vec<Entry>| list.into_iter().map(|e| e.version).collect::<Vec<_>>();
        assert_eq!(versions(missed(all(), Some("1.0.1"), "1.1.0")), ["1.1.0"]);
        assert_eq!(
            versions(missed(all(), Some("1.0.1"), "1.0.2-alpha.3")),
            ["1.0.2-alpha.3", "1.0.2-alpha.1"]
        );
    }

    /// Against the embedded notes and this build's own version: a stable
    /// build lists only stable releases, so its list is counted from those.
    #[test]
    fn only_the_missed_releases_are_listed() {
        let stable = Semver::parse(env!("CARGO_PKG_VERSION")).is_some_and(|v| !v.is_prerelease());
        let all: Vec<Entry> = entries()
            .into_iter()
            .filter(|e| !(stable && Semver::parse(&e.version).is_some_and(|v| v.is_prerelease())))
            .collect();
        assert!(!all.is_empty());
        assert_eq!(entries_since(None).len(), all.len());
        assert!(entries_since(Some("99.0.0")).is_empty());
        let newest = &all[0].version;
        let oldest = &all[all.len() - 1].version;
        let missed = entries_since(Some(oldest));
        assert_eq!(missed.len(), all.len() - 1);
        assert!(missed.iter().all(|entry| entry.version != *oldest));
        assert!(entries_since(Some(newest)).is_empty());
    }

    #[test]
    fn dates_come_from_the_metainfo() {
        assert_eq!(display_date("2026-10-14").as_deref(), Some("14 Oct 2026"));
        assert_eq!(
            display_date_long("2026-12-27T00:00:00Z").as_deref(),
            Some("Dec 27, 2026")
        );
        assert_eq!(display_date("nonsense"), None);
        assert!(entries().iter().all(|entry| entry.date.is_some()));
    }

    #[test]
    fn only_a_higher_version_counts_as_newer() {
        assert!(is_newer("0.13.0", "0.12.0"));
        assert!(is_newer("0.12.0", "0.12.0-beta.1"));
        assert!(!is_newer("0.12.0", "0.12.0"));
        assert!(!is_newer("0.11.0", "0.12.0"));
        assert!(!is_newer("0.12.0", "garbage"));
    }

    #[test]
    fn categories_and_sub_bullets_and_italics_parse_cleanly() {
        assert_eq!(Category::from_heading("Performance"), Category::Performance);
        assert_eq!(Category::from_heading("New"), Category::New);
        assert_eq!(Category::from_heading("Improved"), Category::Improved);
        assert_eq!(Category::from_heading("Fixed"), Category::Fixed);
        assert_eq!(Category::from_heading("Changed"), Category::Changed);
        assert_eq!(Category::from_heading("Notes"), Category::Other);

        let notes = parse("**Performance**\n- Main item with *italic* text\n  - Nested sub-item\n");
        assert_eq!(notes.blocks.len(), 3);
        let Block::Bullet(main) = &notes.blocks[1] else {
            panic!("{:?}", notes.blocks);
        };
        assert!(main.iter().any(|s| s.italic && s.text == "italic"));
        let Block::SubBullet(sub) = &notes.blocks[2] else {
            panic!("{:?}", notes.blocks);
        };
        assert_eq!(spans_text(sub), "Nested sub-item");
    }

    #[test]
    fn pr_refs_and_user_mentions_linkify_without_false_positives() {
        let notes = parse(
            "- Fixed crash in #18 by @CIoudGuy; ignores `@literal`, @scope/pkg, \
             @media, @import, and mail@example.com plus #ff00aa.",
        );
        let [Block::Bullet(spans)] = notes.blocks.as_slice() else {
            panic!("{:?}", notes.blocks);
        };
        let pr = spans
            .iter()
            .find(|s| s.kind == SpanKind::PrRef)
            .expect("PR span");
        assert_eq!(pr.text, "#18");
        assert_eq!(
            pr.link.as_deref(),
            Some("https://github.com/CIoudGuy/tidalfast/issues/18")
        );

        let mention = spans
            .iter()
            .find(|s| s.kind == SpanKind::UserMention)
            .expect("mention span");
        assert_eq!(mention.text, "@CIoudGuy");
        assert_eq!(mention.link.as_deref(), Some("https://github.com/CIoudGuy"));

        // Ensure scoped packages, CSS at-rules, code spans, emails, and hex colors are NOT linked.
        let linked: Vec<_> = spans
            .iter()
            .filter(|s| s.link.is_some())
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(linked, vec!["#18", "@CIoudGuy"]);
    }

    #[test]
    fn highlights_extracts_top_bullets_skipping_compare_lines() {
        let notes = parse(
            "**New**\n- First win\n- Second win\n- Third win\n- Fourth win\n\n\
             **Full changelog:** https://github.com/CIoudGuy/tidalfast/compare/v1.5.2...v1.5.3",
        );
        assert_eq!(
            highlights(&notes.blocks, 3),
            vec!["First win", "Second win", "Third win"]
        );
    }

    #[test]
    fn entries_for_channel_isolates_stable_beta_and_dev() {
        assert!(channel_allows(UpdateChannel::Stable, UpdateChannel::Stable));
        assert!(!channel_allows(UpdateChannel::Beta, UpdateChannel::Stable));
        assert!(!channel_allows(UpdateChannel::Dev, UpdateChannel::Stable));

        assert!(channel_allows(UpdateChannel::Stable, UpdateChannel::Beta));
        assert!(channel_allows(UpdateChannel::Beta, UpdateChannel::Beta));
        assert!(!channel_allows(UpdateChannel::Dev, UpdateChannel::Beta));

        assert!(channel_allows(UpdateChannel::Stable, UpdateChannel::Dev));
        assert!(channel_allows(UpdateChannel::Beta, UpdateChannel::Dev));
        assert!(channel_allows(UpdateChannel::Dev, UpdateChannel::Dev));

        let stable = entries_for_channel(None, UpdateChannel::Stable);
        assert!(!stable.is_empty());
        assert!(
            stable
                .iter()
                .all(|e| release_channel(&e.version) == UpdateChannel::Stable),
            "stable channel must never show beta or dev releases"
        );

        let beta = entries_for_channel(None, UpdateChannel::Beta);
        assert!(
            beta.iter()
                .all(|e| release_channel(&e.version) != UpdateChannel::Dev),
            "beta channel must never show dev releases"
        );

        let dev = entries_for_channel(None, UpdateChannel::Dev);
        assert!(dev.len() >= beta.len() && beta.len() >= stable.len());

        assert_eq!(
            github_release_url("1.5.5"),
            "https://github.com/CIoudGuy/tidalfast/releases/tag/v1.5.5"
        );
        assert_eq!(
            github_release_url("1.6.0-beta.1"),
            "https://github.com/CIoudGuy/tidalfast/releases/tag/v1.6.0-beta.1"
        );
        assert_eq!(
            github_release_url("1.5.5-alpha.3"),
            "https://github.com/CIoudGuy/tidalfast/releases"
        );
        assert_eq!(release_channel("1.6.0-dev.1"), UpdateChannel::Dev);
        assert_eq!(release_channel("1.6.0-beta.1.dev.1"), UpdateChannel::Dev);
        assert_eq!(release_channel("1.6.0-beta.2"), UpdateChannel::Beta);
        assert_eq!(release_channel("1.6.0-rc.1"), UpdateChannel::Beta);
        assert_eq!(release_channel("1.6.0"), UpdateChannel::Stable);
    }
}
