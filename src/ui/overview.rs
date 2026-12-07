//! The Overview tab: file metadata, speaker counts and format notes.

use super::empty_state;
use crate::app::{is_numeric_key, App, SourceKind};
use crate::storage::format_bytes;
use eframe::egui::{self, RichText};

impl App {
    pub(crate) fn overview(&mut self, ui: &mut egui::Ui) {
        let Some(gxt) = &self.gxt else {
            empty_state(ui);
            return;
        };

        let numeric = gxt
            .entries
            .iter()
            .filter(|entry| is_numeric_key(&entry.key))
            .count();
        let named = gxt.entries.len() - numeric;

        let path = self
            .loaded_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let language = format!("{} ({})", gxt.language.label(), gxt.language.code());
        let file_size = format_bytes(self.file_size);

        let mut speakers = gxt.speaker_counts();
        speakers.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        ui.columns(2, |columns| {
            columns[0].heading("File overview");
            columns[0].add_space(4.0);
            egui::Grid::new("file-overview")
                .num_columns(2)
                .spacing([14.0, 5.0])
                .show(&mut columns[0], |ui| {
                    ui.label("Path");
                    ui.add(egui::Label::new(RichText::new(&path).monospace()).truncate())
                        .on_hover_text(&path);
                    ui.end_row();

                    match self.format {
                        SourceKind::PsxFxt => {
                            ui.label("Format");
                            ui.monospace("GTA2 PS1 FXT");
                            ui.end_row();
                        }
                        SourceKind::Gta1Fxt => {
                            ui.label("Format");
                            ui.monospace("GTA1 FXT");
                            ui.end_row();
                        }
                        SourceKind::Gxt => {
                            ui.label("Language");
                            ui.monospace(&language);
                            ui.end_row();

                            ui.label("Version");
                            ui.monospace(gxt.version.to_string());
                            ui.end_row();
                        }
                    }

                    ui.label("File size");
                    ui.monospace(&file_size);
                    ui.end_row();

                    ui.label("Entries");
                    ui.monospace(gxt.entries.len().to_string());
                    ui.end_row();

                    if self.format != SourceKind::Gta1Fxt {
                        ui.label("Dialogue lines");
                        ui.monospace(gxt.dialogue_count().to_string());
                        ui.end_row();
                    }

                    match self.format {
                        SourceKind::PsxFxt => {
                            let info = self
                                .fxt_info
                                .as_ref()
                                .expect("PS1 FXT info present for PS1 FXT files");
                            ui.label("Phrases");
                            ui.monospace(info.phrase_count.to_string());
                            ui.end_row();

                            ui.label("Characters (CTRN)");
                            ui.monospace(info.char_count.to_string());
                            ui.end_row();

                            ui.label("Symbol widths");
                            ui.monospace(format!(
                                "{} bits/character, {} bits/phrase",
                                info.phrase_bits, info.string_bits
                            ));
                            ui.end_row();
                        }
                        SourceKind::Gta1Fxt => {
                            ui.label("Numeric keys");
                            ui.monospace(numeric.to_string());
                            ui.end_row();

                            ui.label("Named keys");
                            ui.monospace(named.to_string());
                            ui.end_row();
                        }
                        SourceKind::Gxt => {
                            ui.label("Numeric keys");
                            ui.monospace(numeric.to_string());
                            ui.end_row();

                            ui.label("Named keys");
                            ui.monospace(named.to_string());
                            ui.end_row();

                            ui.label("TKEY block");
                            ui.monospace(format!(
                                "0x{:X}, {}",
                                gxt.tkey_offset,
                                format_bytes(gxt.tkey_size)
                            ));
                            ui.end_row();

                            ui.label("TDAT block");
                            ui.monospace(format!(
                                "0x{:X}, {}",
                                gxt.tdat_offset,
                                format_bytes(gxt.tdat_size)
                            ));
                            ui.end_row();
                        }
                    }
                });

            columns[1].heading(if self.format == SourceKind::Gta1Fxt {
                "Notes"
            } else {
                "Speakers"
            });
            columns[1].add_space(4.0);
            if self.format == SourceKind::Gta1Fxt {
                columns[1].label(
                    "GTA1 FXT files name every record with an inline [key] and do not \
                     store dialogue speaker codes.",
                );
            } else if speakers.is_empty() {
                columns[1].label("No dialogue speaker codes were found in this file.");
            } else {
                egui::Grid::new("speaker-table")
                    .num_columns(2)
                    .striped(true)
                    .spacing([20.0, 4.0])
                    .show(&mut columns[1], |ui| {
                        ui.strong("Speaker");
                        ui.strong("Entries");
                        ui.end_row();
                        for (speaker, count) in &speakers {
                            ui.monospace(speaker);
                            ui.monospace(count.to_string());
                            ui.end_row();
                        }
                    });
            }
        });

        ui.add_space(8.0);
        ui.separator();
        ui.heading("Format notes");
        ui.add_space(4.0);
        match self.format {
            SourceKind::PsxFxt => {
                ui.label(
                    "This is a GTA2 PS1 FXT file: the text is stored as a compressed \
                     phrase table. Each string is a list of phrases joined by single \
                     spaces, and the phrases are stored alphabetically in the PHRZ \
                     chunk. TKEY holds byte offsets into the decompressed text, one per \
                     string, in key order; the key names themselves live in the game \
                     code and are not stored in the file, so entries are numbered by \
                     position here. A leading lowercase letter (k, l, m, n, r, s, y, z) \
                     names the faction speaking the line. Saving rebuilds the phrase \
                     table and keeps every key pointing at its original string slot.",
                );
            }
            SourceKind::Gta1Fxt => {
                ui.label(
                    "This is a GTA1 or GTA London FXT file. The file is a sequence of \
                     [name]text records, one per line, ending with an empty [] record. \
                     Names are stored inline and unchanged when the file is saved. Text \
                     is stored as Windows-1252 bytes with a light obfuscation: each byte \
                     is shifted and the first eight bytes are masked with a fixed key. \
                     Accented letters use a two-byte escape, and newlines are stored as \
                     0x01. Saving rewrites the edited records and keeps every other \
                     record's original bytes and the file's footer.",
                );
            }
            SourceKind::Gxt => {
                ui.label(
                    "Keys are stored alphabetically. TDAT offsets are relative to the \
                     first byte after the TDAT header. Text uses GTA2's own character \
                     table, so accented EFIGS characters and gang speaker codes are \
                     decoded explicitly.",
                );
            }
        }
        ui.add_space(4.0);
        if self.format == SourceKind::Gta1Fxt {
            ui.label(
                "GTA1 text does not use GTA2's # highlight or & accelerator markers; \
                 those characters are stored and shown literally. Game control codes \
                 such as ~ and %s are left untouched.",
            );
        } else {
            ui.label(RichText::new("Text markers").strong());
            egui::Grid::new("format-markers")
                .num_columns(2)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    ui.monospace("*");
                    ui.label("line break (credits screen only)");
                    ui.end_row();

                    ui.monospace("#W  #B  #C  #G");
                    ui.label("credits colours: white, blue, cyan and green");
                    ui.end_row();

                    ui.monospace("#");
                    ui.label("toggles the light-blue highlight in mission and menu text");
                    ui.end_row();

                    ui.monospace("&");
                    ui.label("marks the next character as a keyboard accelerator in menus");
                    ui.end_row();

                    ui.monospace("@  _  {  |");
                    ui.label("stored in GTA2's table as the glyphs ™  °  ❤  ◯");
                    ui.end_row();
                });
        }
        ui.add_space(4.0);
        ui.label(
            "Editing is locked by default. Unlocking asks for a backup, and the source \
             .gxt or .fxt file is only written when you press Save.",
        );
    }
}
