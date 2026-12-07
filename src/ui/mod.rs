//! egui rendering: the toolbar, modals, entry list, comparison view, overview
//! and the shared widgets they are built from.

mod comparison;
mod entries;
mod modals;
mod overview;
mod toolbar;
pub(crate) mod widgets;

use crate::app::{App, Tab};
use eframe::egui;

impl App {
    /// The Entries tab: the primary file's entry list and detail pane.
    ///
    /// Shown whether or not a comparison file is loaded, so the primary file
    /// stays editable while comparing. The comparison itself lives on the
    /// separate Compare tab and is always read-only.
    pub(crate) fn entries_tab(&mut self, ui: &mut egui::Ui) {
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
