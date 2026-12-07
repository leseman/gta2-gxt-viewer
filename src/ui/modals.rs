//! Confirmation modals: unlocking editing, discarding unsaved changes and
//! opening another file while edits are pending.

use crate::app::App;
use crate::storage::{backup_dir, backup_file};
use eframe::egui::{self, Color32, RichText};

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
}
