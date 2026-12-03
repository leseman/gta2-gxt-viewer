//! Read-only parser for GTA2 GXT text files.
//!
//! A GTA2 GXT file is a small dictionary:
//!
//! ```text
//! "GBL" + language byte + u16 version (100)
//! "TKEY" + u32 byte size + entries of (u32 text offset, 8-byte key)
//! "TDAT" + u32 byte size + null-terminated UTF-16LE strings
//! ```
//!
//! Keys name the strings used by the game (mission IDs, menu keys, and so
//! on). Text offsets are relative to the first byte after the TDAT header.
//! The first 16-bit value of a dialogue string may be a speaker/icon code.
//!
//! Character codes below 0x100 use GTA2's own character table, which largely
//! follows the GTA III table for accented EFIGS characters. Some strings in
//! the language files contain direct Unicode code points instead, so values
//! outside the table are decoded as Unicode.

/// Size of one TKEY record.
pub const TKEY_ENTRY_SIZE: usize = 12;

const MIN_FILE_SIZE: usize = 6 + 8;

/// The language encoded in the file magic (`GBLE`, `GBLF`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GxtLanguage {
    English,
    French,
    German,
    Italian,
    Spanish,
    Japanese,
    Other(char),
}

impl GxtLanguage {
    pub fn from_byte(byte: u8) -> Self {
        match byte.to_ascii_uppercase() {
            b'E' => Self::English,
            b'F' => Self::French,
            b'G' => Self::German,
            b'I' => Self::Italian,
            b'S' => Self::Spanish,
            b'J' => Self::Japanese,
            other => Self::Other(other as char),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::English => 'E',
            Self::French => 'F',
            Self::German => 'G',
            Self::Italian => 'I',
            Self::Spanish => 'S',
            Self::Japanese => 'J',
            Self::Other(code) => code,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::French => "French",
            Self::German => "German",
            Self::Italian => "Italian",
            Self::Spanish => "Spanish",
            Self::Japanese => "Japanese",
            Self::Other(_) => "Unknown",
        }
    }
}

/// A leading speaker/icon code found at the start of a dialogue string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GxtSpeaker {
    pub code: u16,
}

impl GxtSpeaker {
    pub fn new(code: u16) -> Self {
        Self { code }
    }

    /// The community name for the known GTA2 speaker codes.
    pub fn name(self) -> Option<&'static str> {
        match self.code {
            0x216B => Some("Krishna"),
            0x216C => Some("Loony"),
            0x216D => Some("Russian"),
            0x216E => Some("Neutral"),
            0x2170 => Some("Police"),
            0x2172 => Some("Redneck"),
            0x2173 => Some("Scientist"),
            0x2179 => Some("Yakuza"),
            0x217A => Some("Zaibatsu"),
            _ => None,
        }
    }

    pub fn label(self) -> String {
        match self.name() {
            Some(name) => name.to_string(),
            None => format!("Speaker 0x{:04X}", self.code),
        }
    }
}

/// One key/text pair from the file.
#[derive(Debug, Clone)]
pub struct GxtEntry {
    /// TKEY key, without the NUL padding.
    pub key: String,
    /// Offset of the text relative to the start of the TDAT string data.
    pub offset: u32,
    /// Every 16-bit code unit in the string, including a leading speaker code.
    pub raw_units: Vec<u16>,
    /// Speaker/icon code, when the string starts with one.
    pub speaker: Option<GxtSpeaker>,
    /// Decoded text, with the leading speaker code removed.
    pub text: String,
}

impl GxtEntry {
    /// Number of bytes occupied by the code units, excluding the NUL
    /// terminator.
    pub fn byte_len(&self) -> usize {
        self.raw_units.len() * 2
    }

    /// Text with GTA2 formatting markers removed.
    pub fn plain_text(&self) -> String {
        if self.key.eq_ignore_ascii_case("credits") {
            strip_credits_markup(&self.text)
        } else {
            strip_markup(&self.text)
        }
    }

    /// A one-line preview for the entry list.
    pub fn preview(&self, max_chars: usize) -> String {
        let plain = self.plain_text();
        let mut preview = String::new();
        let mut count = 0;
        let mut last_was_space = false;

        for ch in plain.chars() {
            if ch.is_whitespace() {
                if !preview.is_empty() && !last_was_space {
                    preview.push(' ');
                    count += 1;
                }
                last_was_space = true;
            } else {
                preview.push(ch);
                count += 1;
                last_was_space = false;
            }
            if count >= max_chars {
                preview.push('…');
                break;
            }
        }

        preview.trim().to_string()
    }

    /// Hex dump of the code units, for the raw view.
    pub fn hex_units(&self) -> String {
        let mut out = String::new();
        for (index, unit) in self.raw_units.iter().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            out.push_str(&format!("{unit:04X}"));
        }
        out
    }
}

/// A parsed GXT file.
#[derive(Debug, Clone)]
pub struct GxtFile {
    pub language: GxtLanguage,
    pub version: u16,
    /// Byte offset of the TKEY block in the file.
    pub tkey_offset: usize,
    pub tkey_size: usize,
    /// Byte offset of the TDAT block in the file.
    pub tdat_offset: usize,
    pub tdat_size: usize,
    pub entries: Vec<GxtEntry>,
}

impl GxtFile {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() < MIN_FILE_SIZE {
            return Err(format!(
                "File is too small to be a GXT file ({} bytes).",
                data.len()
            ));
        }

        if &data[0..3] != b"GBL" {
            return Err("Not a GTA2 GXT file: expected the GBLE/GBLF/GBLG header.".to_string());
        }

        let language = GxtLanguage::from_byte(data[3]);
        let version = read_u16(data, 4, "version")?;

        let tkey_offset = 6;
        require_fourcc(data, tkey_offset, b"TKEY")?;
        let tkey_size = read_u32(data, tkey_offset + 4, "TKEY size")? as usize;

        if !tkey_size.is_multiple_of(TKEY_ENTRY_SIZE) {
            return Err(format!(
                "Invalid TKEY size {tkey_size}: not a multiple of {TKEY_ENTRY_SIZE}."
            ));
        }

        let tkey_start = tkey_offset + 8;
        let tkey_end = tkey_start
            .checked_add(tkey_size)
            .ok_or_else(|| "TKEY size overflows the address space.".to_string())?;
        if tkey_end > data.len() {
            return Err(format!(
                "TKEY block extends past the end of the file (needs {tkey_end} bytes, file has {}).",
                data.len()
            ));
        }

        let tdat_offset = tkey_end;
        require_fourcc(data, tdat_offset, b"TDAT")?;
        let tdat_size = read_u32(data, tdat_offset + 4, "TDAT size")? as usize;
        let tdat_start = tdat_offset + 8;
        let tdat_end = tdat_start
            .checked_add(tdat_size)
            .ok_or_else(|| "TDAT size overflows the address space.".to_string())?;
        if tdat_end > data.len() {
            return Err(format!(
                "TDAT block extends past the end of the file (needs {tdat_end} bytes, file has {}).",
                data.len()
            ));
        }

        let tdat_data = &data[tdat_start..tdat_end];
        let entry_count = tkey_size / TKEY_ENTRY_SIZE;
        let mut entries = Vec::with_capacity(entry_count);

        for index in 0..entry_count {
            let record = tkey_start + index * TKEY_ENTRY_SIZE;
            let offset = read_u32(data, record, "text offset")?;
            let raw_key = &data[record + 4..record + 12];
            let key = decode_key(raw_key);

            let (raw_units, _consumed) = read_string(tdat_data, offset as usize)?;
            let (speaker, text) = decode_units(&raw_units);

            entries.push(GxtEntry {
                key,
                offset,
                raw_units,
                speaker,
                text,
            });
        }

        Ok(Self {
            language,
            version,
            tkey_offset,
            tkey_size,
            tdat_offset,
            tdat_size,
            entries,
        })
    }

    pub fn dialogue_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.speaker.is_some())
            .count()
    }

    /// Speaker labels and how many dialogue entries use each one.
    pub fn speaker_counts(&self) -> Vec<(String, usize)> {
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for speaker in self.entries.iter().filter_map(|entry| entry.speaker) {
            *counts.entry(speaker.label()).or_default() += 1;
        }
        counts.into_iter().collect()
    }
}

fn read_u16(data: &[u8], offset: usize, what: &str) -> Result<u16, String> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| format!("File ended while reading the {what}."))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize, what: &str) -> Result<u32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| format!("File ended while reading the {what}."))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn require_fourcc(data: &[u8], offset: usize, expected: &[u8; 4]) -> Result<(), String> {
    let found = data.get(offset..offset + 4).ok_or_else(|| {
        format!(
            "File ended while looking for the {} block.",
            String::from_utf8_lossy(expected)
        )
    })?;
    if found != expected {
        return Err(format!(
            "Expected the {} block at offset {offset}, found {}.",
            String::from_utf8_lossy(expected),
            describe_bytes(found)
        ));
    }
    Ok(())
}

fn describe_bytes(bytes: &[u8]) -> String {
    if bytes
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        format!("\"{}\"", String::from_utf8_lossy(bytes))
    } else {
        bytes
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn decode_key(raw: &[u8]) -> String {
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    // GXT keys are ASCII in every known GTA2 file. The lossy fallback keeps a
    // malformed file browseable instead of rejecting the whole table.
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// Read a NUL-terminated UTF-16LE string from TDAT data.
fn read_string(data: &[u8], offset: usize) -> Result<(Vec<u16>, usize), String> {
    if offset > data.len() {
        return Err(format!(
            "Text offset {offset} is outside the TDAT data ({} bytes).",
            data.len()
        ));
    }

    let mut units = Vec::new();
    let mut position = offset;
    while position + 1 < data.len() {
        let unit = u16::from_le_bytes([data[position], data[position + 1]]);
        position += 2;
        if unit == 0 {
            return Ok((units, position - offset));
        }
        units.push(unit);
    }

    if position < data.len() {
        return Err(format!(
            "Text at offset {offset} ends with a truncated 16-bit character."
        ));
    }

    // A missing terminator is not fatal: show what is there. The file is
    // read-only, so this cannot damage anything.
    Ok((units, position - offset))
}

fn decode_units(units: &[u16]) -> (Option<GxtSpeaker>, String) {
    let mut text = String::new();
    let mut speaker = None;
    let mut start = 0;

    if let Some(first) = units.first().copied() {
        if is_speaker_code(first) {
            speaker = Some(GxtSpeaker::new(first));
            start = 1;
        }
    }

    for unit in &units[start..] {
        if let Some(ch) = decode_unit(*unit) {
            text.push(ch);
        }
    }

    (speaker, text)
}

fn is_speaker_code(code: u16) -> bool {
    (0x2100..=0x21FF).contains(&code)
}

/// Decode one GTA2 character code into Unicode.
///
/// Codes 0x20..=0xB0 use GTA2's EFIGS character table. Other non-control
/// values are treated as Unicode code points, which is how some accented
/// characters appear in the shipped language files. Unknown control values
/// are dropped.
pub fn decode_unit(code: u16) -> Option<char> {
    if code == 0x0A || code == 0x0D {
        return Some('\n');
    }
    if code < 0x20 {
        return None;
    }
    // Speaker/icon codes only carry meaning at the start of a string; they
    // are extracted before decoding. Do not print them as glyphs.
    if (0x2100..=0x21FF).contains(&code) {
        return None;
    }

    let ch = match code {
        0x20..=0x3F => char::from_u32(code as u32),
        0x40 => Some('™'),
        0x41..=0x5A => char::from_u32(code as u32),
        0x5B => Some('['),
        0x5C => Some('\\'),
        0x5D => Some(']'),
        0x5E => Some('^'),
        0x5F => Some('°'),
        0x60 => Some('`'),
        0x61..=0x7A => char::from_u32(code as u32),
        0x7B => Some('❤'),
        0x7C => Some('◯'),
        0x7D => None,
        0x7E => Some('~'),
        0x7F => None,
        0x80..=0xB0 => GTA2_EXTENDED.get((code - 0x80) as usize).copied(),
        // Some strings use real Unicode/Latin-1 code points (for example
        // 0x00E9 for é) instead of the compact table above.
        _ => char::from_u32(code as u32),
    };

    ch.or(Some(char::REPLACEMENT_CHARACTER))
}

/// Remove GTA2 text markers for copy/plain-text output.
///
/// `#` toggles the light-blue highlight colour. `&` marks the keyboard
/// accelerator in a menu entry, so the marker itself is not part of the text.
pub fn strip_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '#' => {}
            '&' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Remove the credits screen's colour codes and turn `*` into a line break.
///
/// The credits string uses `#` followed by a colour letter (`W`, `B`, `C` or
/// `G`) instead of the highlight toggles used by mission text.
pub fn strip_credits_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '#' => {
                // Consume the colour letter.
                chars.next();
            }
            '*' => out.push('\n'),
            _ => out.push(ch),
        }
    }
    out
}

/// One differently styled run of text in a formatted preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledRun {
    pub text: String,
    pub highlight: bool,
    pub underline: bool,
}

/// Split a GTA2 string into highlighted/normal and accelerator runs.
///
/// Highlight starts and stops at `#`. `&` is removed and underlines the next
/// character, matching how menu accelerators are meant to be shown.
pub fn styled_runs(text: &str) -> Vec<StyledRun> {
    let mut runs: Vec<StyledRun> = Vec::new();
    let mut highlight = false;
    let mut underline_next = false;

    for ch in text.chars() {
        match ch {
            '#' => highlight = !highlight,
            '&' => underline_next = true,
            _ => {
                let underline = underline_next;
                underline_next = false;
                push_run(&mut runs, ch, highlight, underline);
            }
        }
    }

    runs
}

fn push_run(runs: &mut Vec<StyledRun>, ch: char, highlight: bool, underline: bool) {
    if let Some(last) = runs.last_mut() {
        if last.highlight == highlight && last.underline == underline {
            last.text.push(ch);
            return;
        }
    }

    runs.push(StyledRun {
        text: ch.to_string(),
        highlight,
        underline,
    });
}

const GTA2_EXTENDED: [char; 49] = [
    'À', 'Á', 'Â', 'Ä', 'Æ', 'Ç', 'È', 'É', 'Ê', 'Ë', 'Ì', 'Í', 'Î', 'Ï', 'Ò', 'Ó', 'Ô', 'Ö', 'Ù',
    'Ú', 'Û', 'Ü', 'ß', 'à', 'á', 'â', 'ä', 'æ', 'ç', 'è', 'é', 'ê', 'ë', 'ì', 'í', 'î', 'ï', 'ò',
    'ó', 'ô', 'ö', 'ù', 'ú', 'û', 'ü', 'Ñ', 'ñ', '¿', '¡',
];

#[cfg(test)]
mod tests {
    use super::*;

    fn write_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn write_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn build_gxt(language: u8, entries: &[(&str, &[u16])]) -> Vec<u8> {
        let mut tdat = Vec::new();
        let mut records = Vec::new();

        for (key, text) in entries {
            let offset = tdat.len() as u32;
            for unit in *text {
                write_u16(&mut tdat, *unit);
            }
            write_u16(&mut tdat, 0);

            let mut record = Vec::new();
            write_u32(&mut record, offset);
            let mut raw_key = [0u8; 8];
            let key_bytes = key.as_bytes();
            raw_key[..key_bytes.len()].copy_from_slice(key_bytes);
            record.extend_from_slice(&raw_key);
            records.extend_from_slice(&record);
        }

        let mut out = Vec::new();
        out.extend_from_slice(b"GBL");
        out.push(language);
        write_u16(&mut out, 100);
        out.extend_from_slice(b"TKEY");
        write_u32(&mut out, records.len() as u32);
        out.extend_from_slice(&records);
        out.extend_from_slice(b"TDAT");
        write_u32(&mut out, tdat.len() as u32);
        out.extend_from_slice(&tdat);
        out
    }

    #[test]
    fn parses_header_and_entries() {
        let data = build_gxt(
            b'E',
            &[
                ("1001", &[0x0041, 0x0042, 0x0043]),
                ("MENU", &[0x0048, 0x0069]),
            ],
        );
        let gxt = GxtFile::parse(&data).expect("valid synthetic file");

        assert_eq!(gxt.language, GxtLanguage::English);
        assert_eq!(gxt.version, 100);
        assert_eq!(gxt.entries.len(), 2);
        assert_eq!(gxt.entries[0].key, "1001");
        assert_eq!(gxt.entries[0].text, "ABC");
        assert_eq!(gxt.entries[1].key, "MENU");
        assert_eq!(gxt.entries[1].text, "Hi");
        assert_eq!(gxt.entries[1].byte_len(), 4);
        assert_eq!(gxt.tkey_size, 24);
        assert_eq!(gxt.tdat_size, 14);
    }

    #[test]
    fn decodes_gta2_accented_characters() {
        let data = build_gxt(
            b'F',
            &[(
                "1001",
                &[0x0074, 0x0065, 0x0072, 0x006D, 0x0069, 0x006E, 0x009E],
            )],
        );
        let gxt = GxtFile::parse(&data).unwrap();
        assert_eq!(gxt.entries[0].text, "terminé");
        assert_eq!(decode_unit(0x00AC), Some('ü'));
        assert_eq!(decode_unit(0x00B0), Some('¡'));
        assert_eq!(decode_unit(0x00E9), Some('é'));
    }

    #[test]
    fn decodes_line_breaks_and_ignores_stray_speaker_codes() {
        assert_eq!(decode_unit(0x000A), Some('\n'));
        assert_eq!(decode_unit(0x000D), Some('\n'));
        assert_eq!(decode_unit(0x2179), None);

        let data = build_gxt(b'E', &[("1001", &[0x0041, 0x000A, 0x0042, 0x2179, 0x0043])]);
        let gxt = GxtFile::parse(&data).unwrap();
        assert_eq!(gxt.entries[0].text, "A\nBC");
    }

    #[test]
    fn extracts_known_speaker() {
        let data = build_gxt(
            b'E',
            &[("1001", &[0x2179, 0x0048, 0x0065, 0x006C, 0x006C, 0x006F])],
        );
        let gxt = GxtFile::parse(&data).unwrap();
        let entry = &gxt.entries[0];

        assert_eq!(entry.speaker, Some(GxtSpeaker::new(0x2179)));
        assert_eq!(entry.speaker.unwrap().label(), "Yakuza");
        assert_eq!(entry.text, "Hello");
        assert_eq!(gxt.dialogue_count(), 1);
    }

    #[test]
    fn extracts_unknown_speaker_without_losing_text() {
        let data = build_gxt(b'E', &[("2495", &[0x2153, 0x0054, 0x0061, 0x0078, 0x0069])]);
        let gxt = GxtFile::parse(&data).unwrap();
        let entry = &gxt.entries[0];

        assert_eq!(entry.speaker.unwrap().label(), "Speaker 0x2153");
        assert_eq!(entry.text, "Taxi");
    }

    #[test]
    fn strips_credits_colours_and_line_breaks() {
        assert_eq!(
            strip_credits_markup("#WA*#BGTA2*#CCOPYRIGHT (C) 1999*"),
            "A\nGTA2\nCOPYRIGHT (C) 1999\n"
        );
        assert_eq!(strip_markup("A #blue# &Join"), "A blue Join");

        let text: Vec<u16> = "#WA*#BGTA2*".encode_utf16().collect();
        let data = build_gxt(b'E', &[("credits", &text)]);
        let gxt = GxtFile::parse(&data).unwrap();
        assert_eq!(gxt.entries[0].plain_text(), "A\nGTA2\n");
    }

    #[test]
    fn formats_highlights_and_accelerators() {
        let runs = styled_runs("A #blue# &Join");
        assert_eq!(
            runs,
            vec![
                StyledRun {
                    text: "A ".to_string(),
                    highlight: false,
                    underline: false,
                },
                StyledRun {
                    text: "blue".to_string(),
                    highlight: true,
                    underline: false,
                },
                StyledRun {
                    text: " ".to_string(),
                    highlight: false,
                    underline: false,
                },
                StyledRun {
                    text: "J".to_string(),
                    highlight: false,
                    underline: true,
                },
                StyledRun {
                    text: "oin".to_string(),
                    highlight: false,
                    underline: false,
                },
            ]
        );
        assert_eq!(strip_markup("A #blue# &Join"), "A blue Join");
    }

    #[test]
    fn handles_empty_and_missing_terminator() {
        let empty = build_gxt(b'E', &[("EMPTY", &[])]);
        let gxt = GxtFile::parse(&empty).unwrap();
        assert_eq!(gxt.entries[0].text, "");
        assert_eq!(gxt.entries[0].raw_units, Vec::<u16>::new());

        let mut truncated = build_gxt(b'E', &[("ODD", &[0x0041])]);
        // Remove the two-byte NUL terminator and shrink the declared TDAT
        // size, leaving a valid block whose final string has no terminator.
        truncated.truncate(truncated.len() - 2);
        let tdat = truncated
            .windows(4)
            .position(|window| window == b"TDAT")
            .unwrap();
        let size = u32::from_le_bytes(truncated[tdat + 4..tdat + 8].try_into().unwrap());
        truncated[tdat + 4..tdat + 8].copy_from_slice(&(size - 2).to_le_bytes());
        let gxt = GxtFile::parse(&truncated).unwrap();
        assert_eq!(gxt.entries[0].text, "A");
    }

    #[test]
    fn rejects_bad_files() {
        assert!(GxtFile::parse(b"short").is_err());

        let mut wrong_magic = build_gxt(b'E', &[("A", &[0x0041])]);
        wrong_magic[0] = b'X';
        assert!(GxtFile::parse(&wrong_magic).is_err());

        let mut wrong_tkey = build_gxt(b'E', &[("A", &[0x0041])]);
        wrong_tkey[6..10].copy_from_slice(b"NOPE");
        assert!(GxtFile::parse(&wrong_tkey).is_err());

        let mut bad_tkey_size = build_gxt(b'E', &[("A", &[0x0041])]);
        bad_tkey_size[10..14].copy_from_slice(&(TKEY_ENTRY_SIZE as u32 + 1).to_le_bytes());
        assert!(GxtFile::parse(&bad_tkey_size).is_err());
    }

    #[test]
    fn rejects_out_of_bounds_text_offset() {
        let mut data = build_gxt(b'E', &[("A", &[0x0041])]);
        // First record is at 14; its offset field is the first four bytes.
        data[14..18].copy_from_slice(&9999u32.to_le_bytes());
        assert!(GxtFile::parse(&data).is_err());
    }

    #[test]
    fn language_codes_round_trip() {
        for (byte, label) in [
            (b'E', "English"),
            (b'F', "French"),
            (b'G', "German"),
            (b'I', "Italian"),
            (b'S', "Spanish"),
            (b'J', "Japanese"),
        ] {
            let language = GxtLanguage::from_byte(byte);
            assert_eq!(language.label(), label);
            assert_eq!(language.code(), byte as char);
        }
    }
}
