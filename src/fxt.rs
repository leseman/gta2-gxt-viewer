//! Read-only parser for the PlayStation GTA2 `FXT` text format.
//!
//! The PSX release of GTA2 stores its game text in `.FXT` files. No public
//! documentation of the format exists; this module implements the layout
//! reverse-engineered from the files that ship with the game.
//!
//! Layout (all integers little-endian, chunks tiled back to back):
//!
//! ```text
//! "TKEY" + u32 byte size + u32 byte offsets, in key order. The keys
//!                          themselves are not stored in the file.
//! "CTRN" + u32 byte size + u16 code units. Index 0 is the terminator.
//! "PHRZ" + u32 bits per symbol + u32 phrase count + bitstream of CTRN
//!          indices; symbol 0 terminates a phrase. Phrase 0 is empty and
//!          the phrases are stored alphabetically.
//! "STRN" + u32 bits per symbol + u32 string count + bitstream of phrase
//!          indices; symbol 0 terminates a string. A string is the phrases
//!          it references, joined with a single space.
//! ```
//!
//! Both bit streams are packed most-significant bit first. TKEY holds byte
//! offsets into the decompressed text buffer (2 bytes per code unit,
//! NUL-terminated), one per string in key order. The multiset of offsets is
//! exactly the cumulative lengths of the strings in storage order, which
//! this parser checks.
//!
//! Text uses the same GTA2 character codes as the PC `.gxt` format. A string
//! may start with a lowercase letter from `k l m n r s y z` that names the
//! faction speaking the line; these match the low bytes of the PC format's
//! leading `0x216x` speaker codes and are mapped onto [`GxtSpeaker`] here.
//!
//! Everything is decoded into memory, so the parser enforces the same kinds
//! of limits as the GXT parser.

use crate::gxt::{GxtEntry, GxtFile, GxtLanguage, GxtSpeaker, MAX_FILE_SIZE};

/// Largest number of strings accepted in an FXT file.
const MAX_STRINGS: usize = 200_000;
/// Largest number of phrases accepted in an FXT file.
const MAX_PHRASES: usize = 4_000_000;
/// Largest number of code units accepted in the CTRN table.
const MAX_CTRN_UNITS: usize = 65_536;
/// Largest number of code units a single decoded string may produce.
const MAX_STRING_UNITS: usize = 64 * 1024;
/// Largest number of code units decoded in total.
const MAX_TOTAL_TEXT_UNITS: usize = 32 * 1024 * 1024;

/// Metadata about the decoded file, for display in the UI.
#[derive(Debug, Clone)]
pub struct FxtInfo {
    pub phrase_count: usize,
    pub string_bits: u32,
    pub phrase_bits: u32,
    pub char_count: usize,
}

/// Parse an FXT file and synthesize an in-memory [`GxtFile`] for it.
///
/// The synthesized key of each entry is its zero-padded string index, since
/// the real keys are not stored in the file. Faction prefixes become the
/// matching GXT speaker codes so the rest of the viewer works unchanged.
/// The result is meant for display and export only; it must not be saved
/// back, because the phrase compression cannot be reproduced losslessly
/// from the entries alone.
pub fn parse(data: &[u8]) -> Result<(GxtFile, FxtInfo), String> {
    if data.len() < 4 + 8 {
        return Err(format!(
            "File is too small to be an FXT file ({} bytes).",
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

    let mut offset = 0usize;
    let tkey = take_chunk(data, &mut offset, b"TKEY")?;
    let ctrn = take_chunk(data, &mut offset, b"CTRN")?;
    let phrz = take_chunk(data, &mut offset, b"PHRZ")?;
    let strn = take_chunk(data, &mut offset, b"STRN")?;
    if offset != data.len() {
        return Err(format!(
            "Unexpected trailing data after the STRN chunk ({} bytes).",
            data.len() - offset
        ));
    }

    let tkey = parse_tkey(tkey)?;
    let ctrn = parse_ctrn(ctrn)?;
    let (phrase_bits, phrase_count, phrase_data) = parse_section_header(phrz, "PHRZ")?;
    let (string_bits, string_count, string_data) = parse_section_header(strn, "STRN")?;

    if phrase_bits == 0 || phrase_bits > 16 {
        return Err(format!(
            "PHRZ uses an invalid symbol width of {phrase_bits} bits."
        ));
    }
    if string_bits == 0 || string_bits > 16 {
        return Err(format!(
            "STRN uses an invalid symbol width of {string_bits} bits."
        ));
    }
    if phrase_count > MAX_PHRASES {
        return Err(format!(
            "File declares {phrase_count} phrases; the viewer limit is {MAX_PHRASES}."
        ));
    }
    if string_count > MAX_STRINGS {
        return Err(format!(
            "File declares {string_count} strings; the viewer limit is {MAX_STRINGS}."
        ));
    }
    if ctrn.len() > (1usize << phrase_bits) {
        return Err(format!(
            "CTRN holds {} entries but PHRZ symbols are only {phrase_bits} bits wide.",
            ctrn.len()
        ));
    }
    if phrase_count > (1usize << string_bits) {
        return Err(format!(
            "PHRZ holds {phrase_count} phrases but STRN symbols are only {string_bits} bits wide."
        ));
    }
    if tkey.len() != string_count {
        return Err(format!(
            "TKEY lists {} offsets but STRN declares {string_count} strings.",
            tkey.len()
        ));
    }

    let phrases = decode_phrases(phrase_data, phrase_bits, &ctrn, phrase_count)?;
    let strings = decode_strings(string_data, string_bits, &phrases, string_count)?;

    // Validate the decoded text against the TKEY index: the multiset of
    // offsets must equal the cumulative lengths of the decoded strings.
    let mut cumulative = Vec::with_capacity(strings.len());
    let mut position = 0u32;
    let mut total_units = 0usize;
    for string in &strings {
        cumulative.push(position);
        let units = string.chars().count() + 1; // +1 for the terminator
        total_units = total_units.saturating_add(units);
        position = position
            .checked_add((units as u32).saturating_mul(2))
            .ok_or_else(|| "Decompressed text size overflows the address space.".to_string())?;
    }
    if total_units > MAX_TOTAL_TEXT_UNITS {
        return Err(format!(
            "File decodes to more than {MAX_TOTAL_TEXT_UNITS} code units of text."
        ));
    }
    let mut sorted_offsets = tkey.clone();
    sorted_offsets.sort_unstable();
    if sorted_offsets != cumulative {
        return Err(
            "Decoded strings do not match the TKEY offset table; the file may be corrupt."
                .to_string(),
        );
    }

    let entries = strings
        .into_iter()
        .zip(cumulative)
        .enumerate()
        .map(|(index, (raw, offset))| decode_entry(index, offset, raw))
        .collect::<Vec<_>>();

    let info = FxtInfo {
        phrase_count: phrases.len(),
        string_bits,
        phrase_bits,
        char_count: ctrn.len(),
    };

    let file = GxtFile {
        language: GxtLanguage::Other('?'),
        version: 0,
        tkey_offset: 0,
        tkey_size: 0,
        tdat_offset: 0,
        tdat_size: 0,
        entries,
    };
    Ok((file, info))
}

fn take_chunk<'a>(
    data: &'a [u8],
    offset: &mut usize,
    expected: &[u8; 4],
) -> Result<&'a [u8], String> {
    let name = String::from_utf8_lossy(expected);
    let header = data
        .get(*offset..*offset + 8)
        .ok_or_else(|| format!("Unexpected end of file inside the {name} chunk."))?;
    if &header[..4] != expected {
        return Err(format!(
            "Expected the {name} chunk at offset 0x{offset:X} but found {}.",
            String::from_utf8_lossy(&header[..4])
        ));
    }
    let size =
        u32::from_le_bytes(header[4..8].try_into().expect("slice length checked above")) as usize;
    let start = *offset + 8;
    let end = start
        .checked_add(size)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| format!("The {name} chunk extends past the end of the file."))?;
    *offset = end;
    Ok(&data[start..end])
}

fn parse_tkey(data: &[u8]) -> Result<Vec<u32>, String> {
    if !data.len().is_multiple_of(4) {
        return Err(format!(
            "TKEY size {} is not a multiple of 4 bytes.",
            data.len()
        ));
    }
    Ok(data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}

fn parse_ctrn(data: &[u8]) -> Result<Vec<u16>, String> {
    if !data.len().is_multiple_of(2) {
        return Err(format!(
            "CTRN size {} is not a multiple of 2 bytes.",
            data.len()
        ));
    }
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .collect();
    if units.is_empty() {
        return Err("CTRN is empty.".to_string());
    }
    if units[0] != 0 {
        return Err("CTRN does not start with the terminator code unit (0x0000).".to_string());
    }
    if units.len() > MAX_CTRN_UNITS {
        return Err(format!(
            "CTRN holds {} entries; the viewer limit is {MAX_CTRN_UNITS}.",
            units.len()
        ));
    }
    Ok(units)
}

fn parse_section_header<'a>(data: &'a [u8], name: &str) -> Result<(u32, usize, &'a [u8]), String> {
    if data.len() < 8 {
        return Err(format!("{name} is too small to hold its header."));
    }
    let bits = u32::from_le_bytes(data[0..4].try_into().expect("slice length checked above"));
    let count = u32::from_le_bytes(data[4..8].try_into().expect("slice length checked above"));
    Ok((bits, count as usize, &data[8..]))
}

/// MSB-first bit reader.
struct BitReader<'a> {
    data: &'a [u8],
    byte: usize,
    bit: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte: 0,
            bit: 0,
        }
    }

    fn read_symbol(&mut self, bits: u32) -> Option<u32> {
        let mut symbol = 0u32;
        for _ in 0..bits {
            let byte = *self.data.get(self.byte)?;
            symbol = (symbol << 1) | u32::from((byte >> (7 - self.bit)) & 1);
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.byte += 1;
            }
        }
        Some(symbol)
    }
}

fn decode_phrases(
    data: &[u8],
    bits: u32,
    ctrn: &[u16],
    count: usize,
) -> Result<Vec<String>, String> {
    let mut reader = BitReader::new(data);
    let mut phrases = Vec::with_capacity(count);
    let mut current = String::new();
    let mut total_units = 0usize;

    while phrases.len() < count {
        let symbol = reader
            .read_symbol(bits)
            .ok_or_else(|| format!("PHRZ ended after {} of {count} phrases.", phrases.len()))?;
        if symbol == 0 {
            total_units = total_units.saturating_add(current.chars().count());
            if total_units > MAX_TOTAL_TEXT_UNITS {
                return Err(format!(
                    "PHRZ decodes to more than {MAX_TOTAL_TEXT_UNITS} code units."
                ));
            }
            phrases.push(std::mem::take(&mut current));
            continue;
        }
        let unit = *ctrn.get(symbol as usize).ok_or_else(|| {
            format!(
                "PHRZ references CTRN entry {symbol}, but CTRN only has {} entries.",
                ctrn.len()
            )
        })?;
        let ch = char::from_u32(unit as u32)
            .ok_or_else(|| format!("CTRN entry {symbol} is not a valid scalar value."))?;
        current.push(ch);
        if current.chars().count() > MAX_STRING_UNITS {
            return Err(format!(
                "A phrase exceeds the {MAX_STRING_UNITS}-code-unit limit."
            ));
        }
    }
    Ok(phrases)
}

fn decode_strings(
    data: &[u8],
    bits: u32,
    phrases: &[String],
    count: usize,
) -> Result<Vec<String>, String> {
    let mut reader = BitReader::new(data);
    let mut strings = Vec::with_capacity(count);
    let mut current: Vec<usize> = Vec::new();
    let mut current_units = 0usize;
    let mut total_units = 0usize;

    while strings.len() < count {
        let symbol = reader
            .read_symbol(bits)
            .ok_or_else(|| format!("STRN ended after {} of {count} strings.", strings.len()))?;
        if symbol == 0 {
            let text = current
                .iter()
                .map(|&index| phrases[index].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            strings.push(text);
            current.clear();
            current_units = 0;
            continue;
        }
        let phrase = phrases.get(symbol as usize).ok_or_else(|| {
            format!(
                "STRN references phrase {symbol}, but there are only {} phrases.",
                phrases.len()
            )
        })?;
        current_units = current_units.saturating_add(phrase.chars().count() + 1);
        if current_units > MAX_STRING_UNITS {
            return Err(format!(
                "A string exceeds the {MAX_STRING_UNITS}-code-unit limit."
            ));
        }
        total_units = total_units.saturating_add(phrase.chars().count());
        if total_units > MAX_TOTAL_TEXT_UNITS {
            return Err(format!(
                "STRN decodes to more than {MAX_TOTAL_TEXT_UNITS} code units."
            ));
        }
        current.push(symbol as usize);
    }
    Ok(strings)
}

/// Split a decoded string into an optional faction code and the remaining text.
fn split_speaker(text: &str) -> (Option<GxtSpeaker>, &str) {
    let Some(first) = text.chars().next() else {
        return (None, text);
    };
    let code = match first {
        'k' => Some(0x216B), // Krishna
        'l' => Some(0x216C), // Loony
        'm' => Some(0x216D), // Russian / Kovski
        'n' => Some(0x216E), // Neutral
        'r' => Some(0x2172), // Redneck
        's' => Some(0x2173), // Scientist
        'y' => Some(0x2179), // Yakuza
        'z' => Some(0x217A), // Zaibatsu
        _ => None,
    };
    match code {
        Some(code) => (Some(GxtSpeaker::new(code)), &text[first.len_utf8()..]),
        None => (None, text),
    }
}

fn decode_entry(index: usize, offset: u32, raw: String) -> GxtEntry {
    let (speaker, text) = split_speaker(&raw);
    let mut raw_units: Vec<u16> = Vec::with_capacity(text.chars().count() + 1);
    if let Some(speaker) = speaker {
        raw_units.push(speaker.code);
    }
    raw_units.extend(text.encode_utf16());
    GxtEntry {
        key: format!("{index:04}"),
        raw_key: [0; 8],
        offset,
        raw_units,
        speaker,
        text: text.to_string(),
    }
}

/// Build a minimal FXT file from plain strings. Test helper, also used by the
/// UI tests in `main.rs`.
#[cfg(test)]
pub(crate) fn build_fxt(strings: &[&str]) -> Vec<u8> {
    // Phrase table: the empty phrase, then the unique words, sorted.
    let mut words = std::collections::BTreeSet::new();
    for string in strings {
        for word in string.split(' ') {
            if !word.is_empty() {
                words.insert(word.to_string());
            }
        }
    }
    let phrases: Vec<String> = std::iter::once(String::new())
        .chain(words.iter().cloned())
        .collect();
    let phrase_index: std::collections::HashMap<&str, usize> = phrases
        .iter()
        .enumerate()
        .map(|(index, phrase)| (phrase.as_str(), index))
        .collect();

    // Character table: terminator, then every used code unit, sorted.
    let mut chars: Vec<u16> = strings
        .iter()
        .flat_map(|string| string.encode_utf16())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    chars.sort_unstable();
    let ctrn: Vec<u16> = std::iter::once(0).chain(chars).collect();
    let ctrn_index: std::collections::HashMap<u16, u16> = ctrn
        .iter()
        .enumerate()
        .map(|(index, &unit)| (unit, index as u16))
        .collect();

    fn bits_needed(count: usize) -> u32 {
        let mut bits = 1u32;
        while (1usize << bits) < count {
            bits += 1;
        }
        bits
    }

    let phrase_bits = bits_needed(ctrn.len());
    let string_bits = bits_needed(phrases.len());

    fn pack(symbols: &[u32], bits: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut acc = 0u32;
        let mut filled = 0u32;
        for &symbol in symbols {
            acc = (acc << bits) | symbol;
            filled += bits;
            while filled >= 8 {
                filled -= 8;
                out.push((acc >> filled) as u8);
            }
        }
        if filled > 0 {
            out.push((acc << (8 - filled)) as u8);
        }
        out
    }

    let mut phrz_symbols = vec![0u32]; // phrase 0 is empty
    for phrase in &phrases[1..] {
        for unit in phrase.encode_utf16() {
            phrz_symbols.push(u32::from(ctrn_index[&unit]));
        }
        phrz_symbols.push(0);
    }

    let mut strn_symbols = Vec::new();
    for string in strings {
        for word in string.split(' ') {
            if word.is_empty() {
                continue;
            }
            strn_symbols.push(phrase_index[word] as u32);
        }
        strn_symbols.push(0);
    }

    // TKEY holds the cumulative byte offsets of the strings.
    let mut tkey = Vec::with_capacity(strings.len() * 4);
    let mut position = 0u32;
    for string in strings {
        tkey.extend_from_slice(&position.to_le_bytes());
        position += ((string.encode_utf16().count() as u32) + 1) * 2;
    }

    let ctrn_bytes: Vec<u8> = ctrn.iter().flat_map(|unit| unit.to_le_bytes()).collect();

    let mut phrz = Vec::with_capacity(8 + phrz_symbols.len());
    phrz.extend_from_slice(&phrase_bits.to_le_bytes());
    phrz.extend_from_slice(&(phrases.len() as u32).to_le_bytes());
    phrz.extend_from_slice(&pack(&phrz_symbols, phrase_bits));

    let mut strn = Vec::with_capacity(8 + strn_symbols.len());
    strn.extend_from_slice(&string_bits.to_le_bytes());
    strn.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    strn.extend_from_slice(&pack(&strn_symbols, string_bits));

    let mut out = Vec::new();
    for (magic, payload) in [
        (b"TKEY" as &[u8], tkey.as_slice()),
        (b"CTRN", ctrn_bytes.as_slice()),
        (b"PHRZ", phrz.as_slice()),
        (b"STRN", strn.as_slice()),
    ] {
        out.extend_from_slice(magic);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_decodes_strings_and_speakers() {
        let source = [
            "zWhat happened, Gecko?",
            "kYour clumsiness has cut the job short.",
            "Hello world",
            "#Race for #three# laps!",
        ];
        let data = build_fxt(&source);
        let (file, _info) = parse(&data).unwrap();
        assert_eq!(file.entries.len(), 4);
        assert_eq!(file.entries[0].text, "What happened, Gecko?");
        assert_eq!(file.entries[0].speaker, Some(GxtSpeaker::new(0x217A)));
        assert_eq!(file.entries[1].speaker, Some(GxtSpeaker::new(0x216B)));
        assert_eq!(file.entries[2].text, "Hello world");
        assert_eq!(file.entries[2].speaker, None);
        assert_eq!(file.entries[3].text, "#Race for #three# laps!");
        assert_eq!(file.entries[1].key, "0001");
        assert_eq!(file.entries[0].offset, 0);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"").is_err());
        assert!(parse(b"TKEY").is_err());
        assert!(parse(b"NOPE not an fxt file at all........").is_err());

        let mut data = build_fxt(&["hello world"]);
        data.truncate(data.len() - 3);
        assert!(parse(&data).is_err());
    }

    #[test]
    fn rejects_a_tkey_that_does_not_match_the_text() {
        let mut data = build_fxt(&["hello world", "another line"]);
        // Corrupt the first TKEY offset (first record is at offset 8).
        data[8..12].copy_from_slice(&9999u32.to_le_bytes());
        assert!(parse(&data).is_err());
    }

    #[test]
    fn enforces_limits() {
        let data = build_fxt(&["hello world"]);

        // A CTRN whose entry count does not fit in the declared symbol width:
        // claim PHRZ symbols are 1 bit wide.
        let phrz = data
            .windows(4)
            .position(|window| window == b"PHRZ")
            .expect("PHRZ chunk is present");
        let mut tampered = data.clone();
        let bits_field = phrz + 8;
        tampered[bits_field..bits_field + 4].copy_from_slice(&1u32.to_le_bytes());
        assert!(parse(&tampered).is_err());

        // A string count that does not match the TKEY table.
        let strn = data
            .windows(4)
            .position(|window| window == b"STRN")
            .expect("STRN chunk is present");
        let mut tampered = data.clone();
        let count_field = strn + 8 + 4;
        tampered[count_field..count_field + 4].copy_from_slice(&2u32.to_le_bytes());
        assert!(parse(&tampered).is_err());
    }
}
