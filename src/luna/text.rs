//! Text in the encodings of the web (the Encoding standard), for a plugin's
//! `TextDecoder` (`js/encoding.js`), and the JSON scripts send.

use encoding_rs::{DecoderResult, Encoding};

/// Reads what a script's `JSON.stringify` wrote. Half of a surrogate pair (a
/// title cut in the middle of an emoji) is no character, and one of them made
/// the whole JSON unreadable: it is U+FFFD here, which is what a page shows
/// for it.
pub fn from_script<T: serde::de::DeserializeOwned>(json: &str) -> serde_json::Result<T> {
    serde_json::from_str(json).or_else(|e| match halves_replaced(json) {
        Some(json) => serde_json::from_str(&json),
        None => Err(e),
    })
}

/// `json` with `\ufffd` for each half of a surrogate pair on its own, if it
/// has any.
fn halves_replaced(json: &str) -> Option<String> {
    let unit = |at: usize| {
        let hex = json.get(at..at + 6)?.strip_prefix("\\u")?;
        u16::from_str_radix(hex, 16).ok()
    };
    let mut out = String::new();
    let (mut done, mut at) = (0, 0);
    while let Some(n) = json[at..].find('\\') {
        at += n;
        match unit(at) {
            Some(0xd800..=0xdbff) if matches!(unit(at + 6), Some(0xdc00..=0xdfff)) => at += 12,
            Some(0xd800..=0xdfff) => {
                out.push_str(&json[done..at]);
                out.push_str("\\ufffd");
                at += 6;
                done = at;
            }
            // The character after the backslash may be another one.
            _ => at += 1 + json[at + 1..].chars().next().map_or(0, char::len_utf8),
        }
    }
    (done > 0).then(|| out + &json[done..])
}

/// The name of the encoding `label` stands for (`latin1` is
/// `windows-1252`), as `TextDecoder` reports it.
pub fn name(label: &str) -> Option<String> {
    Encoding::for_label_no_replacement(label.as_bytes()).map(|e| e.name().to_ascii_lowercase())
}

/// `bytes` as text. `last`: nothing follows, so a character that is not
/// complete is an error. Errors become U+FFFD; with `fatal` the answer is
/// `None` then. A byte order mark stays.
pub fn decode(
    label: &str,
    bytes: &[u8],
    last: bool,
    fatal: bool,
) -> Result<Option<String>, String> {
    let encoding = Encoding::for_label_no_replacement(label.as_bytes())
        .ok_or_else(|| format!("RangeError: no encoding {label}"))?;
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let room = if fatal {
        decoder.max_utf8_buffer_length_without_replacement(bytes.len())
    } else {
        decoder.max_utf8_buffer_length(bytes.len())
    };
    let mut text = String::with_capacity(room.ok_or("RangeError: the text is too large")?);
    if fatal {
        let (result, _) = decoder.decode_to_string_without_replacement(bytes, &mut text, last);
        if matches!(result, DecoderResult::Malformed(..)) {
            return Ok(None);
        }
    } else {
        let _ = decoder.decode_to_string(bytes, &mut text, last);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_name_their_encodings() {
        for (label, want) in [
            ("latin1", Some("windows-1252")),
            ("UTF8", Some("utf-8")),
            ("utf-16", Some("utf-16le")),
            ("sjis", Some("shift_jis")),
            ("ks_c_5601-1987", Some("euc-kr")),
            ("gb2312", Some("gbk")),
            ("replacement", None),
            ("no-such", None),
        ] {
            assert_eq!(name(label).as_deref(), want, "{label}");
        }
    }

    #[test]
    fn legacy_text_is_decoded_and_a_fatal_decoder_refuses_errors() {
        let text = |label, bytes: &[u8]| decode(label, bytes, true, false).unwrap().unwrap();
        assert_eq!(text("euc-kr", b"\xc7\xd1\xb1\xdb"), "한글");
        assert_eq!(text("shift_jis", b"\x93\xfa\x96{"), "日本");
        assert_eq!(text("windows-1252", b"\x80\xe9"), "€é");
        assert_eq!(text("utf-16be", b"\0a\x20\xac"), "a€");
        assert_eq!(text("utf-8", b"a\xf0\x9f\x98"), "a\u{fffd}");
        assert_eq!(decode("utf-8", b"a\xf0\x9f\x98", true, true), Ok(None));
        assert_eq!(decode("euc-kr", b"\xc7", true, true), Ok(None));
        // The start of a character is no error while more may come.
        assert_eq!(
            decode("euc-kr", b"\xc7", false, true),
            Ok(Some(String::new()))
        );
        assert!(decode("no-such", b"", true, false).is_err());
    }

    #[test]
    fn half_a_surrogate_pair_is_no_reason_to_read_nothing() {
        let read = |json: &str| from_script::<String>(json).ok();
        for (json, text) in [
            (r#""cut \ud83d""#, "cut \u{fffd}"),
            (r#""\udd0a\ud83d\ud83dx""#, "\u{fffd}\u{fffd}\u{fffd}x"),
            (r#""\ud83d\udd0a \ud83d""#, "\u{1f50a} \u{fffd}"),
            // A backslash and letters, not an escape.
            (r#""\\ud83d \ud83d\\""#, "\\ud83d \u{fffd}\\"),
            (r#""plain \u00e9 \"""#, "plain \u{e9} \""),
        ] {
            assert_eq!(read(json).as_deref(), Some(text), "{json}");
        }
        for broken in ["", "\\", r#""\ud83d"#, r#""\ud8""#, r#""\ud83d\"#] {
            assert_eq!(read(broken), None, "{broken}");
        }
    }
}
