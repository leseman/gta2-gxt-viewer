//! egui rendering: the toolbar, entry list, detail panes and overview.

use crate::app::{is_numeric_key, App, EntryFilter, SourceKind, Tab};
use crate::export::ExportFormat;
use crate::fxt;
use crate::gta1fxt::{self, Gta1Info};
use crate::gxt::{self, styled_runs, GxtEntry, GxtFile, GxtTextCodec};
use crate::storage::{backup_dir, backup_file, format_bytes};
use eframe::egui::{self, Color32, FontId, RichText, Stroke};
use std::path::PathBuf;

const ROW_HEIGHT: f32 = 46.0;

const SPEAKER_COLOUR: Color32 = Color32::from_rgb(245, 190, 95);

impl App {
    pub(crate) fn unlock_modal(&mut self, ctx: &egui::Context) {
        if !self.show_unlock_warning {
            return;
        }

        #[derive(Clone, Copy)]
        enum Action {
            Backup,
            Unlock,
        }

        let source = self.loaded_path.clone();
        let backup_directory = backup_dir();
        let mut action = None;
        let mut cancel = false;

        let response = egui::Modal::new(egui::Id::unique("unlock-editing")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("Unlock editing?");
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Editing writes directly to the loaded .gxt or .fxt file. Mistakes can \
                     make the file unreadable or stop the game from loading it.",
                )
                .strong(),
            );
            if let Some(path) = &source {
                ui.add_space(4.0);
                ui.monospace(path.display().to_string());
            }
            ui.add_space(8.0);
            ui.label(
                "Backing up first is strongly recommended. The source file is not changed \
                 until you press Save.",
            );
            ui.label(format!(
                "Backups are stored in: {}",
                backup_directory.display()
            ));

            if let Some(error) = &self.unlock_error {
                ui.add_space(6.0);
                ui.colored_label(Color32::from_rgb(235, 110, 110), error);
            }

            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Back up and unlock").clicked() {
                    action = Some(Action::Backup);
                }
                if ui.button("Unlock without backup").clicked() {
                    action = Some(Action::Unlock);
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if action.is_none() && response.should_close() {
            cancel = true;
        }

        match action {
            Some(Action::Backup) => {
                let Some(path) = source else {
                    self.unlock_error = Some("No loaded file is available to back up.".to_string());
                    return;
                };
                match backup_file(&path) {
                    Ok(backup) => {
                        self.locked = false;
                        self.show_unlock_warning = false;
                        self.unlock_error = None;
                        self.error = None;
                        self.notice = Some(format!(
                            "Backed up {} to {}. Editing unlocked.",
                            path.file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string()),
                            backup.display()
                        ));
                    }
                    Err(error) => {
                        self.unlock_error = Some(error);
                    }
                }
            }
            Some(Action::Unlock) => {
                self.locked = false;
                self.show_unlock_warning = false;
                self.unlock_error = None;
                self.notice = Some("Editing unlocked without a backup.".to_string());
                self.error = None;
            }
            None if cancel => {
                self.show_unlock_warning = false;
                self.unlock_error = None;
            }
            None => {}
        }
    }

    pub(crate) fn revert_modal(&mut self, ctx: &egui::Context) {
        if !self.show_revert_warning {
            return;
        }

        let count = self.dirty_entries.len();
        let mut discard = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("revert-editing")).show(ctx, |ui| {
            ui.set_max_width(430.0);
            ui.heading("Discard unsaved changes?");
            ui.add_space(6.0);
            ui.label(format!(
                "This will restore the original text for {count} changed {}.",
                if count == 1 { "entry" } else { "entries" }
            ));
            ui.label(
                "The .gxt or .fxt file itself has not been written, so this cannot be undone.",
            );
            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Discard changes").clicked() {
                    discard = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if !discard && response.should_close() {
            cancel = true;
        }

        if discard {
            self.show_revert_warning = false;
            self.revert_changes();
        } else if cancel {
            self.show_revert_warning = false;
        }
    }

    pub(crate) fn pending_load_modal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pending_load.clone() else {
            return;
        };

        let count = self.dirty_entries.len();
        let mut discard = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("pending-load")).show(ctx, |ui| {
            ui.set_max_width(470.0);
            ui.heading("Unsaved changes");
            ui.add_space(6.0);
            ui.label(format!(
                "Opening another file will discard {count} unsaved {}.",
                if count == 1 { "edit" } else { "edits" }
            ));
            ui.monospace(path.display().to_string());
            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Discard and open").clicked() {
                    discard = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

        if !discard && response.should_close() {
            cancel = true;
        }

        if discard {
            self.pending_load = None;
            self.dirty_entries.clear();
            self.load_path(path);
        } else if cancel {
            self.pending_load = None;
        }
    }

    pub(crate) fn toolbar(&mut self, ui: &mut egui::Ui) {
        let mut load_requested = false;
        let mut compare_requested = false;
        let mut close_comparison_requested = false;
        let mut browse_requested = false;
        let mut export_requested = None;
        let mut save_requested = false;
        let mut revert_requested = false;
        let mut unlock_requested = false;
        let mut lock_requested = false;

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label("File");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.path_field)
                        .hint_text("Path to a .gxt or .fxt file (e.g. data/e.gxt)")
                        .desired_width((ui.available_width() - 260.0).max(200.0)),
                );
                let entered =
                    edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ui.button("Load").clicked() || entered {
                    load_requested = true;
                }
                if ui.button("Compare…").clicked() {
                    compare_requested = true;
                }
                if self.gxt2.is_some() && ui.button("Close comparison").clicked() {
                    close_comparison_requested = true;
                }
                if ui.button("Browse…").clicked() {
                    browse_requested = true;
                }
            });

            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Entries, "Entries");
                if self.gxt2.is_some() {
                    ui.selectable_value(&mut self.tab, Tab::Comparison, "Compare");
                }
                ui.selectable_value(&mut self.tab, Tab::Overview, "Overview");

                ui.menu_button("Export…", |ui| {
                    for format in [ExportFormat::Text, ExportFormat::Csv] {
                        if ui.button(format.label()).clicked() {
                            export_requested = Some(format);
                            ui.close();
                        }
                    }
                });

                ui.separator();
                if self.locked {
                    ui.label(RichText::new("🔒 Editing locked").weak());
                    if ui.button("Unlock editing…").clicked() {
                        unlock_requested = true;
                    }
                } else {
                    ui.label(RichText::new("🔓 Editing").color(Color32::from_rgb(235, 190, 100)));
                    let lock = ui.add_enabled(
                        self.dirty_entries.is_empty(),
                        egui::Button::new("Lock editing"),
                    );
                    if lock.clicked() {
                        lock_requested = true;
                    }
                    if !self.dirty_entries.is_empty() {
                        lock.on_disabled_hover_text("Save or revert your changes first.");
                    }
                }

                if ui
                    .add_enabled(
                        !self.locked && self.has_unsaved_changes(),
                        egui::Button::new("Save"),
                    )
                    .clicked()
                {
                    save_requested = true;
                }
                if ui
                    .add_enabled(
                        !self.locked && self.has_unsaved_changes(),
                        egui::Button::new("Revert…"),
                    )
                    .clicked()
                {
                    revert_requested = true;
                }
                if self.has_unsaved_changes() {
                    ui.label(
                        RichText::new("● Unsaved changes").color(Color32::from_rgb(235, 190, 100)),
                    );
                }

                if let Some(path) = &self.loaded_path {
                    ui.separator();
                    let format_label = match self.format {
                        SourceKind::PsxFxt => "GTA2 PS1 FXT".to_string(),
                        SourceKind::Gta1Fxt => "GTA1 FXT".to_string(),
                        SourceKind::Gxt => self
                            .gxt
                            .as_ref()
                            .map(|gxt| format!("GBL{} v{}", gxt.language.code(), gxt.version))
                            .unwrap_or_else(|| "not parsed".to_string()),
                    };
                    ui.label(format!(
                        "{}  •  {}  •  {}",
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string()),
                        format_bytes(self.file_size),
                        format_label,
                    ));
                }
            });

            if let Some(error) = &self.error {
                ui.colored_label(Color32::from_rgb(235, 110, 110), error);
            }
            if let Some(notice) = &self.notice {
                ui.colored_label(Color32::from_rgb(120, 200, 120), notice);
            }
            ui.add_space(3.0);
        });

        if unlock_requested {
            self.show_unlock_warning = true;
            self.unlock_error = None;
        }
        if lock_requested {
            self.locked = true;
        }
        if save_requested {
            self.save_changes();
        }
        if revert_requested {
            self.show_revert_warning = true;
        }

        if let Some(format) = export_requested {
            self.export_file(format);
        } else if compare_requested {
            self.browse_for_comparison();
        } else if close_comparison_requested {
            self.clear_comparison();
        } else if browse_requested {
            self.browse_for_file();
        } else if load_requested {
            let path = self.path_field.trim().to_string();
            if path.is_empty() {
                self.error = Some("Enter the path to a .gxt or .fxt file.".to_string());
            } else {
                self.request_load_path(PathBuf::from(path));
            }
        }
    }

    pub(crate) fn entries_tab(&mut self, ui: &mut egui::Ui) {
        if self.gxt2.is_some() {
            self.comparison_tab(ui);
        } else {
            egui::Panel::left("entry-list")
                .resizable(true)
                .default_size(330.0)
                .show(ui, |ui| self.entry_list(ui));

            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.entry_detail(ui));
            });
        }
    }

    /// Side-by-side comparison view: keys from both files aligned, text side-by-side.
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
            let selected = self.selected;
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
            self.selected = row;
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

        let row = self.selected.min(all_keys.len().saturating_sub(1));
        let selected_key = all_keys.get(row).copied();

        let entry1 = selected_key
            .and_then(|key| key_index1.get(key))
            .and_then(|&index| gxt1.entries.get(index));
        let entry2 = selected_key
            .and_then(|key| key_index2.get(key))
            .and_then(|&index| gxt2.entries.get(index));

        let key = selected_key.unwrap_or("");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.heading(key);
            ui.label(RichText::new(format!("row {} of {}", row + 1, all_keys.len())).weak());
        });

        let language1 = gxt1.language.label();
        let language2 = gxt2.language.label();

        ui.columns(2, |columns| {
            columns[0].label(RichText::new(format!("Primary — {language1}")).strong());
            if let Some(entry) = entry1 {
                comparison_entry_header(&mut columns[0], entry);
                comparison_text_view(&mut columns[0], entry);
            } else {
                columns[0].label(RichText::new("No entry in primary file.").weak());
            }

            columns[1].label(RichText::new(format!("Comparison — {language2}")).strong());
            if let Some(entry) = entry2 {
                comparison_entry_header(&mut columns[1], entry);
                comparison_text_view(&mut columns[1], entry);
            } else {
                columns[1].label(RichText::new("No entry in comparison file.").weak());
            }
        });
    }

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

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .first()
                .map(|file| file.path().to_path_buf())
        });
        if let Some(path) = dropped {
            self.request_load_path(path);
        }

        self.handle_shortcuts(&ctx);
        self.toolbar(ui);

        match self.tab {
            Tab::Entries => self.entries_tab(ui),
            Tab::Overview => {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.overview(ui));
                });
            }
            Tab::Comparison => {
                self.comparison_tab(ui);
            }
        }

        self.unlock_modal(&ctx);
        self.revert_modal(&ctx);
        self.pending_load_modal(&ctx);
    }
}

pub(crate) fn empty_state(ui: &mut egui::Ui) {
    ui.heading("No file loaded");
    ui.add_space(8.0);
    ui.label("Open a .gxt or .fxt file with the field above, or drag one onto this window.");
    ui.add_space(8.0);
    ui.monospace("cargo run --release -- \"/path/to/GTA2/data/e.gxt\"");
}

/// A full-width, left-aligned selectable row.
///
/// `Ui::add_sized` puts its child in a centred-and-justified layout, which makes
/// `SelectableLabel` centre each row's text and gives entries of different
/// lengths different indentation. Painting the row ourselves keeps every key
/// flush with the left edge and makes the whole row clickable.
pub(crate) fn entry_row(
    ui: &mut egui::Ui,
    selected: bool,
    job: egui::text::LayoutJob,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click(),
    );

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.highlighted() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.weak_bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }

        let padding = ui.spacing().button_padding;
        let galley = ui.painter().layout_job(job);
        let inner = rect.shrink2(padding);
        let text_pos = egui::pos2(inner.left(), inner.center().y - galley.size().y / 2.0);
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .galley(text_pos, galley, visuals.text_color());
    }

    response
}

pub(crate) fn entry_row_job(
    entry: &GxtEntry,
    text_colour: Color32,
    weak_colour: Color32,
    speaker_colour: Color32,
    modified: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;

    job.append(
        &entry.key,
        0.0,
        egui::TextFormat {
            font_id: FontId::monospace(13.0),
            color: text_colour,
            ..Default::default()
        },
    );

    if modified {
        job.append(
            " ●",
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(12.0),
                color: speaker_colour,
                ..Default::default()
            },
        );
    }

    if let Some(speaker) = entry.speaker {
        job.append(
            "  ",
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(12.0),
                color: weak_colour,
                ..Default::default()
            },
        );
        job.append(
            speaker.name().unwrap_or("speaker"),
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(12.0),
                color: speaker_colour,
                ..Default::default()
            },
        );
    }

    job.append(
        "\n",
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: weak_colour,
            ..Default::default()
        },
    );

    let preview = entry.preview(64);
    let preview = if preview.is_empty() {
        "(empty)"
    } else {
        preview.as_str()
    };
    job.append(
        preview,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.0),
            color: weak_colour,
            ..Default::default()
        },
    );

    job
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
pub(crate) fn comparison_row_job(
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

pub(crate) fn comparison_entry_header(ui: &mut egui::Ui, entry: &GxtEntry) {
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

pub(crate) fn text_job(
    text: &str,
    show_markers: bool,
    max_width: f32,
    text_colour: Color32,
    highlight_colour: Color32,
    credits: bool,
    markup: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width;

    if !markup {
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: FontId::proportional(17.0),
                color: text_colour,
                ..Default::default()
            },
        );
        return job;
    }

    if show_markers {
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: FontId::monospace(15.0),
                color: text_colour,
                ..Default::default()
            },
        );
        return job;
    }

    if credits {
        append_credits(&mut job, text, text_colour);
        return job;
    }

    for run in styled_runs(text) {
        let colour = if run.highlight {
            highlight_colour
        } else {
            text_colour
        };
        let mut format = egui::TextFormat {
            font_id: FontId::proportional(17.0),
            color: colour,
            ..Default::default()
        };
        if run.underline {
            format.underline = Stroke::new(1.0_f32, colour);
        }
        job.append(&run.text, 0.0, format);
    }

    job
}

pub(crate) fn is_credits_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("credits")
}

/// Append the credits screen's colour-coded runs.
///
/// Unlike mission text, the credits string uses `#` followed by a colour
/// letter (`W`, `B`, `C` or `G`) and `*` as a line break.
pub(crate) fn append_credits(job: &mut egui::text::LayoutJob, text: &str, text_colour: Color32) {
    let mut colour = text_colour;
    let mut run = String::new();
    let mut chars = text.chars();

    while let Some(ch) = chars.next() {
        match ch {
            '#' => {
                flush_credits_run(job, &mut run, colour);
                if let Some(code) = chars.next() {
                    colour = credit_colour(code).unwrap_or(text_colour);
                }
            }
            '*' => {
                flush_credits_run(job, &mut run, colour);
                job.append(
                    "\n",
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(15.0),
                        color: colour,
                        ..Default::default()
                    },
                );
            }
            _ => run.push(ch),
        }
    }

    flush_credits_run(job, &mut run, colour);
}

pub(crate) fn flush_credits_run(
    job: &mut egui::text::LayoutJob,
    run: &mut String,
    colour: Color32,
) {
    if run.is_empty() {
        return;
    }
    job.append(
        &std::mem::take(run),
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(15.0),
            color: colour,
            ..Default::default()
        },
    );
}

pub(crate) fn credit_colour(code: char) -> Option<Color32> {
    match code.to_ascii_uppercase() {
        'W' => Some(Color32::from_rgb(235, 235, 235)),
        'B' => Some(Color32::from_rgb(120, 190, 255)),
        'C' => Some(Color32::from_rgb(120, 225, 230)),
        'G' => Some(Color32::from_rgb(140, 220, 130)),
        _ => None,
    }
}
