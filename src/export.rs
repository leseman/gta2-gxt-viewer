//! Export helpers for parsed GXT files.
//!
//! The export is always derived from the in-memory, decoded entries. The
//! source `.gxt` file is only ever read, never modified.

use std::path::Path;

use crate::gxt::GxtFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Text,
    Csv,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Csv => "csv",
        }
    }

    pub fn filter_name(self) -> &'static str {
        match self {
            Self::Text => "Plain text files",
            Self::Csv => "CSV files",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Plain text (.txt)",
            Self::Csv => "CSV (.csv)",
        }
    }
}

/// Build the complete export for one of the supported formats.
pub fn export(gxt: &GxtFile, source: Option<&Path>, format: ExportFormat) -> String {
    match format {
        ExportFormat::Text => export_text(gxt, source),
        ExportFormat::Csv => export_csv(gxt, source),
    }
}

/// One tab-separated line per entry: key, speaker, then the decoded text.
///
/// Formatting markers are preserved as stored (`#`, `&`, credits colours), and
/// control characters are escaped so that one entry always occupies one line.
pub fn export_text(gxt: &GxtFile, source: Option<&Path>) -> String {
    let mut out = String::new();
    push_header(&mut out, gxt, source);
    out.push_str("# Columns: key <TAB> speaker <TAB> text (GTA2 formatting markers preserved)\n");
    out.push_str("# Control characters are escaped: \\n, \\r, \\t, \\\\ and \\u{...}\n");
    out.push('\n');

    for entry in &gxt.entries {
        let speaker = entry
            .speaker
            .map(|speaker| speaker.label())
            .unwrap_or_default();
        out.push_str(&entry.key);
        out.push('\t');
        out.push_str(&speaker);
        out.push('\t');
        out.push_str(&escape_text(&entry.text));
        out.push('\n');
    }

    out
}

/// A UTF-8 CSV file with a header row and one row per entry.
///
/// `text` keeps GTA2's formatting markers; `decoded_text` is the readable form
/// with markers removed. Newlines inside a string stay as newlines inside a
/// quoted CSV field.
pub fn export_csv(gxt: &GxtFile, _source: Option<&Path>) -> String {
    let mut out = String::new();
    out.push_str("key,speaker,speaker_code,text,decoded_text,offset,code_units,bytes\n");

    for entry in &gxt.entries {
        let speaker = entry
            .speaker
            .map(|speaker| speaker.label())
            .unwrap_or_default();
        let speaker_code = entry
            .speaker
            .map(|speaker| format!("0x{:04X}", speaker.code))
            .unwrap_or_default();

        let decoded = entry.plain_text();
        let fields = [
            entry.key.as_str(),
            speaker.as_str(),
            speaker_code.as_str(),
            entry.text.as_str(),
            decoded.as_str(),
        ];
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&csv_field(field));
        }
        out.push(',');
        out.push_str(&entry.offset.to_string());
        out.push(',');
        out.push_str(&entry.raw_units.len().to_string());
        out.push(',');
        out.push_str(&entry.byte_len().to_string());
        out.push('\n');
    }

    out
}

fn push_header(out: &mut String, gxt: &GxtFile, source: Option<&Path>) {
    out.push_str("# GTA2 GXT export\n");
    if let Some(source) = source {
        out.push_str("# Source: ");
        out.push_str(
            &source
                .file_name()
                .unwrap_or(source.as_os_str())
                .to_string_lossy(),
        );
        out.push('\n');
    }
    out.push_str(&format!(
        "# Language: {} ({})\n",
        gxt.language.code(),
        gxt.language.label()
    ));
    out.push_str(&format!("# Version: {}\n", gxt.version));
    out.push_str(&format!("# Entries: {}\n", gxt.entries.len()));
    out.push_str(&format!("# Dialogue entries: {}\n", gxt.dialogue_count()));
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:X}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn csv_field(field: &str) -> String {
    // Spreadsheet programs may execute cells that begin with a formula
    // character. Prefix those fields with an apostrophe so exported GXT text
    // stays data even when it contains something like `=HYPERLINK(...)`.
    let first = field
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .chars()
        .next();
    let formula_like = first.is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@'));
    let starts_with_control = field.starts_with('\t') || field.starts_with('\r');

    let guarded;
    let field = if formula_like || starts_with_control {
        guarded = format!("'{field}");
        guarded.as_str()
    } else {
        field
    };

    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::gxt::{GxtEntry, GxtLanguage, GxtSpeaker};

    fn sample() -> GxtFile {
        GxtFile {
            language: GxtLanguage::English,
            version: 100,
            tkey_offset: 6,
            tkey_size: 24,
            tdat_offset: 30,
            tdat_size: 40,
            entries: vec![
                GxtEntry {
                    key: "1001".to_string(),
                    raw_key: *b"1001\0\0\0\0",
                    offset: 0,
                    raw_units: vec![0x0048, 0x0069],
                    speaker: Some(GxtSpeaker::new(0x2179)),
                    text: "#Hi, \"there\"\nnext".to_string(),
                    markup: true,
                    code_unit_bytes: 2,
                },
                GxtEntry {
                    key: "menu".to_string(),
                    raw_key: *b"menu\0\0\0\0",
                    offset: 4,
                    raw_units: vec![0x0026, 0x004A],
                    speaker: None,
                    text: "&Join".to_string(),
                    markup: true,
                    code_unit_bytes: 2,
                },
            ],
        }
    }

    #[test]
    fn text_export_has_a_header_and_one_line_per_entry() {
        let output = export_text(&sample(), Some(Path::new("e.gxt")));
        assert!(output.starts_with("# GTA2 GXT export\n# Source: e.gxt\n"));
        assert!(output.contains("# Language: E (English)\n"));
        assert!(output.contains("# Entries: 2\n"));
        assert!(output.contains("1001\tYakuza\t#Hi, \"there\"\\nnext\n"));
        assert!(output.ends_with("menu\t\t&Join\n"));
    }

    #[test]
    fn csv_export_quotes_special_characters() {
        let output = export_csv(&sample(), Some(Path::new("e.gxt")));
        assert!(output
            .starts_with("key,speaker,speaker_code,text,decoded_text,offset,code_units,bytes\n"));
        assert!(output.contains("1001,Yakuza,0x2179,\"#Hi, \"\"there\"\"\nnext\""));
        assert!(output.ends_with("menu,,,&Join,Join,4,2,4\n"), "{output:?}");
    }

    #[test]
    fn csv_export_neutralises_formula_like_fields() {
        let mut gxt = sample();
        gxt.entries[0].key = "=KEY".to_string();
        gxt.entries[0].text = "=cmd|' /C calc'!A0".to_string();
        gxt.entries[1].text = "\t+SUM(1,2)".to_string();

        let output = export_csv(&gxt, None);
        assert!(output.contains("'=KEY,"), "{output:?}");
        assert!(output.contains("'=cmd|' /C calc'!A0"), "{output:?}");
        assert!(output.contains("'\t+SUM(1,2)"), "{output:?}");
        assert!(!output.contains("\n=KEY,"), "{output:?}");
    }

    #[test]
    fn export_format_matches_its_file_extension() {
        assert_eq!(ExportFormat::Text.extension(), "txt");
        assert_eq!(ExportFormat::Csv.extension(), "csv");
        assert_eq!(
            export(&sample(), None, ExportFormat::Text),
            export_text(&sample(), None)
        );
        assert_eq!(
            export(&sample(), None, ExportFormat::Csv),
            export_csv(&sample(), None)
        );
    }
}
