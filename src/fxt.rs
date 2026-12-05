//! Parser and encoder for the PlayStation GTA2 `FXT` text format.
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

/// Metadata about the decoded file, plus the layout details needed to save it.
#[derive(Debug, Clone)]
pub struct FxtInfo {
    pub phrase_count: usize,
    pub string_bits: u32,
    pub phrase_bits: u32,
    pub char_count: usize,
    /// The original CTRN table. Keeping it means unused speaker codes and the
    /// original character ordering survive a save.
    ctrn: Vec<u16>,
    /// For each TKEY slot (key order), the index of its string in storage
    /// order. Entries are listed in storage order, so this mapping is what
    /// keeps every game key pointing at the same text after an edit.
    key_order: Vec<usize>,
}

/// Parse an FXT file and synthesize an in-memory [`GxtFile`] for it.
///
/// The synthesized key of each entry is its zero-padded storage index, since
/// the real keys are not stored in the file. Faction prefixes become the
/// matching GXT speaker codes so the rest of the viewer works unchanged.
/// [`FxtInfo`] also records the layout needed by [`encode`] to write the file
/// back.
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

    // Recover which stored string each TKEY slot points at. The offsets in
    // `cumulative` are unique, so this is an exact inverse mapping.
    let mut storage_by_offset = std::collections::HashMap::with_capacity(cumulative.len());
    for (index, &offset) in cumulative.iter().enumerate() {
        storage_by_offset.insert(offset, index);
    }
    let key_order = tkey
        .iter()
        .map(|offset| {
            storage_by_offset.get(offset).copied().ok_or_else(|| {
                "A TKEY offset does not match any decoded string; the file may be corrupt."
                    .to_string()
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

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
        ctrn,
        key_order,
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

/// The lowercase faction letter that stands in for a speaker code in FXT text.
fn speaker_letter(code: u16) -> Option<char> {
    match code {
        0x216B => Some('k'), // Krishna
        0x216C => Some('l'), // Loony
        0x216D => Some('m'), // Russian / Kovski
        0x216E => Some('n'), // Neutral
        0x2172 => Some('r'), // Redneck
        0x2173 => Some('s'), // Scientist
        0x2179 => Some('y'), // Yakuza
        0x217A => Some('z'), // Zaibatsu
        _ => None,
    }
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
        markup: true,
        code_unit_bytes: 2,
    }
}

/// Rebuild the decompressed FXT string for an entry, including its faction
/// letter, and check that it decodes back to the same speaker and text.
fn entry_string(entry: &GxtEntry) -> Result<String, String> {
    let mut full = String::new();
    if let Some(speaker) = entry.speaker {
        let letter = speaker_letter(speaker.code).ok_or_else(|| {
            format!(
                "Entry {} uses speaker code 0x{:04X}, which FXT files cannot store.",
                entry.key, speaker.code
            )
        })?;
        full.push(letter);
    }
    full.push_str(&entry.text);

    for ch in full.chars() {
        if u16::try_from(ch as u32).is_err() {
            return Err(format!(
                "Entry {} cannot be stored in an FXT file: character {ch:?} is outside \
                 the Basic Multilingual Plane.",
                entry.key
            ));
        }
    }

    let (speaker, text) = split_speaker(&full);
    if speaker != entry.speaker || text != entry.text.as_str() {
        let reason = if entry.speaker.is_none() {
            "a string without a speaker cannot start with one of the faction letters \
             k, l, m, n, r, s, y or z"
        } else {
            "the text does not survive an FXT decode unchanged"
        };
        return Err(format!(
            "Entry {} cannot be stored in an FXT file: {reason}.",
            entry.key
        ));
    }

    if !full.is_empty() && full.split(' ').any(str::is_empty) {
        return Err(format!(
            "Entry {} cannot be stored in an FXT file: FXT strings cannot contain \
             leading, trailing or repeated spaces.",
            entry.key
        ));
    }

    Ok(full)
}

/// The code units an entry would occupy in the decompressed text buffer.
/// Used by the editor to report text that cannot be saved.
pub fn entry_units(entry: &GxtEntry) -> Result<Vec<u16>, String> {
    Ok(entry_string(entry)?.encode_utf16().collect())
}

/// Smallest symbol width that can index `count` values.
fn bits_needed(count: usize) -> u32 {
    let mut bits = 1u32;
    while (1usize << bits) < count {
        bits += 1;
    }
    bits
}

/// MSB-first bit writer, the counterpart of [`BitReader`].
struct BitWriter {
    data: Vec<u8>,
    acc: u32,
    filled: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            data: Vec::new(),
            acc: 0,
            filled: 0,
        }
    }

    fn write(&mut self, symbol: u32, bits: u32) {
        self.acc = (self.acc << bits) | symbol;
        self.filled += bits;
        while self.filled >= 8 {
            self.filled -= 8;
            self.data.push((self.acc >> self.filled) as u8);
        }
        self.acc &= (1u32 << self.filled) - 1;
    }

    fn finish(mut self) -> Vec<u8> {
        if self.filled > 0 {
            self.data.push((self.acc << (8 - self.filled)) as u8);
        }
        self.data
    }
}

fn append_chunk(out: &mut Vec<u8>, magic: &[u8; 4], payload: &[u8]) -> Result<(), String> {
    let size = u32::try_from(payload.len())
        .map_err(|_| "The edited file is too large for an FXT chunk.".to_string())?;
    out.extend_from_slice(magic);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// Rebuild an FXT file from the current entries and the layout it was loaded
/// with.
///
/// The phrase table is regenerated from the edited text, but the character
/// table and the TKEY key order are preserved from the original file. That
/// keeps unused speaker codes and, more importantly, keeps every game key
/// pointing at the same string slot after an edit.
pub fn encode(file: &GxtFile, info: &FxtInfo) -> Result<Vec<u8>, String> {
    let mut strings = Vec::with_capacity(file.entries.len());
    for entry in &file.entries {
        strings.push(entry_string(entry)?);
    }

    if info.key_order.len() != strings.len() {
        return Err(format!(
            "The FXT layout lists {} keys but the file has {} strings.",
            info.key_order.len(),
            strings.len()
        ));
    }
    if strings.len() > MAX_STRINGS {
        return Err(format!(
            "The edited file has {} strings; the limit is {MAX_STRINGS}.",
            strings.len()
        ));
    }

    // Phrase 0 is the empty terminator phrase; the rest are the unique words,
    // stored alphabetically, exactly as the shipped files do.
    let mut words = std::collections::BTreeSet::new();
    for string in &strings {
        for word in string.split(' ') {
            if !word.is_empty() {
                words.insert(word);
            }
        }
    }
    let mut phrases: Vec<&str> = Vec::with_capacity(words.len() + 1);
    phrases.push("");
    phrases.extend(words.iter().copied());
    if phrases.len() > MAX_PHRASES {
        return Err(format!(
            "The edited file needs {} phrases; the limit is {MAX_PHRASES}.",
            phrases.len()
        ));
    }
    let phrase_index: std::collections::HashMap<&str, u32> = phrases
        .iter()
        .enumerate()
        .map(|(index, &phrase)| (phrase, index as u32))
        .collect();

    // Keep the original character table so unused speaker codes survive, and
    // append any characters introduced by the edit.
    let mut ctrn = info.ctrn.clone();
    let mut used = std::collections::BTreeSet::new();
    for string in &strings {
        for ch in string.chars() {
            let unit = u16::try_from(ch as u32).map_err(|_| {
                format!("Character {ch:?} cannot be stored in an FXT character table.")
            })?;
            used.insert(unit);
        }
    }
    for unit in used {
        if !ctrn.contains(&unit) {
            ctrn.push(unit);
        }
    }
    if ctrn.len() > MAX_CTRN_UNITS {
        return Err(format!(
            "The edited file needs {} character codes; the limit is {MAX_CTRN_UNITS}.",
            ctrn.len()
        ));
    }
    let ctrn_index: std::collections::HashMap<u16, u32> = ctrn
        .iter()
        .enumerate()
        .map(|(index, &unit)| (unit, index as u32))
        .collect();

    let phrase_bits = bits_needed(ctrn.len());
    let string_bits = bits_needed(phrases.len());
    if phrase_bits > 16 || string_bits > 16 {
        return Err("The edited file needs symbol codes wider than 16 bits.".to_string());
    }

    let mut phrz = BitWriter::new();
    for phrase in &phrases {
        for ch in phrase.chars() {
            let unit = u16::try_from(ch as u32)
                .expect("phrase characters were checked against the BMP above");
            let symbol = ctrn_index[&unit];
            phrz.write(symbol, phrase_bits);
        }
        phrz.write(0, phrase_bits);
    }

    let mut strn = BitWriter::new();
    for string in &strings {
        for word in string.split(' ') {
            if word.is_empty() {
                continue;
            }
            strn.write(phrase_index[word], string_bits);
        }
        strn.write(0, string_bits);
    }

    // TKEY holds cumulative byte offsets in storage order, mapped back into
    // key order through the layout recorded when the file was parsed.
    let mut cumulative = Vec::with_capacity(strings.len());
    let mut position = 0u32;
    for string in &strings {
        cumulative.push(position);
        let units = u32::try_from(string.encode_utf16().count())
            .map_err(|_| "The edited text is too long for an FXT offset.".to_string())?;
        let bytes = units
            .checked_add(1)
            .and_then(|units| units.checked_mul(2))
            .ok_or_else(|| "The edited text is too long for an FXT offset.".to_string())?;
        position = position
            .checked_add(bytes)
            .ok_or_else(|| "The edited text is too long for an FXT offset.".to_string())?;
    }

    let mut tkey = Vec::with_capacity(strings.len());
    for &storage in &info.key_order {
        let offset = cumulative.get(storage).copied().ok_or_else(|| {
            "The recorded FXT key order no longer matches the string table.".to_string()
        })?;
        tkey.push(offset);
    }

    let mut tkey_data = Vec::with_capacity(tkey.len() * 4);
    for offset in tkey {
        tkey_data.extend_from_slice(&offset.to_le_bytes());
    }
    let mut ctrn_data = Vec::with_capacity(ctrn.len() * 2);
    for unit in &ctrn {
        ctrn_data.extend_from_slice(&unit.to_le_bytes());
    }

    let phrase_count = u32::try_from(phrases.len())
        .map_err(|_| "The edited file has too many phrases.".to_string())?;
    let string_count = u32::try_from(strings.len())
        .map_err(|_| "The edited file has too many strings.".to_string())?;

    let mut phrz_payload = Vec::new();
    phrz_payload.extend_from_slice(&phrase_bits.to_le_bytes());
    phrz_payload.extend_from_slice(&phrase_count.to_le_bytes());
    phrz_payload.extend_from_slice(&phrz.finish());

    let mut strn_data = strn.finish();
    // The game's reader may fetch a whole word past the last symbol. The
    // shipped files carry a couple of zero guard bytes after STRN, so add a
    // full word to make an over-read at end of file harmless.
    strn_data.resize(strn_data.len() + 4, 0);

    let mut strn_payload = Vec::new();
    strn_payload.extend_from_slice(&string_bits.to_le_bytes());
    strn_payload.extend_from_slice(&string_count.to_le_bytes());
    strn_payload.extend_from_slice(&strn_data);

    let mut out = Vec::new();
    append_chunk(&mut out, b"TKEY", &tkey_data)?;
    append_chunk(&mut out, b"CTRN", &ctrn_data)?;
    append_chunk(&mut out, b"PHRZ", &phrz_payload)?;
    append_chunk(&mut out, b"STRN", &strn_payload)?;

    if out.len() > MAX_FILE_SIZE {
        return Err(format!(
            "The edited file would be {} bytes; the limit is {MAX_FILE_SIZE}.",
            out.len()
        ));
    }
    Ok(out)
}

/// Build a minimal FXT file from plain strings. Test helper, also used by the
/// UI tests in `main.rs`.
#[cfg(test)]
pub(crate) fn build_fxt(strings: &[&str]) -> Vec<u8> {
    use crate::gxt::GxtLanguage;

    let entries = strings
        .iter()
        .map(|raw| {
            let (speaker, text) = split_speaker(raw);
            GxtEntry {
                key: String::new(),
                raw_key: [0; 8],
                offset: 0,
                raw_units: Vec::new(),
                speaker,
                text: text.to_string(),
                markup: true,
                code_unit_bytes: 2,
            }
        })
        .collect();
    let file = GxtFile {
        language: GxtLanguage::Other('?'),
        version: 0,
        tkey_offset: 0,
        tkey_size: 0,
        tdat_offset: 0,
        tdat_size: 0,
        entries,
    };
    let info = FxtInfo {
        phrase_count: 0,
        string_bits: 0,
        phrase_bits: 0,
        char_count: 1,
        ctrn: vec![0],
        key_order: (0..strings.len()).collect(),
    };
    encode(&file, &info).expect("test FXT should encode")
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

    #[test]
    fn encode_roundtrips_the_decoded_strings() {
        let source = [
            "zWhat happened, Gecko?",
            "kYour clumsiness has cut the job short.",
            "Hello world",
            "#Race for #three# laps!",
        ];
        let data = build_fxt(&source);
        let (file, info) = parse(&data).unwrap();
        let encoded = encode(&file, &info).unwrap();
        let (again, _info) = parse(&encoded).unwrap();

        assert_eq!(again.entries.len(), file.entries.len());
        for (a, b) in again.entries.iter().zip(&file.entries) {
            assert_eq!(a.text, b.text);
            assert_eq!(a.speaker, b.speaker);
            assert_eq!(a.offset, b.offset);
        }
    }

    #[test]
    fn encode_preserves_the_original_key_order() {
        let data = build_fxt(&["alpha beta", "gamma delta", "epsilon zeta"]);
        let mut permuted = data.clone();
        // Swap the first two TKEY offsets (the payload starts at byte 8) so
        // key order no longer matches storage order.
        let first: [u8; 4] = permuted[8..12].try_into().unwrap();
        let second: [u8; 4] = permuted[12..16].try_into().unwrap();
        permuted[8..12].copy_from_slice(&second);
        permuted[12..16].copy_from_slice(&first);

        let (mut file, info) = parse(&permuted).unwrap();
        assert_eq!(info.key_order, vec![1, 0, 2]);

        file.entries[0].text = "alpha beta edited".to_string();
        let encoded = encode(&file, &info).unwrap();
        let (reparsed, new_info) = parse(&encoded).unwrap();

        assert_eq!(new_info.key_order, vec![1, 0, 2]);
        assert_eq!(reparsed.entries[0].text, "alpha beta edited");
        assert_eq!(reparsed.entries[1].text, "gamma delta");

        let offsets = encoded[8..8 + 12]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect::<Vec<_>>();
        assert_eq!(offsets[1], 0);
        assert_eq!(offsets[0], reparsed.entries[1].offset);
        assert_eq!(offsets[2], reparsed.entries[2].offset);
    }

    #[test]
    fn encode_adds_characters_introduced_by_an_edit() {
        let data = build_fxt(&["abc def"]);
        let (mut file, info) = parse(&data).unwrap();
        file.entries[0].text = "abc XYZ def".to_string();

        let encoded = encode(&file, &info).unwrap();
        let (reparsed, _info) = parse(&encoded).unwrap();
        assert_eq!(reparsed.entries[0].text, "abc XYZ def");
    }

    #[test]
    fn encode_rejects_text_that_cannot_be_stored() {
        let data = build_fxt(&["hello world"]);
        let (mut file, info) = parse(&data).unwrap();

        // Spaces are the phrase separator, so they cannot be doubled or lead
        // or trail a string.
        file.entries[0].text = "hello  world".to_string();
        assert!(encode(&file, &info).is_err());
        file.entries[0].text = "hello world ".to_string();
        assert!(encode(&file, &info).is_err());

        // A plain string that starts with a faction letter would decode as
        // dialogue, silently changing its meaning.
        file.entries[0].text = "zebra crossing".to_string();
        let error = encode(&file, &info).unwrap_err();
        assert!(error.contains("faction letters"), "{error}");
    }
}
