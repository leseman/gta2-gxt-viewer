//! The top toolbar: file path field, tab switcher, export menu, edit lock
//! controls and file status.

use crate::app::{App, SourceKind, Tab};
use crate::export::ExportFormat;
use crate::storage::format_bytes;
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;

impl App {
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
                let compare = ui
                    .add_enabled(
                        self.format == SourceKind::Gxt && self.gxt.is_some(),
                        egui::Button::new("Compare…"),
                    )
                    .on_disabled_hover_text("Load a GTA2 .gxt file first.");
                if compare.clicked() {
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
}
