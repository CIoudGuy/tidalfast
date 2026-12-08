//! A DASH download made a standard MP4 with Luna's tags, as TidaLuna's
//! `finalizeDashDownload` does (mediabunny's remux, then node-taglib-sharp).
//!
//! TIDAL's DASH streams are CMAF: an initialisation segment (`ftyp`, a
//! `moov` with `mvex`) and media segments (`moof` + `mdat`). Joined, they
//! make a fragmented MP4, which many taggers and some players cannot
//! handle. [`finalize_dash`] rewrites it as a progressive MP4 (`ftyp`,
//! `moov` with full sample tables, one `mdat`), keeps the encoder delay as
//! an edit list so the audio stays sample-identical, and writes the tags
//! node-taglib-sharp's `AppleTag` writes (`udta` > `meta` > `ilst`).
//! The samples are copied as they are; nothing is decoded.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::audio::FlacTags;

/// One box: its type, where it starts, its header length and whole size.
#[derive(Clone, Copy, Debug)]
struct Head {
    kind: [u8; 4],
    start: u64,
    header: u64,
    size: u64,
}

/// A box read from a buffer: its type, the whole box, its body.
type Child<'a> = ([u8; 4], &'a [u8], &'a [u8]);

/// The boxes in `buf` (a box's body), or `None` when one runs past it.
fn children(buf: &[u8]) -> Option<Vec<Child<'_>>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= buf.len() {
        let mut size = u32::from_be_bytes(buf[at..at + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = buf[at + 4..at + 8].try_into().ok()?;
        let mut header = 8;
        if size == 1 {
            size = usize::try_from(u64::from_be_bytes(
                buf.get(at + 8..at + 16)?.try_into().ok()?,
            ))
            .ok()?;
            header = 16;
        } else if size == 0 {
            size = buf.len() - at;
        }
        if size < header || at + size > buf.len() {
            return None;
        }
        out.push((kind, &buf[at..at + size], &buf[at + header..at + size]));
        at += size;
    }
    Some(out)
}

fn child<'a>(list: &[Child<'a>], kind: &[u8; 4]) -> Option<(&'a [u8], &'a [u8])> {
    list.iter()
        .find(|(k, _, _)| k == kind)
        .map(|(_, whole, body)| (*whole, *body))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// A box of `kind` around `body`.
fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// A full box (`version`, `flags`) of `kind` around `body`.
fn full_box_v(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let head = (u32::from(version) << 24) | (flags & 0xFF_FFFF);
    let mut b = head.to_be_bytes().to_vec();
    b.extend_from_slice(body);
    boxed(kind, &b)
}

/// A full box (version 0, `flags`) of `kind` around `body`.
fn full_box(kind: &[u8; 4], flags: u32, body: &[u8]) -> Vec<u8> {
    full_box_v(kind, 0, flags, body)
}

/// Where an `mvhd`, `mdhd` or `tkhd` body keeps its duration, and how wide
/// it is (version 0: 4 bytes, version 1: 8).
fn duration_field(kind: &[u8; 4], body: &[u8]) -> Option<(usize, usize)> {
    let v1 = *body.first()? == 1;
    let at = match (kind, v1) {
        // creation, modification, timescale
        (b"mvhd" | b"mdhd", false) => 4 + 12,
        (b"mvhd" | b"mdhd", true) => 4 + 20,
        // creation, modification, track id, reserved
        (b"tkhd", false) => 4 + 16,
        (b"tkhd", true) => 4 + 24,
        _ => return None,
    };
    let width = if v1 { 8 } else { 4 };
    (body.len() >= at + width).then_some((at, width))
}

/// An `mvhd` or `mdhd` body's timescale.
fn timescale(body: &[u8]) -> Option<u32> {
    u32_at(body, if *body.first()? == 1 { 4 + 16 } else { 4 + 8 })
}

/// An `mvhd`, `mdhd` or `tkhd` box rebuilt from `body` with its duration set.
fn with_duration(kind: &[u8; 4], body: &[u8], value: u64) -> Option<Vec<u8>> {
    let (at, width) = duration_field(kind, body)?;
    let mut b = body.to_vec();
    if width == 4 {
        b[at..at + 4].copy_from_slice(&u32::try_from(value).ok()?.to_be_bytes());
    } else {
        b[at..at + 8].copy_from_slice(&value.to_be_bytes());
    }
    Some(boxed(kind, &b))
}

/// The track's sample tables, read from its fragments.
#[derive(Default)]
struct Samples {
    sizes: Vec<u32>,
    durations: Vec<u32>,
    /// Each run of samples: where its bytes are in the source, how many
    /// bytes, how many samples, which sample description.
    chunks: Vec<(u64, u64, u32, u32)>,
}

/// The defaults a track's fragments fall back on (`trex`).
#[derive(Clone, Copy, Default)]
struct Defaults {
    description: u32,
    duration: u32,
    size: u32,
}

/// One `moof` (body `body`, starting at `start` in the file) read into
/// `out`, for track `track`.
fn read_moof(body: &[u8], start: u64, track: u32, trex: Defaults, out: &mut Samples) -> Option<()> {
    for (kind, _, traf) in children(body)? {
        if &kind != b"traf" {
            continue;
        }
        let boxes = children(traf)?;
        let (_, tfhd) = child(&boxes, b"tfhd")?;
        let flags = u32_at(tfhd, 0)? & 0xFF_FFFF;
        if u32_at(tfhd, 4)? != track {
            continue;
        }
        let mut at = 8;
        let mut base = start;
        let mut d = trex;
        if flags & 0x1 != 0 {
            base = u64_at(tfhd, at)?;
            at += 8;
        }
        if flags & 0x2 != 0 {
            d.description = u32_at(tfhd, at)?;
            at += 4;
        }
        if flags & 0x8 != 0 {
            d.duration = u32_at(tfhd, at)?;
            at += 4;
        }
        if flags & 0x10 != 0 {
            d.size = u32_at(tfhd, at)?;
        }
        let mut cursor = base;
        for (kind, _, trun) in &boxes {
            if kind != b"trun" {
                continue;
            }
            let flags = u32_at(trun, 0)? & 0xFF_FFFF;
            let count = u32_at(trun, 4)?;
            let mut at = 8;
            let mut first = cursor;
            if flags & 0x1 != 0 {
                let offset = i64::from(u32_at(trun, at)? as i32);
                first = base.checked_add_signed(offset)?;
                at += 4;
            }
            if flags & 0x4 != 0 {
                at += 4;
            }
            let mut total = 0u64;
            for _ in 0..count {
                let mut duration = d.duration;
                let mut size = d.size;
                if flags & 0x100 != 0 {
                    duration = u32_at(trun, at)?;
                    at += 4;
                }
                if flags & 0x200 != 0 {
                    size = u32_at(trun, at)?;
                    at += 4;
                }
                if flags & 0x400 != 0 {
                    at += 4;
                }
                if flags & 0x800 != 0 {
                    at += 4;
                }
                out.sizes.push(size);
                out.durations.push(duration);
                total += u64::from(size);
            }
            if count > 0 {
                out.chunks.push((first, total, count, d.description.max(1)));
            }
            cursor = first + total;
        }
    }
    Some(())
}

/// `(value, count)` runs of equal values.
fn runs(values: impl IntoIterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((last, n)) if *last == v => *n += 1,
            _ => out.push((v, 1)),
        }
    }
    out
}

/// A new `stbl`: the source's sample descriptions, then the tables for
/// `samples` with chunk `offsets` (`co64` when `wide`).
fn sample_tables(stsd: &[u8], samples: &Samples, offsets: &[u64], wide: bool) -> Vec<u8> {
    let mut stbl = stsd.to_vec();
    let stts = runs(samples.durations.iter().copied());
    let mut b = (stts.len() as u32).to_be_bytes().to_vec();
    for (duration, count) in stts {
        b.extend_from_slice(&count.to_be_bytes());
        b.extend_from_slice(&duration.to_be_bytes());
    }
    stbl.extend(full_box(b"stts", 0, &b));
    let mut b = Vec::new();
    let mut entries = 0u32;
    let mut last: Option<(u32, u32)> = None;
    for (i, (_, _, count, description)) in samples.chunks.iter().enumerate() {
        if last != Some((*count, *description)) {
            b.extend_from_slice(&(i as u32 + 1).to_be_bytes());
            b.extend_from_slice(&count.to_be_bytes());
            b.extend_from_slice(&description.to_be_bytes());
            entries += 1;
            last = Some((*count, *description));
        }
    }
    let mut stsc = entries.to_be_bytes().to_vec();
    stsc.extend(b);
    stbl.extend(full_box(b"stsc", 0, &stsc));
    let uniform = samples
        .sizes
        .first()
        .copied()
        .filter(|first| samples.sizes.iter().all(|s| s == first));
    let mut b = uniform.unwrap_or(0).to_be_bytes().to_vec();
    b.extend_from_slice(&(samples.sizes.len() as u32).to_be_bytes());
    if uniform.is_none() {
        for s in &samples.sizes {
            b.extend_from_slice(&s.to_be_bytes());
        }
    }
    stbl.extend(full_box(b"stsz", 0, &b));
    let mut b = (offsets.len() as u32).to_be_bytes().to_vec();
    for o in offsets {
        if wide {
            b.extend_from_slice(&o.to_be_bytes());
        } else {
            b.extend_from_slice(&(*o as u32).to_be_bytes());
        }
    }
    stbl.extend(full_box(if wide { b"co64" } else { b"stco" }, 0, &b));
    boxed(b"stbl", &stbl)
}

// node-taglib-sharp's `AppleDataBox` flags.
const DATA_BINARY: u32 = 0;
const DATA_TEXT: u32 = 1;
const DATA_JPEG: u32 = 13;
const DATA_PNG: u32 = 14;
const DATA_BMP: u32 = 27;
const DATA_TEMPO: u32 = 21;

/// An ilst item: box `kind` holding one `data` box.
fn item(kind: &[u8; 4], flags: u32, data: &[u8]) -> Vec<u8> {
    let mut body = 0u32.to_be_bytes().to_vec();
    body.extend_from_slice(data);
    boxed(kind, &full_box(b"data", flags, &body))
}

/// An iTunes free-form item (`----` with `mean` and `name`), as
/// `AppleItemListBox.setItunesTagBoxes` writes one.
fn itunes_item(name: &str, value: &str) -> Vec<u8> {
    let mut body = full_box(b"mean", DATA_TEXT, b"com.apple.iTunes");
    body.extend(full_box(b"name", DATA_TEXT, name.as_bytes()));
    let mut data = 0u32.to_be_bytes().to_vec();
    data.extend_from_slice(value.as_bytes());
    body.extend(full_box(b"data", DATA_TEXT, &data));
    boxed(b"----", &body)
}

/// JavaScript's `parseInt(s, 10)`: leading digits, after spaces and a sign.
fn js_int(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let v: i64 = digits[..end].parse().ok()?;
    Some(if neg { -v } else { v })
}

/// JavaScript's `parseFloat(s)` for a finite decimal.
fn js_float(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    if matches!(b.first(), Some(b'-' | b'+')) {
        end = 1;
    }
    let digits = |from: usize| from + b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int_end = digits(end);
    let mut last = int_end;
    if b.get(int_end) == Some(&b'.') {
        last = digits(int_end + 1);
    }
    if last == end || (last == end + 1 && b.get(end) == Some(&b'.')) {
        return None;
    }
    if matches!(b.get(last), Some(b'e' | b'E')) {
        let mut e = last + 1;
        if matches!(b.get(e), Some(b'-' | b'+')) {
            e += 1;
        }
        let e_end = digits(e);
        if e_end > e {
            last = e_end;
        }
    }
    s[..last].parse::<f64>().ok().filter(|v| v.is_finite())
}

/// JavaScript's `Number.prototype.toFixed(digits)`: the exact value
/// rounded half away from zero (Rust's own formatting rounds ties to even).
fn js_fixed(v: f64, digits: usize) -> String {
    let text = format!("{:.*}", digits + 60, v.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut n: Vec<u8> = format!("{int}{}", &frac[..digits]).into_bytes();
    if frac.as_bytes().get(digits).is_some_and(|d| *d >= b'5') {
        let mut i = n.len();
        loop {
            if i == 0 {
                n.insert(0, b'1');
                break;
            }
            i -= 1;
            if n[i] == b'9' {
                n[i] = b'0';
            } else {
                n[i] += 1;
                break;
            }
        }
    }
    let n = String::from_utf8(n).unwrap_or_default();
    let (int, frac) = n.split_at(n.len() - digits);
    let sign = if v < 0.0 { "-" } else { "" };
    if digits == 0 {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    }
}

/// The `ilst` node-taglib-sharp writes from Luna's tags (`writeTags` in
/// `MediaItem.finalizeDash.native.ts`): each field as `AppleTag` stores it,
/// in the order Luna sets them. `tags.comments` are the `KEY=value`
/// comments of [`FlacTags`] (Luna's `flacTags()` keys, upper-cased).
fn ilst(tags: Option<&FlacTags>) -> Vec<u8> {
    let Some(tags) = tags else {
        return boxed(b"ilst", &[]);
    };
    let all = |key: &str| -> Vec<&str> {
        tags.comments
            .iter()
            .filter_map(|c| c.split_once('='))
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
            .collect()
    };
    let first = |key: &str| all(key).into_iter().next();
    let list = |key: &str| -> Option<String> {
        let v: Vec<&str> = all(key).into_iter().filter(|v| !v.is_empty()).collect();
        (!v.is_empty()).then(|| v.join("; "))
    };
    let uint = |key: &str| first(key).and_then(js_int).filter(|v| *v >= 0);
    let short = |key: &str| uint(key).and_then(|v| u16::try_from(v).ok()).unwrap_or(0);
    let mut out = Vec::new();
    let mut text = |kind: &[u8; 4], value: Option<String>| {
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            out.extend(item(kind, DATA_TEXT, v.as_bytes()));
        }
    };
    text(b"\xA9nam", first("TITLE").map(String::from));
    text(b"\xA9ART", list("ARTIST"));
    text(b"aART", list("ALBUMARTIST"));
    text(b"\xA9alb", first("ALBUM").map(String::from));
    let year = uint("YEAR").filter(|y| (1..=9999).contains(y)).or_else(|| {
        first("DATE")
            .filter(|d| d.len() >= 4)
            .and_then(|d| d.get(..4))
            .and_then(js_int)
            .filter(|y| (1..=9999).contains(y))
    });
    text(b"\xA9day", year.map(|y| y.to_string()));
    text(b"cprt", first("COPYRIGHT").map(String::from));
    text(b"\xA9cmt", first("COMMENT").map(String::from));
    text(b"\xA9gen", list("GENRES"));
    let pair = |m: u16, n: u16| -> Option<Vec<u8>> {
        (m != 0 || n != 0).then(|| {
            let mut b = vec![0, 0];
            b.extend_from_slice(&m.to_be_bytes());
            b.extend_from_slice(&n.to_be_bytes());
            b.extend_from_slice(&[0, 0]);
            b
        })
    };
    if let Some(b) = pair(short("TRACKNUMBER"), short("TOTALTRACKS")) {
        out.extend(item(b"trkn", DATA_BINARY, &b));
    }
    if let Some(b) = pair(short("DISCNUMBER"), 0) {
        out.extend(item(b"disk", DATA_BINARY, &b));
    }
    let bpm = short("BPM");
    if bpm != 0 {
        out.extend(item(b"tmpo", DATA_TEMPO, &bpm.to_be_bytes()));
    }
    if let Some(v) = first("LYRICS").filter(|v| !v.is_empty()) {
        out.extend(item(b"\xA9lyr", DATA_TEXT, v.as_bytes()));
    }
    let mut free = |name: &str, value: Option<String>| {
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            out.extend(itunes_item(name, &v));
        }
    };
    free("ISRC", first("ISRC").map(String::from));
    free(
        "MusicBrainz Track Id",
        first("MUSICBRAINZ_TRACKID").map(String::from),
    );
    free(
        "MusicBrainz Album Id",
        first("MUSICBRAINZ_ALBUMID").map(String::from),
    );
    let gain = first("REPLAYGAIN_TRACK_GAIN").and_then(js_float);
    free(
        "REPLAYGAIN_TRACK_GAIN",
        gain.map(|g| format!("{} dB", js_fixed(g, 2))),
    );
    let peak = first("REPLAYGAIN_TRACK_PEAK").and_then(js_float);
    free("REPLAYGAIN_TRACK_PEAK", peak.map(|p| js_fixed(p, 6)));
    if let Some(cover) = tags.cover.as_deref().filter(|c| !c.is_empty()) {
        let flags = match image::guess_format(cover) {
            Ok(image::ImageFormat::Jpeg) => DATA_JPEG,
            Ok(image::ImageFormat::Png) => DATA_PNG,
            Ok(image::ImageFormat::Bmp) => DATA_BMP,
            _ => DATA_BINARY,
        };
        out.extend(item(b"covr", flags, cover));
    }
    boxed(b"ilst", &out)
}

/// `udta` > `meta` > `hdlr` (`mdir`, `appl`) and the tags.
fn user_data(tags: Option<&FlacTags>) -> Vec<u8> {
    let mut hdlr = vec![0; 4];
    hdlr.extend_from_slice(b"mdir");
    hdlr.extend_from_slice(b"appl");
    hdlr.extend_from_slice(&[0; 9]);
    let mut meta = full_box(b"hdlr", 0, &hdlr);
    meta.extend(ilst(tags));
    boxed(b"udta", &full_box(b"meta", 0, &meta))
}

/// An `edts` with one edit: `duration` (movie timescale) of the media from
/// `media_time` (the encoder delay), at normal rate.
fn edit_list(duration: u32, media_time: i32) -> Vec<u8> {
    let mut b = 1u32.to_be_bytes().to_vec();
    b.extend_from_slice(&duration.to_be_bytes());
    b.extend_from_slice(&media_time.to_be_bytes());
    b.extend_from_slice(&[0, 1, 0, 0]);
    boxed(b"edts", &full_box(b"elst", 0, &b))
}

/// The first edit's media time in a `trak` body, when positive (the AAC
/// encoder delay the source's edit list skips).
fn media_time(trak: &[u8]) -> Option<i64> {
    let boxes = children(trak)?;
    let (_, edts) = child(&boxes, b"edts")?;
    let (_, elst) = child(&children(edts)?, b"elst")?;
    if u32_at(elst, 4)? < 1 {
        return None;
    }
    let t = if elst[0] == 1 {
        u64_at(elst, 8 + 8)? as i64
    } else {
        i64::from(u32_at(elst, 8 + 4)? as i32)
    };
    (t > 0).then_some(t)
}

/// The source's movie (its `moov` body) and fragments, read for remuxing.
struct Source {
    moov: Vec<u8>,
    samples: Samples,
}

fn read_head(file: &mut std::fs::File, at: u64, len: u64) -> Result<Option<Head>, String> {
    if at + 8 > len {
        return Ok(None);
    }
    let mut h = [0u8; 16];
    file.seek(SeekFrom::Start(at))
        .map_err(|e| format!("EIO: {e}"))?;
    file.read_exact(&mut h[..8])
        .map_err(|e| format!("EIO: {e}"))?;
    let kind: [u8; 4] = h[4..8].try_into().unwrap_or_default();
    let (size, header) = match u32::from_be_bytes(h[..4].try_into().unwrap_or_default()) {
        0 => (len - at, 8),
        1 => {
            file.read_exact(&mut h[8..16])
                .map_err(|e| format!("EIO: {e}"))?;
            (
                u64::from_be_bytes(h[8..16].try_into().unwrap_or_default()),
                16,
            )
        }
        n => (u64::from(n), 8),
    };
    if size < header || at + size > len {
        return Err("EIO: the downloaded MP4 is cut short".into());
    }
    Ok(Some(Head {
        kind,
        start: at,
        header,
        size,
    }))
}

fn read_body(file: &mut std::fs::File, head: Head) -> Result<Vec<u8>, String> {
    let len = usize::try_from(head.size - head.header).map_err(|_| "EIO: a box is too big")?;
    if len > 64 * 1024 * 1024 {
        return Err("EIO: a box is too big".into());
    }
    let mut body = vec![0; len];
    file.seek(SeekFrom::Start(head.start + head.header))
        .map_err(|e| format!("EIO: {e}"))?;
    file.read_exact(&mut body)
        .map_err(|e| format!("EIO: {e}"))?;
    Ok(body)
}

/// Reads a fragmented MP4's movie and its track's samples; `None` for a
/// file with no fragments (already a standard MP4) or no movie.
fn read_source(file: &mut std::fs::File) -> Result<Option<Source>, String> {
    let len = file.metadata().map_err(|e| format!("EIO: {e}"))?.len();
    let mut at = 0;
    let mut moov: Option<Vec<u8>> = None;
    let mut track = None;
    let mut trex = Defaults::default();
    let mut samples = Samples::default();
    let mut fragments = false;
    let bad = || "EIO: the downloaded MP4 cannot be read".to_string();
    while let Some(head) = read_head(file, at, len)? {
        match &head.kind {
            b"moov" if moov.is_none() => {
                let body = read_body(file, head)?;
                let boxes = children(&body).ok_or_else(bad)?;
                let (_, trak) = child(&boxes, b"trak").ok_or_else(bad)?;
                let (_, tkhd) = child(&children(trak).ok_or_else(bad)?, b"tkhd").ok_or_else(bad)?;
                let id_at = if tkhd.first() == Some(&1) {
                    4 + 16
                } else {
                    4 + 8
                };
                let id = u32_at(tkhd, id_at).ok_or_else(bad)?;
                if let Some((_, mvex)) = child(&boxes, b"mvex") {
                    for (kind, _, b) in children(mvex).ok_or_else(bad)? {
                        if &kind == b"trex" && u32_at(b, 4) == Some(id) {
                            trex = Defaults {
                                description: u32_at(b, 8).ok_or_else(bad)?,
                                duration: u32_at(b, 12).ok_or_else(bad)?,
                                size: u32_at(b, 16).ok_or_else(bad)?,
                            };
                        }
                    }
                }
                track = Some(id);
                moov = Some(body);
            }
            b"moof" => {
                let Some(track) = track else {
                    return Ok(None);
                };
                fragments = true;
                let body = read_body(file, head)?;
                read_moof(&body, head.start, track, trex, &mut samples).ok_or_else(bad)?;
            }
            _ => {}
        }
        at += head.size;
    }
    let (Some(moov), true) = (moov, fragments) else {
        return Ok(None);
    };
    if samples
        .chunks
        .iter()
        .any(|(o, l, _, _)| o.checked_add(*l).is_none_or(|end| end > len))
    {
        return Err(bad());
    }
    Ok(Some(Source { moov, samples }))
}

/// The new `moov`: the source's movie with its first track's full sample
/// tables, chunk offsets from `data_start`, the edit list, without the
/// fragment boxes, and the tags.
fn build_moov(
    src: &Source,
    data_start: u64,
    wide: bool,
    tags: Option<&FlacTags>,
) -> Option<Vec<u8>> {
    let boxes = children(&src.moov)?;
    let (_, mvhd) = child(&boxes, b"mvhd")?;
    let (_, trak) = child(&boxes, b"trak")?;
    let trak_boxes = children(trak)?;
    let (_, mdia) = child(&trak_boxes, b"mdia")?;
    let mdia_boxes = children(mdia)?;
    let (_, mdhd) = child(&mdia_boxes, b"mdhd")?;
    let (_, minf) = child(&mdia_boxes, b"minf")?;
    let minf_boxes = children(minf)?;
    let (_, stbl) = child(&minf_boxes, b"stbl")?;
    let (stsd, _) = child(&children(stbl)?, b"stsd")?;

    let movie_scale = u64::from(timescale(mvhd)?.max(1));
    let media_scale = u64::from(timescale(mdhd)?.max(1));
    let media: u64 = src.samples.durations.iter().map(|d| u64::from(*d)).sum();
    let scaled = |d: u64| -> u64 {
        ((u128::from(d) * u128::from(movie_scale) + u128::from(media_scale) / 2)
            / u128::from(media_scale)) as u64
    };
    let mut presentation = scaled(media);
    let mut edts = None;
    if let Some(delay) = media_time(trak)
        && let Ok(delay32) = i32::try_from(delay)
        && let Some(left) = media.checked_sub(delay as u64)
    {
        let p = scaled(left);
        if p > 0
            && let Ok(p32) = u32::try_from(p)
        {
            presentation = p;
            edts = Some(edit_list(p32, delay32));
        }
    }

    let mut offsets = Vec::with_capacity(src.samples.chunks.len());
    let mut at = data_start;
    for (_, len, _, _) in &src.samples.chunks {
        offsets.push(at);
        at += len;
    }
    let mut new_minf = Vec::new();
    for (kind, whole, _) in &minf_boxes {
        if kind == b"stbl" {
            new_minf.extend(sample_tables(stsd, &src.samples, &offsets, wide));
        } else {
            new_minf.extend_from_slice(whole);
        }
    }
    let mut new_mdia = Vec::new();
    for (kind, whole, body) in &mdia_boxes {
        match kind {
            b"mdhd" => new_mdia.extend(with_duration(kind, body, media)?),
            b"minf" => new_mdia.extend(boxed(b"minf", &new_minf)),
            _ => new_mdia.extend_from_slice(whole),
        }
    }
    let mut new_trak = Vec::new();
    for (kind, whole, body) in &trak_boxes {
        match kind {
            b"tkhd" => {
                new_trak.extend(with_duration(kind, body, presentation)?);
                if let Some(e) = edts.take() {
                    new_trak.extend(e);
                }
            }
            b"edts" => {}
            b"mdia" => new_trak.extend(boxed(b"mdia", &new_mdia)),
            _ => new_trak.extend_from_slice(whole),
        }
    }
    let mut new_moov = Vec::new();
    let mut trak_done = false;
    for (kind, whole, body) in &boxes {
        match kind {
            b"mvhd" => new_moov.extend(with_duration(kind, body, presentation)?),
            b"trak" if !trak_done => {
                new_moov.extend(boxed(b"trak", &new_trak));
                trak_done = true;
            }
            b"trak" | b"mvex" | b"udta" | b"meta" => {}
            _ => new_moov.extend_from_slice(whole),
        }
    }
    new_moov.extend(user_data(tags));
    Some(boxed(b"moov", &new_moov))
}

/// Remuxes the downloaded DASH stream at `path` (a fragmented MP4) into a
/// standard MP4 and writes `tags` into it, replacing the file only when the
/// whole new one is written. A file with no fragments is left as it is.
pub fn finalize_dash(path: &Path, tags: Option<&FlacTags>) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("EIO: {e}"))?;
    let Some(src) = read_source(&mut file)? else {
        return Ok(());
    };
    let bad = || "EIO: the downloaded MP4 cannot be remuxed".to_string();
    let ftyp = {
        let mut b = b"isom".to_vec();
        b.extend_from_slice(&0x200u32.to_be_bytes());
        for brand in [b"isom", b"iso2", b"mp41"] {
            b.extend_from_slice(brand);
        }
        boxed(b"ftyp", &b)
    };
    let data: u64 = src.samples.chunks.iter().map(|(_, l, _, _)| l).sum();
    let mdat_header: u64 = if data + 8 > u64::from(u32::MAX) {
        16
    } else {
        8
    };
    let probe = build_moov(&src, 0, false, tags).ok_or_else(bad)?;
    let wide = ftyp.len() as u64 + probe.len() as u64 + mdat_header + data > u64::from(u32::MAX);
    let sized = build_moov(&src, 0, wide, tags).ok_or_else(bad)?;
    let data_start = ftyp.len() as u64 + sized.len() as u64 + mdat_header;
    let moov = build_moov(&src, data_start, wide, tags).ok_or_else(bad)?;

    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    let result = (|| {
        let out = std::fs::File::create(&tmp).map_err(|e| format!("EIO: {e}"))?;
        let mut out = std::io::BufWriter::with_capacity(1024 * 1024, out);
        let io = |e: std::io::Error| format!("EIO: {e}");
        out.write_all(&ftyp).map_err(io)?;
        out.write_all(&moov).map_err(io)?;
        if mdat_header == 16 {
            out.write_all(&1u32.to_be_bytes()).map_err(io)?;
            out.write_all(b"mdat").map_err(io)?;
            out.write_all(&(data + 16).to_be_bytes()).map_err(io)?;
        } else {
            out.write_all(&((data + 8) as u32).to_be_bytes())
                .map_err(io)?;
            out.write_all(b"mdat").map_err(io)?;
        }
        for (offset, len, _, _) in &src.samples.chunks {
            file.seek(SeekFrom::Start(*offset)).map_err(io)?;
            let copied = std::io::copy(&mut (&mut file).take(*len), &mut out).map_err(io)?;
            if copied != *len {
                return Err("EIO: the downloaded MP4 is cut short".into());
            }
        }
        let out = out.into_inner().map_err(|e| format!("EIO: {e}"))?;
        out.sync_all().map_err(io)?;
        drop(out);
        drop(file);
        std::fs::rename(&tmp, path).map_err(io)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Largest progressive MP4 accepted for in-memory CMAF fragmentation.
pub(crate) const MAX_FRAGMENT_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// Largest number of audio samples accepted in one file (>3 hours at 44.1 kHz).
const MAX_FRAGMENT_SAMPLES: usize = 500_000;

/// A progressive (or already-fragmented) audio MP4 packaged as CMAF DASH
/// (`init.mp4` + `seg-N.m4s` media segments), without decoding or re-encoding
/// the audio samples.
#[derive(Clone, Debug)]
pub(crate) struct FragmentedMp4 {
    pub init: Vec<u8>,
    pub segments: Vec<Vec<u8>>,
    pub timescale: u32,
    pub total_duration: u64,
    pub segment_durations: Vec<u32>,
    pub sample_rate: u32,
    pub codecs: String,
    pub bandwidth: u32,
}

impl FragmentedMp4 {
    /// Total in-memory size of the init and media segments.
    pub(crate) fn byte_len(&self) -> usize {
        self.init.len() + self.segments.iter().map(Vec::len).sum::<usize>()
    }

    /// Renders a static DASH MPD manifest describing `init` and `segments`.
    pub(crate) fn mpd_xml(
        &self,
        init_url: &str,
        media_template: &str,
        codecs_override: Option<&str>,
    ) -> String {
        let secs = self.total_duration as f64 / f64::from(self.timescale.max(1));
        let codecs = xml_attr(codecs_override.unwrap_or(&self.codecs));
        let init_esc = xml_attr(init_url);
        let media_esc = xml_attr(media_template);
        let mut timeline = String::new();
        for (i, (dur, count)) in runs(self.segment_durations.iter().copied())
            .into_iter()
            .enumerate()
        {
            timeline.push_str("<S ");
            if i == 0 {
                timeline.push_str("t=\"0\" ");
            }
            timeline.push_str(&format!("d=\"{dur}\""));
            if count > 1 {
                timeline.push_str(&format!(" r=\"{}\"", count - 1));
            }
            timeline.push_str("/>");
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" mediaPresentationDuration=\"PT{secs:.3}S\" minBufferTime=\"PT2S\" profiles=\"urn:mpeg:dash:profile:isoff-on-demand:2011\">\
<Period id=\"0\">\
<AdaptationSet id=\"0\" contentType=\"audio\" mimeType=\"audio/mp4\" segmentAlignment=\"true\">\
<Representation id=\"0\" codecs=\"{codecs}\" bandwidth=\"{}\" audioSamplingRate=\"{}\">\
<SegmentTemplate timescale=\"{}\" initialization=\"{init_esc}\" media=\"{media_esc}\" startNumber=\"1\">\
<SegmentTimeline>{timeline}</SegmentTimeline>\
</SegmentTemplate>\
</Representation>\
</AdaptationSet>\
</Period>\
</MPD>",
            self.bandwidth, self.sample_rate, self.timescale
        )
    }
}

fn xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn track_id_of(tkhd: &[u8]) -> Option<u32> {
    let at = if *tkhd.first()? == 1 { 4 + 16 } else { 4 + 8 };
    u32_at(tkhd, at)
}

fn with_timescale_and_duration(
    kind: &[u8; 4],
    body: &[u8],
    scale: u32,
    duration: u64,
) -> Option<Vec<u8>> {
    let v1 = *body.first()? == 1;
    let scale_at = if v1 { 4 + 16 } else { 4 + 8 };
    let (dur_at, width) = duration_field(kind, body)?;
    let mut b = body.to_vec();
    if b.len() < scale_at + 4 {
        return None;
    }
    b[scale_at..scale_at + 4].copy_from_slice(&scale.to_be_bytes());
    if width == 4 {
        b[dur_at..dur_at + 4].copy_from_slice(&u32::try_from(duration).ok()?.to_be_bytes());
    } else {
        b[dur_at..dur_at + 8].copy_from_slice(&duration.to_be_bytes());
    }
    Some(boxed(kind, &b))
}

fn is_audio_trak(trak: &[u8]) -> bool {
    let Some(tboxes) = children(trak) else {
        return false;
    };
    let Some((_, mdia)) = child(&tboxes, b"mdia") else {
        return false;
    };
    let Some(mboxes) = children(mdia) else {
        return false;
    };
    let Some((_, hdlr)) = child(&mboxes, b"hdlr") else {
        return false;
    };
    hdlr.get(8..12) == Some(b"soun")
}

/// Reads an ISO 14496-1 base descriptor length (up to 4 variable-length bytes).
fn read_desc_len(buf: &[u8], pos: &mut usize) -> Option<usize> {
    let mut len = 0usize;
    for _ in 0..4 {
        let b = *buf.get(*pos)?;
        *pos += 1;
        len = (len << 7) | usize::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Some(len);
        }
    }
    Some(len)
}

/// Extracts `(objectTypeIndication, audioObjectType)` from an `esds` box body.
fn parse_esds_codec(esds: &[u8]) -> Option<(u8, u8)> {
    let mut pos = 4; // skip full-box version + flags
    let mut oti = None;
    let mut aot = None;
    while pos < esds.len() {
        let tag = *esds.get(pos)?;
        pos += 1;
        let len = read_desc_len(esds, &mut pos)?;
        let end = pos.checked_add(len)?.min(esds.len());
        match tag {
            0x03 => {
                // ES_Descriptor: ES_ID(2) + flags(1) + optional fields, then nested descriptors.
                if pos + 3 > end {
                    break;
                }
                let flags = esds[pos + 2];
                pos += 3;
                if flags & 0x80 != 0 {
                    pos = pos.checked_add(2)?;
                }
                if flags & 0x40 != 0 {
                    let url_len = usize::from(*esds.get(pos)?);
                    pos = pos.checked_add(1 + url_len)?;
                }
                if flags & 0x20 != 0 {
                    pos = pos.checked_add(2)?;
                }
            }
            0x04 => {
                // DecoderConfigDescriptor: objectTypeIndication(1) + streamType(1) + bufferSizeDB(3) + maxBitrate(4) + avgBitrate(4)
                if pos + 13 > end {
                    break;
                }
                oti = Some(esds[pos]);
                pos += 13;
            }
            0x05 => {
                // DecoderSpecificInfo: AudioSpecificConfig (top 5 bits = audioObjectType)
                if pos < end {
                    aot = Some(esds[pos] >> 3);
                }
                break;
            }
            _ => pos = end,
        }
    }
    Some((oti.unwrap_or(0x40), aot.unwrap_or(2)))
}

fn parse_stsd_audio(stsd: &[u8], fallback_sr: u32) -> (u32, String) {
    let Some(entries) = stsd.get(8..).and_then(children) else {
        return (fallback_sr, "mp4a.40.2".to_string());
    };
    let Some((kind, _, body)) = entries.first() else {
        return (fallback_sr, "mp4a.40.2".to_string());
    };
    let sr = u32_at(body, 24)
        .map(|v| v >> 16)
        .filter(|&sr| sr > 0)
        .unwrap_or(fallback_sr);
    let codec = match kind {
        b"mp4a" => {
            let parsed = body
                .get(28..)
                .and_then(children)
                .and_then(|c| child(&c, b"esds").map(|(_, b)| b))
                .and_then(parse_esds_codec);
            match parsed {
                Some((oti, aot)) if aot > 0 => format!("mp4a.{oti:02x}.{aot}"),
                _ => "mp4a.40.2".to_string(),
            }
        }
        b"fLaC" => "flac".to_string(),
        b"Opus" => "opus".to_string(),
        _ => String::from_utf8_lossy(kind).into_owned(),
    };
    (sr, codec)
}

/// Reads `(file_offset, byte_size, duration)` for every sample of a progressive MP4 track.
fn read_progressive_samples(
    stbl_boxes: &[Child<'_>],
    bytes_len: usize,
) -> Result<Vec<(usize, usize, u32)>, String> {
    let bad = |msg: &str| format!("MP4: {msg}");
    let (_, stts) = child(stbl_boxes, b"stts").ok_or_else(|| bad("missing stts"))?;
    let stts_count = u32_at(stts, 4).ok_or_else(|| bad("bad stts"))? as usize;
    let mut durations = Vec::new();
    for i in 0..stts_count {
        let base = 8 + i * 8;
        let run = u32_at(stts, base).ok_or_else(|| bad("truncated stts"))? as usize;
        let delta = u32_at(stts, base + 4).ok_or_else(|| bad("truncated stts"))?;
        if durations.len().saturating_add(run) > MAX_FRAGMENT_SAMPLES {
            return Err(bad("too many samples in stts"));
        }
        durations.extend(std::iter::repeat_n(delta, run));
    }

    let (_, stsz) = child(stbl_boxes, b"stsz").ok_or_else(|| bad("missing stsz"))?;
    let uniform = u32_at(stsz, 4).ok_or_else(|| bad("bad stsz"))?;
    let sample_count = u32_at(stsz, 8).ok_or_else(|| bad("bad stsz"))? as usize;
    if sample_count == 0 || sample_count > MAX_FRAGMENT_SAMPLES {
        return Err(bad("invalid sample count in stsz"));
    }
    let mut sizes = Vec::with_capacity(sample_count);
    if uniform > 0 {
        sizes.resize(sample_count, uniform);
    } else {
        for i in 0..sample_count {
            sizes.push(u32_at(stsz, 12 + i * 4).ok_or_else(|| bad("truncated stsz"))?);
        }
    }
    if durations.len() != sizes.len() {
        return Err(bad("stts/stsz sample count mismatch"));
    }

    let (_, stsc) = child(stbl_boxes, b"stsc").ok_or_else(|| bad("missing stsc"))?;
    let stsc_count = u32_at(stsc, 4).ok_or_else(|| bad("bad stsc"))? as usize;
    if stsc_count == 0 {
        return Err(bad("empty stsc"));
    }
    let mut stsc_entries = Vec::with_capacity(stsc_count);
    let mut prev_first = 0u32;
    for i in 0..stsc_count {
        let base = 8 + i * 12;
        let first_chunk = u32_at(stsc, base).ok_or_else(|| bad("truncated stsc"))?;
        let per_chunk = u32_at(stsc, base + 4).ok_or_else(|| bad("truncated stsc"))?;
        if first_chunk < 1 || first_chunk <= prev_first || per_chunk == 0 {
            return Err(bad("invalid stsc entry"));
        }
        prev_first = first_chunk;
        stsc_entries.push((first_chunk, per_chunk));
    }

    let chunk_offsets: Vec<u64> = if let Some((_, stco)) = child(stbl_boxes, b"stco") {
        let n = u32_at(stco, 4).ok_or_else(|| bad("bad stco"))? as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(u64::from(
                u32_at(stco, 8 + i * 4).ok_or_else(|| bad("truncated stco"))?,
            ));
        }
        out
    } else if let Some((_, co64)) = child(stbl_boxes, b"co64") {
        let n = u32_at(co64, 4).ok_or_else(|| bad("bad co64"))? as usize;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(u64_at(co64, 8 + i * 8).ok_or_else(|| bad("truncated co64"))?);
        }
        out
    } else {
        return Err(bad("missing stco/co64"));
    };
    if chunk_offsets.is_empty() {
        return Err(bad("no chunks in stco/co64"));
    }

    let mut samples = Vec::with_capacity(sample_count);
    let mut sample_idx = 0usize;
    let mut stsc_idx = 0usize;
    for (ci, &chunk_off) in chunk_offsets.iter().enumerate() {
        if sample_idx >= sample_count {
            break;
        }
        let chunk_num = (ci + 1) as u32;
        while stsc_idx + 1 < stsc_entries.len() && stsc_entries[stsc_idx + 1].0 <= chunk_num {
            stsc_idx += 1;
        }
        let per_chunk = stsc_entries[stsc_idx].1 as usize;
        let mut off = chunk_off;
        for _ in 0..per_chunk {
            if sample_idx >= sample_count {
                break;
            }
            let sz = sizes[sample_idx] as usize;
            let start = usize::try_from(off).map_err(|_| bad("sample offset overflow"))?;
            let end = start
                .checked_add(sz)
                .ok_or_else(|| bad("sample end overflow"))?;
            if end > bytes_len {
                return Err(bad("sample runs past end of file"));
            }
            samples.push((start, sz, durations[sample_idx]));
            off = off.saturating_add(sz as u64);
            sample_idx += 1;
        }
    }
    if sample_idx != sample_count {
        return Err(bad("chunks cover fewer samples than stsz"));
    }
    Ok(samples)
}

/// Reads `(file_offset, byte_size, duration)` for every sample of an already-fragmented MP4.
fn read_fragmented_samples(
    bytes: &[u8],
    moov_boxes: &[Child<'_>],
    id: u32,
) -> Result<Vec<(usize, usize, u32)>, String> {
    let bad = |msg: &str| format!("MP4: {msg}");
    let mut trex = Defaults::default();
    if let Some((_, mvex)) = child(moov_boxes, b"mvex") {
        for (kind, _, b) in children(mvex).ok_or_else(|| bad("bad mvex"))? {
            if &kind == b"trex" && u32_at(b, 4) == Some(id) {
                trex = Defaults {
                    description: u32_at(b, 8).ok_or_else(|| bad("bad trex"))?,
                    duration: u32_at(b, 12).ok_or_else(|| bad("bad trex"))?,
                    size: u32_at(b, 16).ok_or_else(|| bad("bad trex"))?,
                };
            }
        }
    }
    let mut raw = Samples::default();
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let mut size =
            u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap_or_default()) as usize;
        let kind: [u8; 4] = bytes[at + 4..at + 8].try_into().unwrap_or_default();
        let mut header = 8;
        if size == 1 {
            size = usize::try_from(u64_at(bytes, at + 8).ok_or_else(|| bad("bad box"))?)
                .map_err(|_| bad("box too big"))?;
            header = 16;
        } else if size == 0 {
            size = bytes.len() - at;
        }
        if size < header || at + size > bytes.len() {
            return Err(bad("truncated top-level box"));
        }
        if &kind == b"moof" {
            read_moof(
                &bytes[at + header..at + size],
                at as u64,
                id,
                trex,
                &mut raw,
            )
            .ok_or_else(|| bad("bad moof"))?;
            if raw.sizes.len() > MAX_FRAGMENT_SAMPLES {
                return Err(bad("too many samples in fragments"));
            }
        }
        at += size;
    }
    if raw.sizes.is_empty() {
        return Err(bad("no samples in fragments"));
    }
    let mut samples = Vec::with_capacity(raw.sizes.len());
    let mut idx = 0usize;
    for (chunk_off, _, count, _) in raw.chunks {
        let mut off = chunk_off;
        for _ in 0..count {
            let sz = *raw.sizes.get(idx).ok_or_else(|| bad("fragment mismatch"))? as usize;
            let dur = *raw
                .durations
                .get(idx)
                .ok_or_else(|| bad("fragment mismatch"))?;
            let start = usize::try_from(off).map_err(|_| bad("sample offset overflow"))?;
            let end = start
                .checked_add(sz)
                .ok_or_else(|| bad("sample end overflow"))?;
            if end > bytes.len() {
                return Err(bad("fragment sample runs past end of file"));
            }
            samples.push((start, sz, dur));
            off = off.saturating_add(sz as u64);
            idx += 1;
        }
    }
    Ok(samples)
}

/// Packages a progressive (or already-fragmented) audio MP4 in memory as a CMAF
/// DASH init segment and `segment_secs`-second media segments (`styp`, `moof`,
/// `mdat`), preserving the original `stsd`/`esds` and encoder delay (`elst`)
/// without decoding or re-encoding any samples.
pub(crate) fn fragment_mp4(bytes: &[u8], segment_secs: u32) -> Result<FragmentedMp4, String> {
    let bad = |msg: &str| format!("MP4: {msg}");
    if bytes.is_empty() || bytes.len() > MAX_FRAGMENT_INPUT_BYTES {
        return Err(bad("input size out of range"));
    }
    let top = children(bytes).ok_or_else(|| bad("invalid MP4 box structure"))?;
    let (_, moov) = child(&top, b"moov").ok_or_else(|| bad("missing moov"))?;
    let moov_boxes = children(moov).ok_or_else(|| bad("invalid moov"))?;
    let _ = child(&moov_boxes, b"mvhd").ok_or_else(|| bad("missing mvhd"))?;
    let (_, trak) = moov_boxes
        .iter()
        .find(|(k, _, b)| k == b"trak" && is_audio_trak(b))
        .or_else(|| moov_boxes.iter().find(|(k, _, _)| k == b"trak"))
        .map(|(_, w, b)| (*w, *b))
        .ok_or_else(|| bad("missing audio trak"))?;
    let trak_boxes = children(trak).ok_or_else(|| bad("invalid trak"))?;
    let (_, tkhd) = child(&trak_boxes, b"tkhd").ok_or_else(|| bad("missing tkhd"))?;
    let id = track_id_of(tkhd).ok_or_else(|| bad("bad tkhd"))?;
    let (_, mdia) = child(&trak_boxes, b"mdia").ok_or_else(|| bad("missing mdia"))?;
    let mdia_boxes = children(mdia).ok_or_else(|| bad("invalid mdia"))?;
    let (_, mdhd) = child(&mdia_boxes, b"mdhd").ok_or_else(|| bad("missing mdhd"))?;
    let media_scale = timescale(mdhd)
        .filter(|&s| s > 0)
        .ok_or_else(|| bad("bad mdhd timescale"))?;
    let (_, minf) = child(&mdia_boxes, b"minf").ok_or_else(|| bad("missing minf"))?;
    let minf_boxes = children(minf).ok_or_else(|| bad("invalid minf"))?;
    let (_, stbl) = child(&minf_boxes, b"stbl").ok_or_else(|| bad("missing stbl"))?;
    let stbl_boxes = children(stbl).ok_or_else(|| bad("invalid stbl"))?;
    let (stsd_whole, stsd_body) = child(&stbl_boxes, b"stsd").ok_or_else(|| bad("missing stsd"))?;
    let (sample_rate, codecs) = parse_stsd_audio(stsd_body, media_scale);

    let has_moof = top.iter().any(|(k, _, _)| k == b"moof");
    let samples = if has_moof {
        read_fragmented_samples(bytes, &moov_boxes, id)?
    } else {
        read_progressive_samples(&stbl_boxes, bytes.len())?
    };

    let total_duration: u64 = samples.iter().map(|(_, _, d)| u64::from(*d)).sum();
    let total_media_bytes: u64 = samples.iter().map(|(_, sz, _)| *sz as u64).sum();
    let default_duration = samples.first().map_or(1024, |(_, _, d)| *d).max(1);
    let bandwidth = if total_duration > 0 {
        ((u128::from(total_media_bytes) * 8 * u128::from(media_scale)) / u128::from(total_duration))
            .clamp(32_000, 100_000_000) as u32
    } else {
        320_000
    };

    // Build CMAF init segment (ftyp + moov with empty sample tables + mvex).
    let ftyp = {
        let mut b = b"iso6".to_vec();
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(b"iso6dashcmfcmp41");
        boxed(b"ftyp", &b)
    };
    let empty_stbl = {
        let mut s = stsd_whole.to_vec();
        s.extend(full_box(b"stts", 0, &[0; 4]));
        s.extend(full_box(b"stsc", 0, &[0; 4]));
        s.extend(full_box(b"stsz", 0, &[0; 8]));
        s.extend(full_box(b"stco", 0, &[0; 4]));
        boxed(b"stbl", &s)
    };
    let mut new_minf = Vec::new();
    for (kind, whole, _) in &minf_boxes {
        if kind == b"stbl" {
            new_minf.extend_from_slice(&empty_stbl);
        } else {
            new_minf.extend_from_slice(whole);
        }
    }
    let mut new_mdia = Vec::new();
    for (kind, whole, body) in &mdia_boxes {
        match kind {
            b"mdhd" => new_mdia.extend(with_duration(kind, body, 0).ok_or_else(|| bad("mdhd"))?),
            b"minf" => new_mdia.extend(boxed(b"minf", &new_minf)),
            _ => new_mdia.extend_from_slice(whole),
        }
    }
    let mut edts = media_time(trak)
        .and_then(|delay| i32::try_from(delay).ok())
        .map(|delay| edit_list(0, delay));
    let mut new_trak = Vec::new();
    for (kind, whole, body) in &trak_boxes {
        match kind {
            b"tkhd" => {
                new_trak.extend(with_duration(kind, body, 0).ok_or_else(|| bad("tkhd"))?);
                if let Some(e) = edts.take() {
                    new_trak.extend(e);
                }
            }
            b"edts" => {}
            b"mdia" => new_trak.extend(boxed(b"mdia", &new_mdia)),
            _ => new_trak.extend_from_slice(whole),
        }
    }
    let mvex = {
        let mehd = full_box_v(b"mehd", 1, 0, &total_duration.to_be_bytes());
        let mut trex = Vec::with_capacity(20);
        for v in [id, 1, default_duration, 0, 0] {
            trex.extend_from_slice(&v.to_be_bytes());
        }
        let mut body = mehd;
        body.extend(full_box(b"trex", 0, &trex));
        boxed(b"mvex", &body)
    };
    let mut new_moov = Vec::new();
    let mut trak_written = false;
    for (kind, whole, body) in &moov_boxes {
        match kind {
            b"mvhd" => new_moov.extend(
                with_timescale_and_duration(kind, body, media_scale, 0)
                    .ok_or_else(|| bad("mvhd"))?,
            ),
            b"trak" if !trak_written => {
                new_moov.extend(boxed(b"trak", &new_trak));
                trak_written = true;
            }
            b"trak" | b"mvex" => {}
            _ => new_moov.extend_from_slice(whole),
        }
    }
    new_moov.extend_from_slice(&mvex);
    let mut init = ftyp;
    init.extend(boxed(b"moov", &new_moov));

    // Group samples into ~segment_secs media segments (styp + moof + mdat).
    let target_ticks = u64::from(media_scale).saturating_mul(u64::from(segment_secs.max(1)));
    let styp = {
        let mut b = b"msdh".to_vec();
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(b"msdhmsixcmfc");
        boxed(b"styp", &b)
    };
    let mut segments = Vec::new();
    let mut segment_durations = Vec::new();
    let mut seg_start_idx = 0usize;
    let mut base_decode_time = 0u64;
    let mut seq = 1u32;
    while seg_start_idx < samples.len() {
        let mut seg_end_idx = seg_start_idx;
        let mut seg_dur = 0u64;
        let mut seg_bytes = 0usize;
        while seg_end_idx < samples.len() {
            let (_, sz, dur) = samples[seg_end_idx];
            seg_dur = seg_dur.saturating_add(u64::from(dur));
            seg_bytes = seg_bytes.saturating_add(sz);
            seg_end_idx += 1;
            if seg_dur >= target_ticks {
                break;
            }
        }
        let slice = &samples[seg_start_idx..seg_end_idx];
        let build_moof = |data_offset: i32| {
            let mfhd = full_box(b"mfhd", 0, &seq.to_be_bytes());
            let tfhd = full_box(b"tfhd", 0x02_0000, &id.to_be_bytes());
            let tfdt = full_box_v(b"tfdt", 1, 0, &base_decode_time.to_be_bytes());
            let mut trun_body = Vec::with_capacity(8 + slice.len() * 8);
            trun_body.extend_from_slice(&(slice.len() as u32).to_be_bytes());
            trun_body.extend_from_slice(&data_offset.to_be_bytes());
            for &(_, sz, dur) in slice {
                trun_body.extend_from_slice(&dur.to_be_bytes());
                trun_body.extend_from_slice(&(sz as u32).to_be_bytes());
            }
            let trun = full_box(b"trun", 0x00_0301, &trun_body);
            let mut traf_body = tfhd;
            traf_body.extend_from_slice(&tfdt);
            traf_body.extend_from_slice(&trun);
            let mut moof_body = mfhd;
            moof_body.extend(boxed(b"traf", &traf_body));
            boxed(b"moof", &moof_body)
        };
        let moof_len = build_moof(0).len();
        let data_offset = i32::try_from(moof_len + 8).map_err(|_| bad("segment too big"))?;
        let moof = build_moof(data_offset);
        let mut payload = Vec::with_capacity(seg_bytes);
        for &(off, sz, _) in slice {
            payload.extend_from_slice(&bytes[off..off + sz]);
        }
        let mdat = boxed(b"mdat", &payload);
        let mut seg = Vec::with_capacity(styp.len() + moof.len() + mdat.len());
        seg.extend_from_slice(&styp);
        seg.extend_from_slice(&moof);
        seg.extend_from_slice(&mdat);
        segments.push(seg);
        segment_durations.push(u32::try_from(seg_dur).unwrap_or(u32::MAX));
        base_decode_time = base_decode_time.saturating_add(seg_dur);
        seg_start_idx = seg_end_idx;
        seq += 1;
    }

    Ok(FragmentedMp4 {
        init,
        segments,
        timescale: media_scale,
        total_duration,
        segment_durations,
        sample_rate,
        codecs,
        bandwidth,
    })
}

/// A made-up DASH download as TIDAL's CMAF segments join: an
/// initialisation segment (`ftyp`, `moov` with a 16-bit PCM track, an edit
/// list skipping 1024 samples of encoder delay, `mvex`) and two media
/// segments (a `styp`, `moof`, `mdat` each). The first fragment takes its
/// sample sizes from `trex`, the second its durations from `tfhd`. Returns
/// the file and its samples' bytes, in order.
#[cfg(test)]
pub(super) fn made_up_dash() -> (Vec<u8>, Vec<Vec<u8>>) {
    let fb = |kind: &[u8; 4], flags: u32, body: &[u8]| full_box(kind, flags, body);
    let cat = |parts: &[Vec<u8>]| parts.concat();
    let mut ftyp = b"iso6".to_vec();
    ftyp.extend_from_slice(&[0, 0, 0, 0]);
    ftyp.extend_from_slice(b"iso6dashcmfc");
    let mut mvhd = vec![0; 8];
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    mvhd.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 0, 1, 0]);
    mvhd.extend_from_slice(&[0; 10 + 36 + 24]);
    mvhd.extend_from_slice(&2u32.to_be_bytes());
    let mut tkhd = vec![0; 8];
    tkhd.extend_from_slice(&1u32.to_be_bytes());
    tkhd.extend_from_slice(&[0; 4 + 4 + 8 + 4]);
    tkhd.extend_from_slice(&[1, 0, 0, 0]);
    tkhd.extend_from_slice(&[0; 36 + 8]);
    let mut elst = 1u32.to_be_bytes().to_vec();
    elst.extend_from_slice(&0u32.to_be_bytes());
    elst.extend_from_slice(&1024u32.to_be_bytes());
    elst.extend_from_slice(&[0, 1, 0, 0]);
    let mut mdhd = vec![0; 8];
    mdhd.extend_from_slice(&44100u32.to_be_bytes());
    mdhd.extend_from_slice(&[0, 0, 0, 0, 0x55, 0xC4, 0, 0]);
    let mut hdlr = vec![0; 4];
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0; 13]);
    let mut sowt = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    sowt.extend_from_slice(&[0, 1, 0, 16, 0, 0, 0, 0]);
    sowt.extend_from_slice(&(44100u32 << 16).to_be_bytes());
    let mut stsd = 1u32.to_be_bytes().to_vec();
    stsd.extend(boxed(b"sowt", &sowt));
    let stbl = boxed(
        b"stbl",
        &cat(&[
            fb(b"stsd", 0, &stsd),
            fb(b"stts", 0, &[0; 4]),
            fb(b"stsc", 0, &[0; 4]),
            fb(b"stsz", 0, &[0; 8]),
            fb(b"stco", 0, &[0; 4]),
        ]),
    );
    let mut dref = 1u32.to_be_bytes().to_vec();
    dref.extend(fb(b"url ", 1, &[]));
    let minf = boxed(
        b"minf",
        &cat(&[
            fb(b"smhd", 0, &[0; 4]),
            boxed(b"dinf", &fb(b"dref", 0, &dref)),
            stbl,
        ]),
    );
    let mdia = boxed(
        b"mdia",
        &cat(&[fb(b"mdhd", 0, &mdhd), fb(b"hdlr", 0, &hdlr), minf]),
    );
    let trak = boxed(
        b"trak",
        &cat(&[
            fb(b"tkhd", 3, &tkhd),
            boxed(b"edts", &fb(b"elst", 0, &elst)),
            mdia,
        ]),
    );
    let mut trex = Vec::new();
    for v in [1u32, 1, 1024, 4, 0] {
        trex.extend_from_slice(&v.to_be_bytes());
    }
    let moov = boxed(
        b"moov",
        &cat(&[
            fb(b"mvhd", 0, &mvhd),
            trak,
            boxed(b"mvex", &fb(b"trex", 0, &trex)),
        ]),
    );
    let mut file = cat(&[boxed(b"ftyp", &ftyp), moov]);
    let samples: Vec<Vec<u8>> = vec![
        b"aaaa".to_vec(),
        b"bbbb".to_vec(),
        b"cccc".to_vec(),
        b"dddd".to_vec(),
        b"eeeeffff".to_vec(),
    ];
    let durations: Vec<u8> = [1024u32, 1024, 1024]
        .iter()
        .flat_map(|d| d.to_be_bytes())
        .collect();
    let sizes: Vec<u8> = [4u32, 8].iter().flat_map(|d| d.to_be_bytes()).collect();
    // (tfhd flags, tfhd fields, trun flags, trun sample fields, samples)
    type Fragment<'a> = (u32, Vec<u8>, u32, Vec<u8>, &'a [Vec<u8>]);
    let fragments: [Fragment; 2] = [
        (0x2_0000, vec![], 0x1 | 0x100, durations, &samples[..3]),
        (
            0x2_0000 | 0x8,
            2048u32.to_be_bytes().to_vec(),
            0x1 | 0x200,
            sizes,
            &samples[3..],
        ),
    ];
    for (seq, (tf_flags, tf_fields, tr_flags, per_sample, data)) in fragments.iter().enumerate() {
        file.extend(boxed(b"styp", b"msdhmsix"));
        let moof = |offset: u32| {
            let mut tfhd = 1u32.to_be_bytes().to_vec();
            tfhd.extend_from_slice(tf_fields);
            let mut trun = (data.len() as u32).to_be_bytes().to_vec();
            trun.extend_from_slice(&offset.to_be_bytes());
            trun.extend_from_slice(per_sample);
            let traf = cat(&[
                fb(b"tfhd", *tf_flags, &tfhd),
                fb(b"tfdt", 0, &[0; 4]),
                fb(b"trun", *tr_flags, &trun),
            ]);
            boxed(
                b"moof",
                &cat(&[
                    fb(b"mfhd", 0, &(seq as u32 + 1).to_be_bytes()),
                    boxed(b"traf", &traf),
                ]),
            )
        };
        let size = moof(0).len() as u32;
        file.extend(moof(size + 8));
        file.extend(boxed(b"mdat", &data.concat()));
    }
    (file, samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::formats::{FormatOptions, FormatReader};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::{StandardTagKey, Value};

    /// The top-level boxes of an MP4: type and body.
    fn top(f: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        children(f)
            .unwrap()
            .into_iter()
            .map(|(k, _, b)| (k, b.to_vec()))
            .collect()
    }

    /// A DASH download becomes a standard MP4, as Luna's
    /// `finalizeDashDownload` makes it: one movie with the whole track's
    /// sample tables and no fragments, the samples as they were and in
    /// order, the encoder delay kept as an edit list (the presentation is
    /// the media less the delay), and the tags `AppleTag` writes (texts,
    /// artists joined with "; ", track and disc numbers, free-form ISRC and
    /// ReplayGain as node-taglib-sharp formats them, the cover).
    #[test]
    fn a_dash_download_becomes_a_tagged_standard_mp4() {
        let dir = std::env::temp_dir().join(format!("tf-dash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Song.m4a");
        let (source, samples) = made_up_dash();
        std::fs::write(&path, &source).unwrap();
        let mut png = Vec::new();
        image::RgbImage::new(2, 3)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let tags = FlacTags {
            comments: [
                "TITLE=Made-up song",
                "TRACKNUMBER=4",
                "YEAR=2021",
                "DATE=2021-05-07",
                "REPLAYGAIN_TRACK_PEAK=0.988",
                "REPLAYGAIN_TRACK_GAIN=-6.125",
                "COMMENT=https://tidal.com/browse/track/5",
                "DISCNUMBER=1",
                "ARTIST=A",
                "ARTIST=B",
                "ISRC=USAAA0000001",
                "ALBUM=Made-up album",
                "ALBUMARTIST=A",
                "TOTALTRACKS=12",
            ]
            .map(String::from)
            .to_vec(),
            cover: Some(png.clone()),
        };
        finalize_dash(&path, Some(&tags)).unwrap();
        assert!(!dir.join("Song.m4a.tmp").exists());
        let out = std::fs::read(&path).unwrap();

        let boxes = top(&out);
        let kinds: Vec<[u8; 4]> = boxes.iter().map(|(k, _)| *k).collect();
        assert_eq!(kinds, [*b"ftyp", *b"moov", *b"mdat"], "a standard MP4");
        let moov_boxes = children(&boxes[1].1).unwrap();
        assert!(child(&moov_boxes, b"mvex").is_none(), "no fragments left");
        let (_, trak) = child(&moov_boxes, b"trak").unwrap();
        let (_, edts) = child(&children(trak).unwrap(), b"edts").unwrap();
        let (_, elst) = child(&children(edts).unwrap(), b"elst").unwrap();
        // 7168 samples at 44.1 kHz less the 1024 of delay, in 1/1000 s.
        assert_eq!(u32_at(elst, 8), Some(139));
        assert_eq!(u32_at(elst, 12), Some(1024));
        let (_, mvhd) = child(&moov_boxes, b"mvhd").unwrap();
        assert_eq!(u32_at(mvhd, 16), Some(139));
        assert_eq!(boxes[2].1, samples.concat());

        let mss = MediaSourceStream::new(
            Box::new(std::io::Cursor::new(out.clone())),
            MediaSourceStreamOptions::default(),
        );
        let mut reader =
            symphonia::default::formats::IsoMp4Reader::try_new(mss, &FormatOptions::default())
                .unwrap();
        let mut read = Vec::new();
        let mut durations = Vec::new();
        while let Ok(p) = reader.next_packet() {
            read.push(p.data.to_vec());
            durations.push(p.dur);
        }
        assert_eq!(read, samples, "every sample, in order");
        assert_eq!(durations, [1024, 1024, 1024, 2048, 2048]);
        let mut meta = reader.metadata();
        let rev = meta.skip_to_latest().expect("the tags are read");
        let tag = |key: StandardTagKey| {
            rev.tags()
                .iter()
                .find(|t| t.std_key == Some(key))
                .map(|t| t.value.to_string())
        };
        assert_eq!(
            tag(StandardTagKey::TrackTitle).as_deref(),
            Some("Made-up song")
        );
        assert_eq!(tag(StandardTagKey::Artist).as_deref(), Some("A; B"));
        assert_eq!(tag(StandardTagKey::AlbumArtist).as_deref(), Some("A"));
        assert_eq!(tag(StandardTagKey::Album).as_deref(), Some("Made-up album"));
        assert_eq!(tag(StandardTagKey::Date).as_deref(), Some("2021"));
        assert_eq!(
            tag(StandardTagKey::Comment).as_deref(),
            Some("https://tidal.com/browse/track/5")
        );
        assert_eq!(tag(StandardTagKey::TrackNumber).as_deref(), Some("4"));
        assert_eq!(tag(StandardTagKey::TrackTotal).as_deref(), Some("12"));
        assert_eq!(tag(StandardTagKey::DiscNumber).as_deref(), Some("1"));
        let free = |name: &str| {
            rev.tags()
                .iter()
                .find(|t| t.key == format!("com.apple.iTunes:{name}"))
                .map(|t| match &t.value {
                    Value::String(s) => s.clone(),
                    v => v.to_string(),
                })
        };
        assert_eq!(free("ISRC").as_deref(), Some("USAAA0000001"));
        assert_eq!(free("REPLAYGAIN_TRACK_GAIN").as_deref(), Some("-6.13 dB"));
        assert_eq!(free("REPLAYGAIN_TRACK_PEAK").as_deref(), Some("0.988000"));
        let cover = rev.visuals().first().expect("the cover");
        assert_eq!(cover.media_type, "image/png");
        assert_eq!(&cover.data[..], &png[..]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file with no fragments (a standard MP4, as TIDAL's AAC files come)
    /// is left as it is.
    #[test]
    fn a_standard_mp4_is_left_as_it_is() {
        let dir = std::env::temp_dir().join(format!("tf-dash-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Song.m4a");
        std::fs::write(&path, made_up_dash().0).unwrap();
        finalize_dash(&path, None).unwrap();
        let plain = std::fs::read(&path).unwrap();
        finalize_dash(&path, Some(&FlacTags::default())).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), plain);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Numbers print as JavaScript's `toFixed` prints them (the exact value
    /// rounded half away from zero) and read as `parseInt` and `parseFloat`
    /// read them.
    #[test]
    fn numbers_read_and_print_as_javascript_does() {
        assert_eq!(js_fixed(-6.125, 2), "-6.13");
        assert_eq!(js_fixed(0.988, 6), "0.988000");
        assert_eq!(js_fixed(1.005, 2), "1.00", "1.005 is a little below");
        assert_eq!(js_fixed(9.999, 2), "10.00");
        assert_eq!(js_fixed(-0.001, 2), "-0.00");
        assert_eq!(js_int(" 12/14"), Some(12));
        assert_eq!(js_int("x"), None);
        assert_eq!(js_float("-8.2"), Some(-8.2));
        assert_eq!(js_float("1e-3dB"), Some(0.001));
        assert_eq!(js_float("."), None);
    }

    /// A progressive MP4 (made by `finalize_dash` from `made_up_dash`) converts
    /// cleanly back into CMAF DASH segments + MPD, preserves the encoder delay
    /// (`elst`), and yields sample-identical packets in symphonia.
    #[test]
    fn fragment_mp4_round_trips_progressive_mp4_into_valid_cmaf_and_mpd() {
        let dir = std::env::temp_dir().join(format!("tf-frag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prog.m4a");
        let (source, samples) = made_up_dash();
        std::fs::write(&path, &source).unwrap();
        finalize_dash(&path, None).unwrap();
        let progressive = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let frag = fragment_mp4(&progressive, 4).expect("fragment progressive MP4");
        assert_eq!(frag.timescale, 44100);
        assert_eq!(frag.total_duration, 7168);
        assert_eq!(frag.segments.len(), 1);
        assert_eq!(frag.segment_durations, vec![7168]);
        let mpd = frag.mpd_xml(
            "https://sp-ad-cf.audio.tidal.com/__tidalfast_dash/tok/init.mp4",
            "https://sp-ad-cf.audio.tidal.com/__tidalfast_dash/tok/seg-$Number$.m4s",
            Some("mp4a.40.2"),
        );
        assert!(mpd.contains("<MPD "), "{mpd}");
        assert!(mpd.contains("codecs=\"mp4a.40.2\""), "{mpd}");
        assert!(mpd.contains("<S t=\"0\" d=\"7168\"/>"), "{mpd}");

        // Joined init + segments decode identically through symphonia.
        let mut joined = frag.init.clone();
        for seg in &frag.segments {
            joined.extend_from_slice(seg);
        }
        let mss = MediaSourceStream::new(
            Box::new(std::io::Cursor::new(joined)),
            MediaSourceStreamOptions::default(),
        );
        let mut reader =
            symphonia::default::formats::IsoMp4Reader::try_new(mss, &FormatOptions::default())
                .unwrap();
        let mut read = Vec::new();
        let mut durations = Vec::new();
        while let Ok(p) = reader.next_packet() {
            read.push(p.data.to_vec());
            durations.push(p.dur);
        }
        assert_eq!(read, samples);
        assert_eq!(durations, [1024, 1024, 1024, 2048, 2048]);
    }

    /// Real AAC audio fixture (`he-aac.mp4`, converted to progressive MP4 first
    /// via `finalize_dash` and also directly fragmented) fragments cleanly into
    /// valid CMAF segments whose `stsd`/`esds` and packets decode through
    /// symphonia with identical payload bytes.
    #[test]
    fn fragment_mp4_preserves_real_aac_esds_and_samples() {
        let raw = include_bytes!("../tidal_engine/fixtures/he-aac.mp4");
        let dir = std::env::temp_dir().join(format!("tf-frag-aac-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("he-aac-prog.m4a");
        std::fs::write(&path, raw).unwrap();
        finalize_dash(&path, None).unwrap();
        let progressive = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        // Confirm `finalize_dash` actually produced a progressive MP4 (no moof).
        assert!(
            children(&progressive)
                .unwrap()
                .iter()
                .all(|(k, _, _)| k != b"moof")
        );

        let from_prog = fragment_mp4(&progressive, 1).expect("fragment progressive AAC");
        let from_frag = fragment_mp4(raw, 1).expect("fragment already-fragmented AAC");
        assert!(
            from_prog.codecs.starts_with("mp4a.40."),
            "{}",
            from_prog.codecs
        );
        assert_eq!(from_prog.total_duration, from_frag.total_duration);
        assert!(!from_prog.segments.is_empty());

        let read_packets = |buf: Vec<u8>| {
            let mss = MediaSourceStream::new(
                Box::new(std::io::Cursor::new(buf)),
                MediaSourceStreamOptions::default(),
            );
            let mut reader =
                symphonia::default::formats::IsoMp4Reader::try_new(mss, &FormatOptions::default())
                    .unwrap();
            let mut pkts = Vec::new();
            while let Ok(p) = reader.next_packet() {
                pkts.push((p.dur, p.data.to_vec()));
            }
            pkts
        };
        let mut joined = from_prog.init.clone();
        for s in &from_prog.segments {
            joined.extend_from_slice(s);
        }
        assert_eq!(read_packets(joined), read_packets(progressive));
    }
}
