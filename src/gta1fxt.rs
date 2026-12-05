//! Parser and encoder for the GTA1 (and GTA London) `FXT` text format.
//!
//! The decoded file is a sequence of `[name]text` records separated by
//! newlines and terminated by an empty `[]` record, so the key names are part
//! of the file itself. The stored file applies a light obfuscation:
//!
//! * plain bytes are stored as `byte + 1`;
//! * a newline is stored as `0x01`;
//! * bytes from `0xC0` to `0xFF` become two bytes: `0x84` (GTA London style)
//!   or `0xC4` (GTA1 style) followed by the character minus a fixed base;
//! * `0xC3` escapes a byte that the game font cannot display (the original
//!   French file uses it for `oe`);
//! * the first eight bytes are additionally masked with a fixed LCG key;
//! * the file ends with the `[]` terminator.
//!
//! This module supports the EFIGS (Western European) encoding. Japanese files
//! use a three-byte Shift-JIS escape and are rejected with a clear error.

use crate::gxt::{GxtEntry, GxtFile, GxtLanguage, MAX_FILE_SIZE};
use std::collections::BTreeSet;

/// Largest number of records accepted in a GTA1 FXT file.
const MAX_ENTRIES: usize = 100_000;
/// Largest number of bytes accepted in a record name.
const MAX_KEY_BYTES: usize = 1024;
/// Largest number of bytes a single decoded string may contain.
const MAX_STRING_BYTES: usize = 64 * 1024;
/// Largest number of bytes decoded in total.
const MAX_TOTAL_TEXT_BYTES: usize = 32 * 1024 * 1024;

/// GTA London's extended-character prefix. GTA1 reads it too.
const LONDON_PREFIX: u8 = 0x84;
/// GTA1's own extended-character prefix.
const GTA1_PREFIX: u8 = 0xC4;
/// The `C3 9D` escape the original French file uses for `oe`.
const OE_ESCAPE: [u16; 2] = [0xC3, 0x9D];

/// The fixed LCG key that masks the first eight bytes of the file.
const HEADER_MASK: [u8; 8] = [0x64, 0xC7, 0x8D, 0x19, 0x31, 0x61, 0xC1, 0x81];

/// Metadata about the decoded file, plus the layout details needed to save it.
#[derive(Debug, Clone)]
pub struct Gta1Info {
    /// The original encoded name of each record, including `[` and `]`.
    /// Names are not edited, so these are written back verbatim.
    key_values: Vec<Vec<u16>>,
    /// The encoded values of each record's original text.
    text_values: Vec<Vec<u16>>,
    /// The encoded bytes that follow each record's text, usually one newline.
    separators: Vec<Vec<u16>>,
    /// The encoded terminator and any trailing bytes after it.
    footer_values: Vec<u16>,
    /// Which extended-character prefix the file uses for accented letters.
    extended_prefix: u8,
}

/// True when the last two unmasked values are the `[]` terminator.
///
/// The header mask only covers the first eight bytes, so a normal-sized file
/// ends with literal `0x5C 0x5E`; unmasking makes the check work for very
/// small files too.
pub fn looks_like(data: &[u8]) -> bool {
    let Some(last) = data.len().checked_sub(1) else {
        return false;
    };
    if last == 0 {
        return false;
    }
    unmask_byte(data, last - 1) == 0x5C && unmask_byte(data, last) == 0x5E
}

/// Parse a GTA1 FXT file and synthesize an in-memory [`GxtFile`] for it.
///
/// Each `[name]text` record becomes an entry whose key is `name` and whose
/// text is the decoded EFIGS string. [`Gta1Info`] records the layout needed by
/// [`encode`] to write the file back.
pub fn parse(data: &[u8]) -> Result<(GxtFile, Gta1Info), String> {
    if data.len() < 2 {
        return Err(format!(
            "File is too small to be a GTA1 FXT file ({} bytes).",
            data.len()
        ));
    }
    if data.len() > MAX_FILE_SIZE {
        return Err(format!(
            "File is too large for the viewer ({} bytes; limit is {} bytes).",
            data.len(),
            MAX_FILE_SIZE
        ));
    }

    let values = unmask(data);
    let decoded = decode_values(&values)?;
    let bytes = decoded.bytes;
    let spans = decoded.spans;

    let mut entries = Vec::new();
    let mut key_values = Vec::new();
    let mut text_values = Vec::new();
    let mut separators = Vec::new();
    let mut footer_values = Vec::new();
    let mut total_text_bytes = 0usize;
    let mut position = 0usize;

    while position < bytes.len() {
        if bytes[position] != b'[' {
            return Err(format!(
                "Expected a [name] record at byte {position} of the decoded text."
            ));
        }

        let close = bytes[position + 1..]
            .iter()
            .position(|&byte| byte == b']')
            .map(|offset| position + 1 + offset)
            .ok_or_else(|| format!("The record at byte {position} has no closing ] character."))?;
        let key_bytes = &bytes[position + 1..close];
        if key_bytes.len() > MAX_KEY_BYTES {
            return Err(format!(
                "A record name is {} bytes long; the limit is {MAX_KEY_BYTES}.",
                key_bytes.len()
            ));
        }

        // An empty name is the terminator. Everything from here on is the
        // footer, including trailing artefacts such as the 0x1A byte found in
        // the shipped files.
        if key_bytes.is_empty() {
            footer_values.extend_from_slice(&values[spans[position].0..]);
            break;
        }

        if entries.len() >= MAX_ENTRIES {
            return Err(format!("The file has more than {MAX_ENTRIES} records."));
        }

        let next = bytes[close + 1..]
            .iter()
            .position(|&byte| byte == b'[')
            .map(|offset| close + 1 + offset)
            .ok_or_else(|| "The file has no [] terminator record.".to_string())?;

        // The newline immediately before the next name is the record
        // separator, not part of the text.
        let (text_end, separator_values) = if next > close + 1 && bytes[next - 1] == b'\n' {
            let span = spans[next - 1];
            (next - 1, values[span.0..span.1].to_vec())
        } else {
            (next, Vec::new())
        };

        let text_bytes = &bytes[close + 1..text_end];
        if text_bytes.len() > MAX_STRING_BYTES {
            return Err(format!(
                "The record {:?} is longer than the {MAX_STRING_BYTES}-byte limit.",
                String::from_utf8_lossy(key_bytes)
            ));
        }
        total_text_bytes = total_text_bytes.saturating_add(text_bytes.len());
        if total_text_bytes > MAX_TOTAL_TEXT_BYTES {
            return Err(format!(
                "The file decodes to more than {MAX_TOTAL_TEXT_BYTES} bytes of text."
            ));
        }

        let key = decode_cp1252(key_bytes);
        let text = decode_cp1252(text_bytes);

        let mut raw_key = [0u8; 8];
        let raw_key_len = key_bytes.len().min(raw_key.len());
        raw_key[..raw_key_len].copy_from_slice(&key_bytes[..raw_key_len]);

        key_values.push(values[spans[position].0..spans[close].1].to_vec());
        text_values.push(if close + 1 < text_end {
            values[spans[close + 1].0..spans[text_end - 1].1].to_vec()
        } else {
            Vec::new()
        });
        separators.push(separator_values);
        entries.push(GxtEntry {
            key,
            raw_key,
            offset: u32::try_from(close + 1)
                .map_err(|_| "The decoded text offset is too large.".to_string())?,
            raw_units: text_bytes.iter().map(|&byte| u16::from(byte)).collect(),
            speaker: None,
            text,
            markup: false,
            code_unit_bytes: 1,
        });

        position = next;
    }

    if footer_values.is_empty() {
        return Err("The file has no [] terminator record.".to_string());
    }

    let file = GxtFile {
        language: GxtLanguage::Other('?'),
        version: 0,
        tkey_offset: 0,
        tkey_size: 0,
        tdat_offset: 0,
        tdat_size: 0,
        entries,
    };
    let info = Gta1Info {
        key_values,
        text_values,
        separators,
        footer_values,
        extended_prefix: decoded.extended_prefix.unwrap_or(LONDON_PREFIX),
    };
    Ok((file, info))
}

/// Rebuild a GTA1 FXT file from the current entries and its original layout.
///
/// Keys, record separators and the terminator footer are preserved from the
/// loaded file. Only the text is re-encoded, so any edit keeps the game's
/// `[name]` lookup working.
pub fn encode(
    file: &GxtFile,
    info: &Gta1Info,
    modified: &BTreeSet<usize>,
) -> Result<Vec<u8>, String> {
    if file.entries.len() != info.key_values.len()
        || file.entries.len() != info.text_values.len()
        || file.entries.len() != info.separators.len()
    {
        return Err(format!(
            "The GTA1 FXT layout lists {} records but the file has {} entries.",
            info.key_values.len(),
            file.entries.len()
        ));
    }

    let mut writer = Writer::new();
    for (index, entry) in file.entries.iter().enumerate() {
        writer.write_values(&info.key_values[index]);
        if modified.contains(&index) {
            let values = encode_text(&entry.text, info.extended_prefix)
                .map_err(|error| format!("Entry {}: {error}", entry.key))?;
            writer.write_values(&values);
        } else {
            writer.write_values(&info.text_values[index]);
        }
        writer.write_values(&info.separators[index]);
    }
    writer.write_values(&info.footer_values);

    let data = writer.finish();
    if data.len() > MAX_FILE_SIZE {
        return Err(format!(
            "The edited file would be {} bytes; the limit is {MAX_FILE_SIZE}.",
            data.len()
        ));
    }
    Ok(data)
}

/// Check that `text` can be stored in an EFIGS GTA1 FXT file.
pub fn validate_text(text: &str) -> Result<(), String> {
    encode_text(text, LONDON_PREFIX).map(|_| ())
}

/// Encode text as the values that follow a record's name.
fn encode_text(text: &str, extended_prefix: u8) -> Result<Vec<u16>, String> {
    let mut values = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let byte = encoding_byte(ch).ok_or_else(|| {
            format!(
                "character {ch:?} is not available in the Western European \
                 (Windows-1252) character set"
            )
        })?;

        match byte {
            b'\n' => values.push(0x01),
            b'[' => {
                return Err(
                    "the '[' character cannot be stored in GTA1 text because it starts a \
                     record name"
                        .to_string(),
                );
            }
            b'\r' => {
                return Err("carriage returns are not supported; use newlines".to_string());
            }
            0x83 => {
                return Err(
                    "the 'ƒ' character cannot be stored in GTA1 text because it collides \
                     with the extended-character escape"
                        .to_string(),
                );
            }
            0x00..=0x1F | 0x7F => {
                return Err(format!(
                    "control character U+{byte:04X} cannot be stored in GTA1 text"
                ));
            }
            0x9C => values.extend_from_slice(&OE_ESCAPE),
            0xC0..=0xFF => {
                values.push(u16::from(extended_prefix));
                let operand = if extended_prefix == LONDON_PREFIX {
                    u16::from(byte) - 0xC0 + 1
                } else {
                    u16::from(byte) - 0x40 + 1
                };
                values.push(operand);
            }
            _ => values.push(u16::from(byte) + 1),
        }
    }

    if values.len() > MAX_STRING_BYTES {
        return Err(format!(
            "the text encodes to {} bytes; the limit is {MAX_STRING_BYTES}.",
            values.len()
        ));
    }
    Ok(values)
}

/// One decoded byte, a source span, and the extended prefix seen so far.
struct Decoded {
    bytes: Vec<u8>,
    spans: Vec<(usize, usize)>,
    extended_prefix: Option<u8>,
}

/// Decode the unmasked value stream into EFIGS bytes.
fn decode_values(values: &[u16]) -> Result<Decoded, String> {
    let mut bytes = Vec::with_capacity(values.len());
    let mut spans = Vec::with_capacity(values.len());
    let mut extended_prefix = None;
    let mut index = 0usize;

    while index < values.len() {
        let start = index;
        let value = values[index];
        index += 1;

        match value {
            0 => {
                let first = *values
                    .get(index)
                    .ok_or_else(|| "The file ends inside a 0x00 escape.".to_string())?;
                let second = *values
                    .get(index + 1)
                    .ok_or_else(|| "The file ends inside a 0x00 escape.".to_string())?;
                index += 2;
                for operand in [first, second] {
                    let value = operand.checked_sub(1).ok_or_else(|| {
                        "The file contains a 0x00 escape with a 0x00 operand.".to_string()
                    })?;
                    push_decoded(&mut bytes, &mut spans, value, start, index)?;
                }
            }
            0x01 => push_decoded(&mut bytes, &mut spans, u16::from(b'\n'), start, index)?,
            0x84 => {
                let operand = next_value(values, &mut index, "the 0x84 escape")?;
                push_decoded(&mut bytes, &mut spans, operand + 0xC0 - 1, start, index)?;
                extended_prefix.get_or_insert(LONDON_PREFIX);
            }
            0xC3 => {
                let operand = next_value(values, &mut index, "the 0xC3 escape")?;
                let value = operand.checked_sub(1).ok_or_else(|| {
                    "The file contains a 0xC3 escape with a 0x00 operand.".to_string()
                })?;
                push_decoded(&mut bytes, &mut spans, value, start, index)?;
            }
            0xC4 => {
                let operand = next_value(values, &mut index, "the 0xC4 escape")?;
                push_decoded(&mut bytes, &mut spans, operand + 0x40 - 1, start, index)?;
                extended_prefix.get_or_insert(GTA1_PREFIX);
            }
            0xE0..=0xFF => {
                return Err(
                    "This GTA1 FXT file uses Japanese text, which this viewer does not \
                     support yet."
                        .to_string(),
                );
            }
            _ => push_decoded(&mut bytes, &mut spans, value - 1, start, index)?,
        }
    }

    Ok(Decoded {
        bytes,
        spans,
        extended_prefix,
    })
}

fn next_value(values: &[u16], index: &mut usize, what: &str) -> Result<u16, String> {
    let value = *values
        .get(*index)
        .ok_or_else(|| format!("The file ends inside {what}."))?;
    *index += 1;
    Ok(value)
}

fn push_decoded(
    bytes: &mut Vec<u8>,
    spans: &mut Vec<(usize, usize)>,
    value: u16,
    start: usize,
    end: usize,
) -> Result<(), String> {
    let byte = u8::try_from(value)
        .map_err(|_| format!("A decoded character value 0x{value:X} does not fit in a byte."))?;
    bytes.push(byte);
    spans.push((start, end));
    Ok(())
}

/// Undo the eight-byte header mask.
fn unmask_byte(data: &[u8], index: usize) -> u16 {
    if index < HEADER_MASK.len() {
        let key = i32::from(HEADER_MASK[index]);
        (((i32::from(data[index]) - key + 256) % 256) + 1) as u16
    } else {
        u16::from(data[index])
    }
}

fn unmask(data: &[u8]) -> Vec<u16> {
    (0..data.len())
        .map(|index| unmask_byte(data, index))
        .collect()
}

/// Encode values back into the file, re-applying the header mask.
struct Writer {
    data: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self { data: Vec::new() }
    }

    fn write_value(&mut self, value: u16) {
        let position = self.data.len();
        let stored = if position < HEADER_MASK.len() {
            let key = i32::from(HEADER_MASK[position]);
            ((i32::from(value) + key + 256) % 256 - 1) as u8
        } else {
            (value & 0xFF) as u8
        };
        self.data.push(stored);
    }

    fn write_values(&mut self, values: &[u16]) {
        for &value in values {
            self.write_value(value);
        }
    }

    fn finish(self) -> Vec<u8> {
        self.data
    }
}

/// Decode one Windows-1252 byte.
fn decode_byte(byte: u8) -> char {
    match byte {
        0x80 => '\u{20AC}',
        0x81 => '\u{0081}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8D => '\u{008D}',
        0x8E => '\u{017D}',
        0x8F => '\u{008F}',
        0x90 => '\u{0090}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9D => '\u{009D}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        other => char::from_u32(u32::from(other)).expect("every byte is a scalar value"),
    }
}

/// Encode one Unicode character as a Windows-1252 byte.
fn encoding_byte(ch: char) -> Option<u8> {
    Some(match ch {
        '\u{20AC}' => 0x80,
        '\u{0081}' => 0x81,
        '\u{201A}' => 0x82,
        '\u{0192}' => 0x83,
        '\u{201E}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{02C6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{0160}' => 0x8A,
        '\u{2039}' => 0x8B,
        '\u{0152}' => 0x8C,
        '\u{008D}' => 0x8D,
        '\u{017D}' => 0x8E,
        '\u{008F}' => 0x8F,
        '\u{0090}' => 0x90,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{02DC}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{0161}' => 0x9A,
        '\u{203A}' => 0x9B,
        '\u{0153}' => 0x9C,
        '\u{009D}' => 0x9D,
        '\u{017E}' => 0x9E,
        '\u{0178}' => 0x9F,
        other => {
            let code = u32::from(other);
            if code <= 0xFF && !(0x80..=0x9F).contains(&code) {
                code as u8
            } else {
                return None;
            }
        }
    })
}

fn decode_cp1252(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| decode_byte(byte)).collect()
}

/// Build a small GTA1 FXT file from key/text pairs. Test helper, also used by
/// the UI tests.
#[cfg(test)]
pub(crate) fn build_fxt(entries: &[(&str, &str)]) -> Vec<u8> {
    build_fxt_with(entries, LONDON_PREFIX, &[0x5C, 0x5E])
}

#[cfg(test)]
fn build_fxt_with(entries: &[(&str, &str)], prefix: u8, footer: &[u16]) -> Vec<u8> {
    let mut file = GxtFile {
        language: GxtLanguage::Other('?'),
        version: 0,
        tkey_offset: 0,
        tkey_size: 0,
        tdat_offset: 0,
        tdat_size: 0,
        entries: Vec::new(),
    };
    let mut key_values = Vec::new();
    let mut text_values = Vec::new();
    let mut separators = Vec::new();

    for (key, text) in entries {
        let mut raw_key = [0u8; 8];
        let key_bytes = key.as_bytes();
        let raw_key_len = key_bytes.len().min(raw_key.len());
        raw_key[..raw_key_len].copy_from_slice(&key_bytes[..raw_key_len]);

        let mut values = vec![0x5C];
        for byte in key_bytes {
            values.push(u16::from(*byte) + 1);
        }
        values.push(0x5E);

        key_values.push(values);
        text_values
            .push(encode_text(text, prefix).expect("test GTA1 text should be representable"));
        separators.push(vec![0x01]);
        file.entries.push(GxtEntry {
            key: (*key).to_string(),
            raw_key,
            offset: 0,
            raw_units: text.bytes().map(u16::from).collect(),
            speaker: None,
            text: (*text).to_string(),
            markup: false,
            code_unit_bytes: 1,
        });
    }

    let info = Gta1Info {
        key_values,
        text_values,
        separators,
        footer_values: footer.to_vec(),
        extended_prefix: prefix,
    };
    encode(&file, &info, &BTreeSet::new()).expect("test GTA1 FXT should encode")
}

#[cfg(test)]
fn raw_fxt(values: &[u16]) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.write_values(values);
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_records_and_roundtrips_exactly() {
        let data = build_fxt(&[
            ("1001", "Answer the phones.\nSecond line."),
            ("menu", "&Options"),
            ("1002", ""),
        ]);
        let (file, info) = parse(&data).unwrap();

        assert_eq!(file.entries.len(), 3);
        assert_eq!(file.entries[0].key, "1001");
        assert_eq!(file.entries[0].text, "Answer the phones.\nSecond line.");
        assert!(file.entries[0].speaker.is_none());
        assert!(!file.entries[0].markup);
        assert_eq!(file.entries[0].code_unit_bytes, 1);
        assert_eq!(file.entries[1].key, "menu");
        assert_eq!(file.entries[1].text, "&Options");
        assert_eq!(file.entries[2].text, "");

        assert_eq!(encode(&file, &info, &BTreeSet::new()).unwrap(), data);
    }

    #[test]
    fn editing_changes_only_the_edited_text() {
        let data = build_fxt(&[("1001", "Original text"), ("1002", "Untouched")]);
        let (mut file, info) = parse(&data).unwrap();
        file.entries[0].text = "Edited text with a new length".to_string();

        let saved = encode(&file, &info, &BTreeSet::from([0])).unwrap();
        let (reparsed, _info) = parse(&saved).unwrap();
        assert_eq!(reparsed.entries[0].key, "1001");
        assert_eq!(reparsed.entries[0].text, "Edited text with a new length");
        assert_eq!(reparsed.entries[1].text, "Untouched");
    }

    #[test]
    fn both_extended_character_styles_roundtrip() {
        for prefix in [LONDON_PREFIX, GTA1_PREFIX] {
            let data = build_fxt_with(&[("1001", "Café — naïve ÀÉÎÕÜ ß")], prefix, &[0x5C, 0x5E]);
            let (file, info) = parse(&data).unwrap();
            assert_eq!(file.entries[0].text, "Café — naïve ÀÉÎÕÜ ß");
            assert_eq!(info.extended_prefix, prefix);
            assert_eq!(encode(&file, &info, &BTreeSet::new()).unwrap(), data);
        }
    }

    #[test]
    fn latin_ligature_oe_uses_the_french_escape() {
        let data = build_fxt(&[("1001", "œuf")]);
        let (file, info) = parse(&data).unwrap();
        assert_eq!(file.entries[0].text, "œuf");
        assert_eq!(encode(&file, &info, &BTreeSet::new()).unwrap(), data);
    }

    #[test]
    fn preserves_the_shipped_footer_artifact() {
        let data = build_fxt_with(
            &[("1001", "Hello")],
            LONDON_PREFIX,
            &[0x5C, 0x5E, 0x1B, 0x01, 0x5C, 0x5E],
        );
        let (file, info) = parse(&data).unwrap();
        assert_eq!(file.entries.len(), 1);
        assert_eq!(encode(&file, &info, &BTreeSet::new()).unwrap(), data);
    }

    #[test]
    fn preserves_original_escape_bytes_for_untouched_records() {
        // The second record uses the 0x00 escape that this encoder never
        // produces itself. It must survive verbatim when the first record is
        // edited.
        let values = [
            0x5C, 0x32, 0x31, 0x31, 0x32, 0x5E, // [1001]
            0x42, 0x01, // "A" + separator
            0x5C, 0x32, 0x31, 0x31, 0x33, 0x5E, // [1002]
            0x00, 0x41, 0x42, // escaped "@A"
            0x01, 0x5C, 0x5E, // separator + []
        ];
        let data = raw_fxt(&values);
        let (mut file, info) = parse(&data).unwrap();
        assert_eq!(file.entries[0].text, "A");
        assert_eq!(file.entries[1].text, "@A");

        file.entries[0].text = "Edited".to_string();
        let saved = encode(&file, &info, &BTreeSet::from([0])).unwrap();
        assert!(saved
            .ends_with(&[0x5C, 0x32, 0x31, 0x31, 0x33, 0x5E, 0x00, 0x41, 0x42, 0x01, 0x5C, 0x5E,]));

        let (reparsed, _info) = parse(&saved).unwrap();
        assert_eq!(reparsed.entries[1].text, "@A");
    }

    #[test]
    fn rejects_text_the_format_cannot_store() {
        let data = build_fxt(&[("1001", "hello")]);
        let (mut file, info) = parse(&data).unwrap();

        for (text, expected) in [
            ("a[b", "starts a record name"),
            ("a\rb", "carriage returns"),
            ("a\u{0001}b", "control character"),
            ("a\u{0192}b", "extended-character escape"),
            ("a\u{0416}b", "Windows-1252"),
        ] {
            file.entries[0].text = text.to_string();
            let error = encode(&file, &info, &BTreeSet::from([0])).unwrap_err();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn rejects_japanese_files_with_a_clear_error() {
        // [2001] + three-byte Japanese escape + newline + []
        let values = [
            0x5C, 0x33, 0x31, 0x31, 0x33, 0x5E, 0xE9, 0x80, 0x80, 0x01, 0x5C, 0x5E,
        ];
        let error = parse(&raw_fxt(&values)).unwrap_err();
        assert!(error.contains("Japanese"), "{error}");
    }

    #[test]
    fn rejects_files_without_the_terminator() {
        assert!(parse(b"").is_err());
        assert!(parse(b"[1001]hello").is_err());

        let mut data = build_fxt(&[("1001", "hello")]);
        let len = data.len();
        data.truncate(len - 1);
        assert!(parse(&data).is_err());
    }

    #[test]
    fn looks_like_requires_the_terminator() {
        let data = build_fxt(&[("1001", "hello")]);
        assert!(looks_like(&data));
        assert!(!looks_like(b"random bytes"));
        assert!(!looks_like(b""));
    }

    #[test]
    fn survives_a_file_whose_header_covers_the_terminator() {
        // A deliberately tiny file: all six bytes fall under the header mask.
        let values = [0x5C, 0x32, 0x5E, 0x01, 0x5C, 0x5E];
        let data = raw_fxt(&values);
        assert!(looks_like(&data));
        let (file, info) = parse(&data).unwrap();
        assert_eq!(file.entries.len(), 1);
        assert_eq!(file.entries[0].key, "1");
        assert_eq!(file.entries[0].text, "");
        assert_eq!(encode(&file, &info, &BTreeSet::new()).unwrap(), data);
    }
}
