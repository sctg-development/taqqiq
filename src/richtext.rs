//! Converts the ERP's formatted texts to plain text.
//!
//! Notes were edited with *TRichView*, a Delphi component with its own format
//! (RVF), after an earlier version of the ERP had used RTF. Only the words matter
//! for consultation, so styles, pictures and tables are dropped.

use crate::nx1::cp1252;
use regex::{Regex, bytes::Regex as BytesRegex};
use std::sync::LazyLock;

/// Header of an RVF text item: `style lines paragraph options x y`.
///
/// A header follows a line break, the end of a binary section, or a Unicode
/// paragraph separator (bytes `29 20`), which ends lines of UTF-16 text.
static ITEM: LazyLock<BytesRegex> = LazyLock::new(|| {
    BytesRegex::new(r"(?-u)(?:^|\n|\x29\x20|[\x00-\x1f])(\d{1,4}) (\d{1,5}) (-?\d{1,4}) (\d{1,5}) -?\d+ -?\d+\r\n").expect("valid regex")
});
/// RTF groups holding definitions rather than text (fonts, colours, metadata).
static RTF_GROUPS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\\(?:fonttbl|colortbl|stylesheet|\*)[^{}]*(?:\{[^{}]*\}[^{}]*)*\}").expect("valid regex")
});
/// RTF control words, in three groups: accented characters (`\'e9`), line breaks,
/// and everything else, which is formatting and disappears.
static RTF_CONTROL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\'([0-9a-fA-F]{2})|\\(par|line)\b ?|\\[a-z]+-?\d* ?|[{}]").expect("valid regex")
});

/// Option bit telling that the lines of an RVF item are UTF-16.
const UNICODE: u32 = 8;

/// Returns the readable text of a long value, whatever its original format.
/// The result is trimmed and may be empty: many notes only hold style tables.
pub fn to_plain(raw: &[u8]) -> String {
    let text = if raw.starts_with(b"-8 ") {
        rvf(raw)
    } else if raw.starts_with(b"{\\rtf") {
        rtf(&cp1252(raw))
    } else {
        cp1252(raw)
    };
    text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "").trim().to_owned()
}

/// Extracts the text items of an RVF document.
///
/// Items are located by their header rather than by parsing the document from the
/// start: tables and binary sections are nested in ways that are not documented,
/// whereas text items look the same everywhere, including inside table cells.
fn rvf(raw: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    // The previous line's terminator may also be the start of the next header,
    // hence a search resuming on it and not after it.
    while let Some(c) = ITEM.captures_at(raw, at) {
        let number = |i: usize| std::str::from_utf8(&c[i]).ok().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let (lines, paragraph, options) = (number(2), number(3), number(4) as u32);
        let mut p = c.get(0).expect("whole match").end();
        // A negative paragraph means "continue on the same line".
        if paragraph >= 0 && !out.is_empty() {
            out.push('\n');
        }
        // The announced number of lines is trusted only within the available bytes.
        for i in 0..lines {
            if p >= raw.len() {
                break;
            }
            if i > 0 {
                out.push('\n');
            }
            let rest = &raw[p..];
            let length = if options & UNICODE != 0 {
                let is_end = |u: &[u8; 2]| u == b"\r\n" || u == b"\x29\x20";
                rest.as_chunks::<2>().0.iter().position(is_end).map_or(rest.len(), |n| n * 2)
            } else {
                rest.windows(2).position(|w| w == b"\r\n").unwrap_or(rest.len())
            };
            let line = &rest[..length];
            if options & UNICODE != 0 {
                out.push_str(&encoding_rs::UTF_16LE.decode_without_bom_handling(line).0);
            } else {
                out.push_str(&cp1252(line));
            }
            p += length + 2;
        }
        at = p.saturating_sub(2).min(raw.len());
    }
    out
}

/// Strips RTF formatting. Definition groups go first, otherwise the font names they
/// contain would appear in the text.
fn rtf(text: &str) -> String {
    let body = RTF_GROUPS.replace_all(text, "");
    RTF_CONTROL
        .replace_all(&body, |c: &regex::Captures| match (c.get(1), c.get(2)) {
            (Some(hex), _) => cp1252(&[u8::from_str_radix(hex.as_str(), 16).unwrap_or(b'?')]),
            (_, Some(_)) => "\n".into(),
            _ => String::new(),
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_kept() {
        assert_eq!(to_plain(b"\r\nZ.I. des Pr\xe9s\r\n\r\n"), "Z.I. des Prés");
    }

    #[test]
    /// Reproduces the layout of real delivery notes, where each line may have its own
    /// encoding depending on when it was typed.
    fn rvf_mixes_ansi_and_utf16_items() {
        let mut raw = b"-8 1 3 1\r\n0 2 0 0 0 0\r\ns/n 1234567\r\nFrance\r\n7 2 0 8 0 0\r\n".to_vec();
        for line in ["Tag", "0 °C"] {
            raw.extend(line.encode_utf16().flat_map(u16::to_le_bytes));
            raw.extend(b"\x29\x20");
        }
        raw.extend(b"9 1 0 0 0 0\r\nend\r\n");
        assert_eq!(to_plain(&raw), "s/n 1234567\nFrance\nTag\n0 °C\nend");
    }

    #[test]
    fn rtf_controls_are_removed() {
        let raw = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}\f0 r\'e9serv\'e9\par fin}";
        assert_eq!(to_plain(raw), "réservé\nfin");
    }
}
