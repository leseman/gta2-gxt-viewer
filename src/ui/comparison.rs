//! Side-by-side comparison of two GTA2 `.gxt` files, aligned by key.

use super::empty_state;
use super::widgets::{
    entry_row, is_credits_key, text_edit_box, text_job, ROW_HEIGHT, SPEAKER_COLOUR,
};
use crate::app::{App, SourceKind};
use crate::gta1fxt::Gta1Info;
use crate::gxt::{GxtEntry, GxtFile, GxtLanguage};
use eframe::egui::{self, Color32, FontId, RichText};

impl App {
    pub(crate) fn comparison_tab(&mut self, ui: &mut egui::Ui) {
        // Header showing both file names
        ui.horizontal(|ui| {
            if let Some(ref path1) = self.loaded_path {
                ui.label(
                    path1
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            }
            ui.separator();
            if let Some(ref path2) = self.gxt2_path {
                ui.label(
                    path2
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            }
        });
        ui.separator();

        egui::Panel::left("comparison-entry-list")
            .resizable(true)
            .default_size(320.0)
            .show(ui, |ui| self.comparison_entry_list(ui));

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.comparison_entry_detail(ui));
        });
    }

    fn comparison_entry_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("Entries");
        ui.add_space(4.0);

        let Some(gxt1) = self.gxt.as_ref() else {
            ui.label("No primary file loaded.");
            return;
        };
        let Some(gxt2) = self.gxt2.as_ref() else {
            ui.label("No comparison file loaded.");
            return;
        };

        let (key_index1, key_index2, all_keys) = comparison_key_alignment(gxt1, gxt2);

        let shared = all_keys
            .iter()
            .filter(|key| key_index1.contains_key(*key) && key_index2.contains_key(*key))
            .count();
        ui.label(format!("{} keys, {} in both files", all_keys.len(), shared));
        ui.separator();

        if all_keys.is_empty() {
            ui.label("No entries to compare.");
            return;
        }

        let mut clicked = None;
        {
            let entries1 = &gxt1.entries;
            let entries2 = &gxt2.entries;
            let selected = self.comparison_selected;
            let visuals = ui.visuals().clone();

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, all_keys.len(), |ui, rows| {
                    for row in rows {
                        let key = all_keys[row];
                        let entry1 = key_index1.get(key).map(|&index| &entries1[index]);
                        let entry2 = key_index2.get(key).map(|&index| &entries2[index]);

                        let job = comparison_row_job(
                            entry1,
                            entry2,
                            visuals.text_color(),
                            visuals.weak_text_color(),
                            visuals.warn_fg_color,
                        );
                        if entry_row(ui, selected == row, job).clicked() {
                            clicked = Some(row);
                        }
                    }
                });
        }

        if let Some(row) = clicked {
            self.comparison_selected = row;
        }
    }

    fn comparison_entry_detail(&mut self, ui: &mut egui::Ui) {
        let Some(gxt1) = self.gxt.as_ref() else {
            empty_state(ui);
            return;
        };
        let Some(gxt2) = self.gxt2.as_ref() else {
            empty_state(ui);
            return;
        };

        // Resolve the selected comparison row to a key, then look that key up
        // in each file independently: a key missing from one file simply shows
        // an empty column.
        let (key_index1, key_index2, all_keys) = comparison_key_alignment(gxt1, gxt2);

        let row = self
            .comparison_selected
            .min(all_keys.len().saturating_sub(1));
        let selected_key = all_keys.get(row).copied();

        let entry1_index = selected_key.and_then(|key| key_index1.get(key)).copied();
        let entry2_index = selected_key.and_then(|key| key_index2.get(key)).copied();

        let entry1 = entry1_index
            .and_then(|index| gxt1.entries.get(index))
            .cloned();
        let entry2 = entry2_index
            .and_then(|index| gxt2.entries.get(index))
            .cloned();

        let key = selected_key.unwrap_or("");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.heading(key);
            ui.label(RichText::new(format!("row {} of {}", row + 1, all_keys.len())).weak());
        });

        let label1 = source_label(self.format, gxt1);
        let label2 = source_label(self.gxt2_format, gxt2);
        let language1 = gxt1.language;
        let format1 = self.format;
        let gta1_japanese = self.gta1_info.as_ref().is_some_and(Gta1Info::is_japanese);

        // The primary column is editable when editing is unlocked (edits go
        // through set_entry_text, so dirty tracking and saving work as
        // usual); the comparison column is always read-only.
        ui.columns(2, |columns| {
            columns[0].label(RichText::new(format!("Primary — {label1}")).strong());
            if let Some(mut entry) = entry1 {
                comparison_entry_header(&mut columns[0], &entry);
                comparison_text_view(&mut columns[0], &entry);
                columns[0].add_space(8.0);
                if self.locked {
                    columns[0].horizontal_wrapped(|ui| {
                        ui.label(RichText::new("🔒 Editing is locked.").weak());
                        if ui.button("Unlock editing…").clicked() {
                            self.show_unlock_warning = true;
                            self.unlock_error = None;
                        }
                    });
                } else {
                    let response = text_edit_box(
                        &mut columns[0],
                        &mut entry,
                        format1,
                        language1,
                        gta1_japanese,
                    );
                    if response.changed() {
                        if let Some(index) = entry1_index {
                            self.set_entry_text(index, entry.text.clone());
                        }
                    }
                }
            } else {
                columns[0].label(RichText::new("No entry in primary file.").weak());
            }

            columns[1].label(RichText::new(format!("Comparison — {label2}")).strong());
            if let Some(entry) = entry2 {
                comparison_entry_header(&mut columns[1], &entry);
                comparison_text_view(&mut columns[1], &entry);
                columns[1].add_space(8.0);
                columns[1].label(RichText::new("🔒 The comparison file is read-only.").weak());
            } else {
                columns[1].label(RichText::new("No entry in comparison file.").weak());
            }
        });
    }
}

/// Align two GXT files by key for the comparison view.
///
/// Returns a map from each key to its entry index in each file, plus every
/// key that appears in either file — primary-file keys first, in file order,
/// then comparison-only keys.
fn comparison_key_alignment<'a>(
    gxt1: &'a GxtFile,
    gxt2: &'a GxtFile,
) -> (
    std::collections::HashMap<&'a str, usize>,
    std::collections::HashMap<&'a str, usize>,
    Vec<&'a str>,
) {
    let key_index1: std::collections::HashMap<&str, usize> = gxt1
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.key.as_str(), index))
        .collect();
    let key_index2: std::collections::HashMap<&str, usize> = gxt2
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.key.as_str(), index))
        .collect();

    let mut seen = std::collections::HashSet::new();
    let mut all_keys: Vec<&str> = Vec::new();
    for entry in gxt1.entries.iter().chain(gxt2.entries.iter()) {
        if seen.insert(entry.key.as_str()) {
            all_keys.push(entry.key.as_str());
        }
    }

    (key_index1, key_index2, all_keys)
}

/// One row of the comparison entry list: the key, then both texts side by
/// side with a marker when they differ.
fn comparison_row_job(
    entry1: Option<&GxtEntry>,
    entry2: Option<&GxtEntry>,
    text_colour: Color32,
    weak_colour: Color32,
    diff_colour: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;

    let key = entry1
        .map(|entry| entry.key.as_str())
        .or_else(|| entry2.map(|entry| entry.key.as_str()))
        .unwrap_or("");
    job.append(
        key,
        0.0,
        egui::TextFormat {
            font_id: FontId::monospace(13.0),
            color: text_colour,
            ..Default::default()
        },
    );

    job.append(
        "\n",
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: weak_colour,
            ..Default::default()
        },
    );

    let preview =
        |entry: Option<&GxtEntry>| entry.map(|entry| entry.preview(40)).unwrap_or_default();
    let left = preview(entry1);
    let right = preview(entry2);
    let same = entry1.is_some() && entry2.is_some() && left == right;

    job.append(
        if left.is_empty() { "(empty)" } else { &left },
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: if same { weak_colour } else { text_colour },
            ..Default::default()
        },
    );

    job.append(
        if same { "  =" } else { "  ≠" },
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: if same { weak_colour } else { diff_colour },
            ..Default::default()
        },
    );

    job.append(
        if right.is_empty() { "(empty)" } else { &right },
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: if same { weak_colour } else { text_colour },
            ..Default::default()
        },
    );

    job
}

fn comparison_entry_header(ui: &mut egui::Ui, entry: &GxtEntry) {
    if let Some(speaker) = entry.speaker {
        let name = speaker
            .name()
            .map(str::to_string)
            .unwrap_or_else(|| speaker.label());
        ui.label(RichText::new(name).strong().color(SPEAKER_COLOUR));
        ui.monospace(format!("0x{:04X}", speaker.code));
    }
}

pub(crate) fn comparison_text_view(ui: &mut egui::Ui, entry: &GxtEntry) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Code units").small().weak());
        ui.monospace(entry.hex_units());
    });

    ui.add_space(4.0);
    ui.label(RichText::new("Text").strong());
    egui::Frame::group(ui.style()).show(ui, |ui| {
        if entry.text.is_empty() {
            ui.label(RichText::new("(empty string)").italics().weak());
        } else {
            let width = ui.available_width();
            let job = text_job(
                &entry.text,
                false,
                width,
                ui.visuals().text_color(),
                ui.visuals().hyperlink_color,
                is_credits_key(&entry.key),
                entry.markup,
            );
            ui.add(egui::Label::new(job).selectable(true).wrap());
        }
    });
}

/// Label for one comparison column: the language for GXT files, the format
/// name (plus language, where it is known) for FXT files.
fn source_label(format: SourceKind, gxt: &GxtFile) -> String {
    match format {
        SourceKind::Gxt => gxt.language.label().to_string(),
        SourceKind::Gta1Fxt => {
            if gxt.language == GxtLanguage::Japanese {
                "GTA1 FXT — Japanese".to_string()
            } else {
                "GTA1 FXT".to_string()
            }
        }
        SourceKind::PsxFxt => "GTA2 PS1 FXT".to_string(),
    }
}
