//! The entry list with search and filters, and the selected entry's detail
//! pane with the text editor.

use super::empty_state;
use super::widgets::{
    entry_row, entry_row_job, is_credits_key, text_job, ROW_HEIGHT, SPEAKER_COLOUR,
};
use crate::app::{App, EntryFilter, SourceKind};
use crate::fxt;
use crate::gta1fxt::{self, Gta1Info};
use crate::gxt::{self, GxtTextCodec};
use eframe::egui::{self, Color32, RichText};

impl App {
    pub(crate) fn entry_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("Entries");
        ui.add_space(4.0);

        let search = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Filter by key or text…")
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
        }
        let mut filter_changed = search.changed();

        ui.horizontal_wrapped(|ui| {
            for filter in EntryFilter::ALL {
                filter_changed |= ui
                    .selectable_value(&mut self.filter, filter, filter.label())
                    .changed();
            }
        });

        if filter_changed {
            self.recompute_filter();
            self.ensure_selection();
        }

        let total = self.gxt.as_ref().map(|gxt| gxt.entries.len()).unwrap_or(0);
        ui.label(format!("{} of {total} entries", self.filtered.len()));
        ui.separator();

        if self.gxt.is_none() {
            ui.label("Load a .gxt or .fxt file to browse its entries.");
            return;
        }

        if self.filtered.is_empty() {
            ui.label("No entries match the current filter.");
            return;
        }

        let mut clicked = None;
        {
            let entries = &self.gxt.as_ref().expect("checked above").entries;
            let filtered = &self.filtered;
            let dirty_entries = &self.dirty_entries;
            let selected = self.selected;
            let visuals = ui.visuals().clone();

            let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if std::mem::take(&mut self.scroll_to_selected) {
                let position = filtered
                    .iter()
                    .position(|&index| index == selected)
                    .unwrap_or(0);
                let row_height = ROW_HEIGHT + ui.spacing().item_spacing.y;
                let viewport_height = ui.available_height();
                let offset =
                    position as f32 * row_height - (viewport_height - ROW_HEIGHT).max(0.0) / 2.0;
                scroll = scroll.vertical_scroll_offset(offset.max(0.0));
            }

            scroll.show_rows(ui, ROW_HEIGHT, filtered.len(), |ui, rows| {
                for row in rows {
                    let index = filtered[row];
                    let entry = &entries[index];
                    let job = entry_row_job(
                        entry,
                        visuals.text_color(),
                        visuals.weak_text_color(),
                        visuals.warn_fg_color,
                        dirty_entries.contains(&index),
                    );
                    if entry_row(ui, selected == index, job).clicked() {
                        clicked = Some(index);
                    }
                }
            });
        }

        if let Some(index) = clicked {
            self.selected = index;
        }
    }

    pub(crate) fn entry_detail(&mut self, ui: &mut egui::Ui) {
        let entry_count = self.gxt.as_ref().map(|gxt| gxt.entries.len()).unwrap_or(0);
        if entry_count == 0 {
            empty_state(ui);
            return;
        }

        if self.filtered.is_empty() {
            ui.heading("No matching entries");
            ui.add_space(6.0);
            ui.label("Clear the search box or choose a different filter.");
            return;
        }

        let position = self
            .filtered
            .iter()
            .position(|&index| index == self.selected)
            .unwrap_or(0);
        let mut target = None;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(position > 0, egui::Button::new("◀ Previous"))
                .clicked()
            {
                target = position
                    .checked_sub(1)
                    .and_then(|previous| self.filtered.get(previous).copied());
            }
            if ui
                .add_enabled(
                    position + 1 < self.filtered.len(),
                    egui::Button::new("Next ▶"),
                )
                .clicked()
            {
                target = self.filtered.get(position + 1).copied();
            }
            ui.label(format!("{} / {}", position + 1, self.filtered.len()));
            ui.separator();
            ui.label(format!("{entry_count} entries in file"));
        });
        if let Some(index) = target {
            self.selected = index;
        }

        let Some(mut entry) = self
            .gxt
            .as_ref()
            .and_then(|gxt| gxt.entries.get(self.selected))
            .cloned()
        else {
            return;
        };

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.heading(entry.key.as_str());
            if let Some(speaker) = entry.speaker {
                let name = speaker
                    .name()
                    .map(str::to_string)
                    .unwrap_or_else(|| speaker.label());
                ui.label(RichText::new(name).strong().color(SPEAKER_COLOUR));
                ui.monospace(format!("0x{:04X}", speaker.code));
            }
        });

        ui.horizontal_wrapped(|ui| {
            let offset_label = if self.format == SourceKind::Gxt {
                "TDAT offset"
            } else {
                "Text offset"
            };
            ui.label(format!("{offset_label} 0x{:X}", entry.offset));
            ui.separator();
            if entry.code_unit_bytes == 1 {
                ui.label(format!("{} encoded bytes", entry.byte_len()));
            } else {
                ui.label(format!("{} code units", entry.raw_units.len()));
                ui.separator();
                ui.label(format!("{} bytes", entry.byte_len()));
            }
            ui.separator();
            ui.label(if entry.speaker.is_some() {
                "Dialogue line"
            } else {
                "Plain string"
            });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy text").clicked() {
                ui.ctx().copy_text(entry.plain_text());
                self.notice = Some("Copied the decoded text.".to_string());
            }
            if ui.button("Copy key").clicked() {
                ui.ctx().copy_text(entry.key.clone());
                self.notice = Some("Copied the key.".to_string());
            }
            if entry.markup {
                ui.checkbox(&mut self.show_markers, "Show formatting markers");
            }
            let hint = if !entry.markup {
                "GTA1 text; # and & are ordinary characters"
            } else if is_credits_key(&entry.key) {
                "#W/#B/#C/#G = colours   * = line break"
            } else {
                "# = highlight toggle   & = menu accelerator"
            };
            ui.label(RichText::new(hint).small().weak());
        });

        ui.add_space(6.0);
        ui.label(RichText::new("Text").strong());
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if entry.text.is_empty() {
                ui.label(RichText::new("(empty string)").italics().weak());
            } else {
                let width = ui.available_width();
                let job = text_job(
                    &entry.text,
                    self.show_markers,
                    width,
                    ui.visuals().text_color(),
                    ui.visuals().hyperlink_color,
                    is_credits_key(&entry.key),
                    entry.markup,
                );
                ui.add(egui::Label::new(job).selectable(true).wrap());
            }
        });

        ui.add_space(8.0);
        if self.locked {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("🔒 Editing is locked.").weak());
                if ui.button("Unlock editing…").clicked() {
                    self.show_unlock_warning = true;
                    self.unlock_error = None;
                }
            });
        } else {
            ui.label(RichText::new("Edit text").strong());
            let hint = if entry.markup {
                "GTA2 text; # and & markers are kept as typed"
            } else {
                "GTA1 text; # and & are ordinary characters"
            };
            let response = ui.add(
                egui::TextEdit::multiline(&mut entry.text)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
            if response.changed() {
                self.set_entry_text(self.selected, entry.text.clone());
            }
            if response.lost_focus() {
                self.recompute_filter();
                self.ensure_selection();
            }

            let validation = match self.format {
                SourceKind::PsxFxt => fxt::entry_units(&entry).map(|_| ()),
                SourceKind::Gta1Fxt => gta1fxt::validate_text(
                    &entry.text,
                    self.gta1_info.as_ref().is_some_and(Gta1Info::is_japanese),
                ),
                SourceKind::Gxt => {
                    let codec = self.gxt.as_ref().map_or(GxtTextCodec::Efigs, |gxt| {
                        GxtTextCodec::for_entry(gxt.language, &entry.key)
                    });
                    gxt::encode_text_with(&entry.text, codec).map(|_| ())
                }
            };
            match validation {
                Ok(()) => {
                    let hint = match self.format {
                        SourceKind::PsxFxt => {
                            "FXT words are separated by single spaces; markers are stored literally."
                        }
                        SourceKind::Gta1Fxt => {
                            "Text is stored as Windows-1252 bytes; newlines are allowed."
                        }
                        SourceKind::Gxt => {
                            "Formatting markers are stored literally. Newlines are allowed."
                        }
                    };
                    ui.label(RichText::new(hint).small().weak());
                }
                Err(error) => {
                    ui.colored_label(Color32::from_rgb(235, 110, 110), error);
                }
            }
        }

        ui.add_space(8.0);
        let raw_title = if entry.code_unit_bytes == 1 {
            "Raw encoded bytes"
        } else {
            "Raw code units"
        };
        egui::CollapsingHeader::new(raw_title)
            .default_open(false)
            .show(ui, |ui| {
                if entry.raw_units.is_empty() {
                    ui.label(RichText::new("(none)").italics().weak());
                } else {
                    ui.add(
                        egui::Label::new(RichText::new(entry.hex_units()).monospace().size(12.0))
                            .selectable(true)
                            .wrap(),
                    );
                }
            });
    }
}
