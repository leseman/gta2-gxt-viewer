//! A small, standalone viewer and optional editor for GTA2 GXT text files.
//!
//! The viewer loads a file chosen by the user, lists its keys and decoded
//! strings, and shows GTA2's colour and accelerator markers. Editing is locked
//! by default; saving only happens after the user unlocks editing and confirms
//! a backup. It never contains or downloads game data.

mod export;
mod fxt;
mod gxt;

use eframe::egui::{self, Color32, FontId, RichText, Stroke};
use export::ExportFormat;
use fxt::FxtInfo;
use gxt::{styled_runs, GxtEntry, GxtFile, MAX_FILE_SIZE};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const ROW_HEIGHT: f32 = 46.0;

fn main() -> eframe::Result {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("icon.png"))
        .expect("The built-in application icon should be a valid PNG");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 760.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "GTA2 GXT/FXT Viewer",
        options,
        Box::new(move |_cc| Ok(Box::new(App::new(initial_path)))),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Entries,
    Overview,
}

/// Which container format the loaded file came from.
///
/// The PS1 `.fxt` format is read-only: it stores its text as a compressed
/// phrase table that cannot be rebuilt from the decoded strings alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Gxt,
    Fxt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryFilter {
    All,
    Dialogue,
    Numeric,
    Named,
}

impl EntryFilter {
    const ALL: [Self; 4] = [Self::All, Self::Dialogue, Self::Numeric, Self::Named];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dialogue => "Dialogue",
            Self::Numeric => "Numeric keys",
            Self::Named => "Named keys",
        }
    }
}

struct App {
    path_field: String,
    loaded_path: Option<PathBuf>,
    file_size: usize,
    /// What kind of file `gxt` was parsed from.
    format: SourceKind,
    /// Extra metadata when the file is a PS1 FXT file.
    fxt_info: Option<FxtInfo>,
    gxt: Option<GxtFile>,
    error: Option<String>,
    notice: Option<String>,
    tab: Tab,
    query: String,
    filter: EntryFilter,
    filtered: Vec<usize>,
    selected: usize,
    show_markers: bool,
    locked: bool,
    original_gxt: Option<GxtFile>,
    dirty_entries: BTreeSet<usize>,
    show_unlock_warning: bool,
    unlock_error: Option<String>,
    show_revert_warning: bool,
    pending_load: Option<PathBuf>,
    scroll_to_selected: bool,
    focus_search: bool,
}

impl App {
    fn new(initial_path: Option<PathBuf>) -> Self {
        Self::new_inner(initial_path, true)
    }

    fn new_inner(initial_path: Option<PathBuf>, restore_last: bool) -> Self {
        let mut app = Self {
            path_field: String::new(),
            loaded_path: None,
            file_size: 0,
            format: SourceKind::Gxt,
            fxt_info: None,
            gxt: None,
            error: None,
            notice: None,
            tab: Tab::Entries,
            query: String::new(),
            filter: EntryFilter::All,
            filtered: Vec::new(),
            selected: 0,
            show_markers: false,
            locked: true,
            original_gxt: None,
            dirty_entries: BTreeSet::new(),
            show_unlock_warning: false,
            unlock_error: None,
            show_revert_warning: false,
            pending_load: None,
            scroll_to_selected: false,
            focus_search: false,
        };

        let restored = restore_last.then(restore_last_path).flatten();
        let default_path = PathBuf::from("data/e.gxt");
        let path = initial_path
            .or(restored)
            .or_else(|| default_path.exists().then_some(default_path));
        if let Some(path) = path {
            app.load_path(path);
        }
        app
    }

    fn load_path(&mut self, path: PathBuf) {
        let display_path = path.display().to_string();
        self.path_field = display_path.clone();
        self.reset_editing_state();

        let data = match read_file_limited(&path, MAX_FILE_SIZE) {
            Ok(data) => data,
            Err(error) => {
                self.file_size = 0;
                self.format = SourceKind::Gxt;
                self.fxt_info = None;
                self.gxt = None;
                self.filtered.clear();
                self.loaded_path = Some(path);
                self.notice = None;
                self.error = Some(error);
                return;
            }
        };

        // FXT files start with the TKEY chunk, PC GXT files with GBL.
        if !data.starts_with(b"TKEY") && !data.starts_with(b"GBL") {
            self.file_size = data.len();
            self.format = SourceKind::Gxt;
            self.fxt_info = None;
            self.gxt = None;
            self.filtered.clear();
            self.loaded_path = Some(path);
            self.notice = None;
            self.error = Some(
                "Unrecognized file: expected a GTA2 GXT file (GBL…) or a PS1 FXT file (TKEY…)."
                    .to_string(),
            );
            return;
        }

        self.file_size = data.len();
        let parsed = if data.starts_with(b"TKEY") {
            fxt::parse(&data).map(|(gxt, info)| (gxt, Some(info), SourceKind::Fxt))
        } else {
            GxtFile::parse(&data).map(|gxt| (gxt, None, SourceKind::Gxt))
        };
        match parsed {
            Ok((gxt, info, kind)) => {
                self.format = kind;
                self.fxt_info = info;
                self.notice = Some(if kind == SourceKind::Fxt {
                    format!(
                        "Loaded {} strings from the PS1 FXT file. FXT files are read-only.",
                        gxt.entries.len()
                    )
                } else {
                    format!(
                        "Loaded {} entries ({} dialogue). Editing is locked.",
                        gxt.entries.len(),
                        gxt.dialogue_count()
                    )
                });
                self.original_gxt = Some(gxt.clone());
                self.gxt = Some(gxt);
                self.error = None;
                self.selected = 0;
                self.recompute_filter();
                self.ensure_selection();
                remember_last_path(&path);
                self.loaded_path = Some(path);
            }
            Err(error) => {
                self.format = SourceKind::Gxt;
                self.fxt_info = None;
                self.gxt = None;
                self.filtered.clear();
                self.loaded_path = Some(path);
                self.notice = None;
                self.error = Some(error);
            }
        }
    }

    fn reset_editing_state(&mut self) {
        self.locked = true;
        self.original_gxt = None;
        self.dirty_entries.clear();
        self.show_unlock_warning = false;
        self.unlock_error = None;
        self.show_revert_warning = false;
        self.pending_load = None;
        self.scroll_to_selected = false;
        self.focus_search = false;
    }

    fn request_load_path(&mut self, path: PathBuf) {
        if self.dirty_entries.is_empty() {
            self.load_path(path);
        } else {
            self.pending_load = Some(path);
        }
    }

    fn has_unsaved_changes(&self) -> bool {
        !self.dirty_entries.is_empty()
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_unlock_warning || self.show_revert_warning || self.pending_load.is_some() {
            return;
        }

        let open = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::O,
            ))
        });
        if open {
            self.browse_for_file();
            return;
        }

        let save = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ))
        });
        if save {
            if !self.locked && self.has_unsaved_changes() {
                self.save_changes();
            }
            return;
        }

        let find = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::F,
            ))
        });
        if find {
            self.tab = Tab::Entries;
            self.focus_search = true;
            return;
        }

        if self.tab != Tab::Entries || ctx.egui_wants_keyboard_input() {
            return;
        }

        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
            self.move_selection(1);
        } else if ctx
            .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
        {
            self.move_selection(-1);
        } else if ctx
            .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::PageDown))
        {
            self.move_selection(10);
        } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::PageUp))
        {
            self.move_selection(-10);
        } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Home)) {
            self.select_filtered_position(0);
        } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::End)) {
            self.select_filtered_position(self.filtered.len().saturating_sub(1));
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let position = self
            .filtered
            .iter()
            .position(|&index| index == self.selected)
            .unwrap_or(0);
        let target = position as isize + delta;
        let last = self.filtered.len() as isize - 1;
        self.select_filtered_position(target.clamp(0, last) as usize);
    }

    fn select_filtered_position(&mut self, position: usize) {
        let Some(&index) = self.filtered.get(position) else {
            return;
        };
        if index != self.selected {
            self.selected = index;
            self.scroll_to_selected = true;
        }
    }

    fn set_entry_text(&mut self, index: usize, text: String) {
        let changed_from_original = self
            .original_gxt
            .as_ref()
            .and_then(|original| original.entries.get(index))
            .map(|original| original.text != text)
            .unwrap_or(true);

        if let Some(entry) = self.gxt.as_mut().and_then(|gxt| gxt.entries.get_mut(index)) {
            entry.text = text;
        }

        if changed_from_original {
            self.dirty_entries.insert(index);
        } else {
            self.dirty_entries.remove(&index);
        }
    }

    fn save_changes(&mut self) {
        let Some(path) = self.loaded_path.clone() else {
            self.error = Some("Load a .gxt file before saving.".to_string());
            return;
        };
        if self.format == SourceKind::Fxt {
            self.error = Some(
                "PS1 FXT files are read-only in this viewer; their compressed \
                 phrase table cannot be rebuilt from the decoded text."
                    .to_string(),
            );
            return;
        }
        if self.locked {
            self.error = Some("Unlock editing before saving changes.".to_string());
            return;
        }
        if self.dirty_entries.is_empty() {
            self.notice = Some("There are no changes to save.".to_string());
            return;
        }

        let Some(gxt) = self.gxt.as_ref() else {
            self.error = Some("Load a .gxt file before saving.".to_string());
            return;
        };

        let bytes = match gxt.to_bytes(&self.dirty_entries) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.error = Some(format!("Could not encode the edited text: {error}"));
                self.notice = None;
                return;
            }
        };

        let reparsed = match GxtFile::parse(&bytes) {
            Ok(gxt) => gxt,
            Err(error) => {
                self.error = Some(format!("Could not validate the edited file: {error}"));
                self.notice = None;
                return;
            }
        };

        match write_atomic(&path, &bytes) {
            Ok(()) => {
                let changed = self.dirty_entries.len();
                self.file_size = bytes.len();
                self.original_gxt = Some(reparsed.clone());
                self.gxt = Some(reparsed);
                self.dirty_entries.clear();
                self.error = None;
                self.notice = Some(format!(
                    "Saved {changed} changed {} to {}.",
                    if changed == 1 { "entry" } else { "entries" },
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string())
                ));
                self.recompute_filter();
                self.ensure_selection();
            }
            Err(error) => {
                self.error = Some(format!("Could not save {}: {error}", path.display()));
                self.notice = None;
            }
        }
    }

    fn revert_changes(&mut self) {
        let Some(original) = self.original_gxt.as_ref() else {
            return;
        };
        let Some(gxt) = self.gxt.as_mut() else {
            return;
        };

        for index in &self.dirty_entries {
            if let (Some(entry), Some(original_entry)) =
                (gxt.entries.get_mut(*index), original.entries.get(*index))
            {
                entry.text = original_entry.text.clone();
            }
        }

        let count = self.dirty_entries.len();
        self.dirty_entries.clear();
        self.notice = Some(format!(
            "Discarded {count} unsaved {}.",
            if count == 1 { "edit" } else { "edits" }
        ));
        self.error = None;
        self.recompute_filter();
        self.ensure_selection();
    }

    fn browse_for_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Open a GTA2 text file")
            .add_filter("GTA2 text files", &["gxt", "fxt"])
            .add_filter("All files", &["*"]);
        if let Some(parent) = self.loaded_path.as_ref().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }
        if let Some(path) = dialog.pick_file() {
            self.request_load_path(path);
        }
    }

    fn unlock_modal(&mut self, ctx: &egui::Context) {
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
                    "Editing writes directly to the loaded .gxt file. Mistakes can make \
                     the file unreadable or stop the game from loading it.",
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

    fn revert_modal(&mut self, ctx: &egui::Context) {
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
            ui.label("The .gxt file itself has not been written, so this cannot be undone.");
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

    fn pending_load_modal(&mut self, ctx: &egui::Context) {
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

    fn export_file(&mut self, format: ExportFormat) {
        let Some(gxt) = self.gxt.clone() else {
            self.error = Some("Load a .gxt or .fxt file before exporting.".to_string());
            return;
        };

        let file_stem = self
            .loaded_path
            .as_deref()
            .and_then(|path| path.file_stem())
            .and_then(|stem| stem.to_str())
            .unwrap_or("gxt-export");

        let default_name = format!("{file_stem}.{}", format.extension());

        let mut dialog = rfd::FileDialog::new()
            .set_title(match format {
                ExportFormat::Text => "Export as plain text",
                ExportFormat::Csv => "Export as CSV",
            })
            .add_filter(format.filter_name(), &[format.extension()])
            .set_file_name(default_name);
        if let Some(parent) = self.loaded_path.as_ref().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }

        if let Some(path) = dialog.save_file() {
            let content = export::export(&gxt, self.loaded_path.as_deref(), format);
            match std::fs::write(&path, content) {
                Ok(()) => {
                    self.notice = Some(format!(
                        "Exported {} entries to {}.",
                        gxt.entries.len(),
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    ));
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(format!("Could not write {}: {error}", path.display()));
                    self.notice = None;
                }
            }
        }
    }

    fn recompute_filter(&mut self) {
        let Some(gxt) = &self.gxt else {
            self.filtered.clear();
            return;
        };

        let query = self.query.trim().to_lowercase();
        self.filtered = gxt
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let matches_filter = match self.filter {
                    EntryFilter::All => true,
                    EntryFilter::Dialogue => entry.speaker.is_some(),
                    EntryFilter::Numeric => is_numeric_key(&entry.key),
                    EntryFilter::Named => !is_numeric_key(&entry.key),
                };
                if !matches_filter {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.key.to_lowercase().contains(&query)
                    || entry.plain_text().to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
    }

    fn ensure_selection(&mut self) {
        if self.filtered.is_empty() {
            return;
        }
        if !self.filtered.contains(&self.selected) {
            self.selected = self.filtered[0];
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let mut load_requested = false;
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
                        .desired_width((ui.available_width() - 180.0).max(220.0)),
                );
                let entered =
                    edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ui.button("Load").clicked() || entered {
                    load_requested = true;
                }
                if ui.button("Browse…").clicked() {
                    browse_requested = true;
                }
            });

            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Entries, "Entries");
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
                if self.format == SourceKind::Fxt {
                    ui.label(RichText::new("🔒 Read-only (PS1 FXT)").weak())
                        .on_hover_text(
                            "The PS1 FXT format stores its text as a compressed phrase \
                             table that this viewer cannot rebuild, so these files are \
                             read-only.",
                        );
                } else if self.locked {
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
                    let format_label = if self.format == SourceKind::Fxt {
                        "PS1 FXT".to_string()
                    } else {
                        self.gxt
                            .as_ref()
                            .map(|gxt| format!("GBL{} v{}", gxt.language.code(), gxt.version))
                            .unwrap_or_else(|| "not parsed".to_string())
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

    fn entries_tab(&mut self, ui: &mut egui::Ui) {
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

    fn entry_list(&mut self, ui: &mut egui::Ui) {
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

    fn entry_detail(&mut self, ui: &mut egui::Ui) {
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
            let offset_label = if self.format == SourceKind::Fxt {
                "Text offset"
            } else {
                "TDAT offset"
            };
            ui.label(format!("{offset_label} 0x{:X}", entry.offset));
            ui.separator();
            ui.label(format!("{} code units", entry.raw_units.len()));
            ui.separator();
            ui.label(format!("{} bytes", entry.byte_len()));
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
            ui.checkbox(&mut self.show_markers, "Show formatting markers");
            let hint = if is_credits_key(&entry.key) {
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
                );
                ui.add(egui::Label::new(job).selectable(true).wrap());
            }
        });

        ui.add_space(8.0);
        if self.format == SourceKind::Fxt {
            ui.label(
                RichText::new(
                    "🔒 This PS1 FXT file is read-only: its compressed phrase table \
                     cannot be rebuilt from the decoded text.",
                )
                .weak(),
            );
        } else if self.locked {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("🔒 Editing is locked.").weak());
                if ui.button("Unlock editing…").clicked() {
                    self.show_unlock_warning = true;
                    self.unlock_error = None;
                }
            });
        } else {
            ui.label(RichText::new("Edit text").strong());
            let response = ui.add(
                egui::TextEdit::multiline(&mut entry.text)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .hint_text("GTA2 text; # and & markers are kept as typed"),
            );
            if response.changed() {
                self.set_entry_text(self.selected, entry.text.clone());
            }
            if response.lost_focus() {
                self.recompute_filter();
                self.ensure_selection();
            }

            match gxt::encode_text(&entry.text) {
                Ok(_) => {
                    ui.label(
                        RichText::new(
                            "Formatting markers are stored literally. Newlines are allowed.",
                        )
                        .small()
                        .weak(),
                    );
                }
                Err(error) => {
                    ui.colored_label(Color32::from_rgb(235, 110, 110), error);
                }
            }
        }

        ui.add_space(8.0);
        egui::CollapsingHeader::new("Raw code units")
            .default_open(false)
            .show(ui, |ui| {
                if entry.raw_units.is_empty() {
                    ui.label(RichText::new("(no code units)").italics().weak());
                } else {
                    ui.add(
                        egui::Label::new(RichText::new(entry.hex_units()).monospace().size(12.0))
                            .selectable(true)
                            .wrap(),
                    );
                }
            });
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        let Some(gxt) = &self.gxt else {
            empty_state(ui);
            return;
        };

        let is_fxt = self.format == SourceKind::Fxt;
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

                    if is_fxt {
                        ui.label("Format");
                        ui.monospace("PS1 FXT (read-only)");
                        ui.end_row();
                    } else {
                        ui.label("Language");
                        ui.monospace(&language);
                        ui.end_row();

                        ui.label("Version");
                        ui.monospace(gxt.version.to_string());
                        ui.end_row();
                    }

                    ui.label("File size");
                    ui.monospace(&file_size);
                    ui.end_row();

                    ui.label("Entries");
                    ui.monospace(gxt.entries.len().to_string());
                    ui.end_row();

                    ui.label("Dialogue lines");
                    ui.monospace(gxt.dialogue_count().to_string());
                    ui.end_row();

                    if is_fxt {
                        let info = self
                            .fxt_info
                            .as_ref()
                            .expect("FXT info present for FXT files");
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
                    } else {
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
                });

            columns[1].heading("Speakers");
            columns[1].add_space(4.0);
            if speakers.is_empty() {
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
        if is_fxt {
            ui.label(
                "This is a PS1 FXT file: the text is stored as a compressed phrase \
                 table. Each string is a list of phrases joined by single spaces, \
                 and the phrases are stored alphabetically in the PHRZ chunk. TKEY \
                 holds byte offsets into the decompressed text, one per string, in \
                 key order; the key names themselves live in the game code and are \
                 not stored in the file, so entries are numbered by position here. \
                 A leading lowercase letter (k, l, m, n, r, s, y, z) names the \
                 faction speaking the line. FXT files are read-only in this viewer.",
            );
        } else {
            ui.label(
                "Keys are stored alphabetically. TDAT offsets are relative to the first \
                 byte after the TDAT header. Text uses GTA2's own character table, so \
                 accented EFIGS characters and gang speaker codes are decoded explicitly.",
            );
        }
        ui.add_space(4.0);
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
        ui.add_space(4.0);
        ui.label(
            "Editing is locked by default. Unlocking asks for a backup, and the .gxt \
             file is only written when you press Save.",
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
        }

        self.unlock_modal(&ctx);
        self.revert_modal(&ctx);
        self.pending_load_modal(&ctx);
    }
}

const SPEAKER_COLOUR: Color32 = Color32::from_rgb(245, 190, 95);

fn empty_state(ui: &mut egui::Ui) {
    ui.heading("No file loaded");
    ui.add_space(8.0);
    ui.label("Open a .gxt or .fxt file with the field above, or drag one onto this window.");
    ui.add_space(8.0);
    ui.monospace("cargo run --release -- \"/path/to/GTA2/data/e.gxt\"");
}

fn is_numeric_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit())
}

/// A full-width, left-aligned selectable row.
///
/// `Ui::add_sized` puts its child in a centred-and-justified layout, which makes
/// `SelectableLabel` centre each row's text and gives entries of different
/// lengths different indentation. Painting the row ourselves keeps every key
/// flush with the left edge and makes the whole row clickable.
fn entry_row(ui: &mut egui::Ui, selected: bool, job: egui::text::LayoutJob) -> egui::Response {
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

fn entry_row_job(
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

fn text_job(
    text: &str,
    show_markers: bool,
    max_width: f32,
    text_colour: Color32,
    highlight_colour: Color32,
    credits: bool,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = max_width;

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

fn is_credits_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("credits")
}

/// Append the credits screen's colour-coded runs.
///
/// Unlike mission text, the credits string uses `#` followed by a colour
/// letter (`W`, `B`, `C` or `G`) and `*` as a line break.
fn append_credits(job: &mut egui::text::LayoutJob, text: &str, text_colour: Color32) {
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

fn flush_credits_run(job: &mut egui::text::LayoutJob, run: &mut String, colour: Color32) {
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

fn credit_colour(code: char) -> Option<Color32> {
    match code.to_ascii_uppercase() {
        'W' => Some(Color32::from_rgb(235, 235, 235)),
        'B' => Some(Color32::from_rgb(120, 190, 255)),
        'C' => Some(Color32::from_rgb(120, 225, 230)),
        'G' => Some(Color32::from_rgb(140, 220, 130)),
        _ => None,
    }
}

fn format_bytes(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else {
        format!("{} B", bytes as usize)
    }
}

fn config_file() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GXT_VIEWER_CONFIG") {
        return Some(PathBuf::from(path));
    }

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));

    base.map(|base| base.join("gxt-viewer").join("last-file"))
}

fn restore_last_path() -> Option<PathBuf> {
    let saved = std::fs::read_to_string(config_file()?).ok()?;
    let path = PathBuf::from(saved.trim());
    path.is_file().then_some(path)
}

fn remember_last_path(path: &Path) {
    let Some(config) = config_file() else {
        return;
    };
    if let Some(parent) = config.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(config, path.to_string_lossy().as_bytes());
}

fn read_file_limited(path: &Path, max_size: usize) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?;
    if metadata.len() > max_size as u64 {
        return Err(format!(
            "{} is too large for the viewer ({} bytes; limit is {} bytes).",
            path.display(),
            metadata.len(),
            max_size
        ));
    }

    let mut data = Vec::new();
    file.take((max_size as u64).saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;

    if data.len() > max_size {
        return Err(format!(
            "{} grew past the viewer limit of {} bytes while being read.",
            path.display(),
            max_size
        ));
    }

    Ok(data)
}

fn backup_dir() -> PathBuf {
    if let Some(directory) = std::env::var_os("GXT_VIEWER_BACKUP_DIR") {
        return PathBuf::from(directory);
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("backups")
}

fn backup_file(source: &Path) -> Result<PathBuf, String> {
    backup_file_to(source, &backup_dir())
}

fn backup_file_to(source: &Path, directory: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create {}: {error}", directory.display()))?;

    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "gxt".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);

    let mut destination = directory.join(format!("{file_name}.{stamp}.bak"));
    let mut counter = 2;
    while destination.exists() {
        destination = directory.join(format!("{file_name}.{stamp}-{counter}.bak"));
        counter += 1;
    }

    std::fs::copy(source, &destination).map_err(|error| {
        format!(
            "Could not back up {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;

    Ok(destination)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "gxt".to_string());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    for attempt in 0..100 {
        let temporary = parent.join(format!(".{file_name}.tmp-{pid}-{stamp}-{attempt}"));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        };

        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        drop(file);

        if let Ok(metadata) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&temporary, metadata.permissions());
        }

        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }

        return Ok(());
    }

    Err(format!(
        "Could not create a unique temporary file next to {}.",
        path.display()
    ))
}

#[cfg(test)]
mod ui_tests {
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

    fn synthetic_gxt() -> Vec<u8> {
        build_gxt(
            b'E',
            &[
                ("1001", &[0x2179, 0x0048, 0x0065, 0x006C, 0x006C, 0x006F]),
                ("credits", &[0x0041, 0x0020, 0x0023, 0x0042, 0x0023, 0x0021]),
                ("menu", &[0x0026, 0x004A, 0x006F, 0x0069, 0x006E]),
                ("empty", &[]),
            ],
        )
    }

    /// Run one egui pass and discard the texture uploads.
    ///
    /// egui 0.38 panics if a `FullOutput` with unapplied texture deltas is
    /// dropped, but these headless tests only inspect the generated shapes.
    fn render(
        ctx: &egui::Context,
        raw: egui::RawInput,
        run: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut output = ctx.run_ui(raw, run);
        output.textures_delta.clear();
        output
    }

    #[test]
    fn embeds_a_valid_app_icon() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("icon.png")).unwrap();
        assert!(icon.width > 0 && icon.height > 0);
        assert_eq!(
            icon.rgba.len(),
            icon.width as usize * icon.height as usize * 4
        );
    }

    #[test]
    fn remembers_and_restores_the_last_file() {
        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-test-{}", std::process::id()));
        let config = directory.join("last-file");
        let gxt_path = directory.join("example.gxt");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(&gxt_path, synthetic_gxt()).unwrap();
        std::env::set_var("GXT_VIEWER_CONFIG", &config);

        remember_last_path(&gxt_path);
        assert_eq!(restore_last_path(), Some(gxt_path.clone()));

        let app = App::new_inner(None, true);
        assert_eq!(app.loaded_path, Some(gxt_path));
        assert!(app.gxt.is_some());
        assert_eq!(app.filtered.len(), 4);

        std::env::remove_var("GXT_VIEWER_CONFIG");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn filters_entries_by_kind_and_query() {
        let data = synthetic_gxt();
        let gxt = GxtFile::parse(&data).unwrap();
        let mut app = App::new_inner(None, false);
        app.file_size = data.len();
        app.gxt = Some(gxt);
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 4);

        app.filter = EntryFilter::Dialogue;
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 1);
        assert_eq!(app.selected, 0);
        app.ensure_selection();
        assert_eq!(app.selected, 0);

        app.filter = EntryFilter::Numeric;
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 1);

        app.filter = EntryFilter::Named;
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 3);

        app.filter = EntryFilter::All;
        app.query = "hello".to_string();
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 1);
        app.ensure_selection();
        assert_eq!(app.selected, 0);

        app.query = "join".to_string();
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 1);
        assert_eq!(app.filtered[0], 2);
    }

    #[test]
    fn every_tab_renders_without_panicking() {
        let data = synthetic_gxt();
        let gxt = GxtFile::parse(&data).unwrap();

        let mut app = App::new_inner(None, false);
        app.file_size = data.len();
        app.gxt = Some(gxt);
        app.recompute_filter();
        app.ensure_selection();

        let ctx = egui::Context::default();
        for tab in [Tab::Entries, Tab::Overview] {
            app.tab = tab;
            let _ = render(&ctx, egui::RawInput::default(), |ui| match tab {
                Tab::Entries => app.entries_tab(ui),
                Tab::Overview => {
                    egui::CentralPanel::default().show(ui, |ui| app.overview(ui));
                }
            });
        }

        app.locked = false;
        app.tab = Tab::Entries;
        let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
    }

    #[test]
    fn renders_many_entries_and_credits_without_panicking() {
        let mut keys: Vec<String> = (0..3000).map(|index| format!("{index:04}")).collect();
        keys.push("credits".to_string());
        let texts: Vec<Vec<u16>> = keys
            .iter()
            .map(|key| {
                if key == "credits" {
                    "#WA*#BROCKSTAR*#CPRODUCTION*".encode_utf16().collect()
                } else {
                    "Sample text".encode_utf16().collect()
                }
            })
            .collect();
        let pairs: Vec<(&str, &[u16])> = keys
            .iter()
            .zip(texts.iter())
            .map(|(key, text)| (key.as_str(), text.as_slice()))
            .collect();
        let data = build_gxt(b'E', &pairs);
        let gxt = GxtFile::parse(&data).unwrap();
        assert_eq!(gxt.entries.len(), 3001);

        let mut app = App::new_inner(None, false);
        app.file_size = data.len();
        app.gxt = Some(gxt);
        app.recompute_filter();
        app.selected = 3000;
        assert_eq!(app.filtered.len(), 3001);

        let ctx = egui::Context::default();
        app.tab = Tab::Entries;
        let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
        assert_eq!(app.selected, 3000);
    }

    #[test]
    fn editing_marks_changes_and_revert_restores_the_original() {
        let data = synthetic_gxt();
        let gxt = GxtFile::parse(&data).unwrap();
        let original = gxt.clone();

        let mut app = App::new_inner(None, false);
        app.gxt = Some(gxt);
        app.original_gxt = Some(original);
        app.recompute_filter();

        app.set_entry_text(0, "Changed dialogue".to_string());
        assert!(app.has_unsaved_changes());
        assert_eq!(
            app.gxt.as_ref().unwrap().entries[0].text,
            "Changed dialogue"
        );

        app.revert_changes();
        assert!(!app.has_unsaved_changes());
        assert_eq!(app.gxt.as_ref().unwrap().entries[0].text, "Hello");
    }

    #[test]
    fn saving_writes_the_edited_file_to_disk() {
        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-save-test-{}", std::process::id()));
        let path = directory.join("example.gxt");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(&path, synthetic_gxt()).unwrap();

        let gxt = GxtFile::parse(&synthetic_gxt()).unwrap();
        let mut app = App::new_inner(None, false);
        app.loaded_path = Some(path.clone());
        app.file_size = synthetic_gxt().len();
        app.gxt = Some(gxt.clone());
        app.original_gxt = Some(gxt);
        app.locked = false;
        app.recompute_filter();

        app.set_entry_text(0, "Edited dialogue with a new length".to_string());
        app.save_changes();
        assert!(!app.has_unsaved_changes());
        assert!(app.error.is_none(), "{:?}", app.error);

        let saved = std::fs::read(&path).unwrap();
        let reparsed = GxtFile::parse(&saved).unwrap();
        assert_eq!(
            reparsed.entries[0].text,
            "Edited dialogue with a new length"
        );
        assert_eq!(
            reparsed.entries[0].speaker,
            Some(gxt::GxtSpeaker::new(0x2179))
        );
        assert_eq!(reparsed.entries[2].text, "&Join");

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn fxt_files_open_read_only_and_render() {
        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-fxt-test-{}", std::process::id()));
        let path = directory.join("example.fxt");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            &path,
            fxt::build_fxt(&[
                "zWhat happened, Gecko?",
                "Use the #Flamethrower# to kill #30 people#!",
            ]),
        )
        .unwrap();

        let mut app = App::new_inner(None, false);
        app.load_path(path.clone());
        assert!(app.error.is_none(), "{:?}", app.error);
        assert_eq!(app.format, SourceKind::Fxt);
        assert!(app.fxt_info.is_some());
        assert!(app.locked);
        let gxt = app.gxt.as_ref().expect("FXT file should be loaded");
        assert_eq!(gxt.entries.len(), 2);
        assert_eq!(gxt.entries[0].text, "What happened, Gecko?");
        assert_eq!(gxt.entries[0].speaker, Some(gxt::GxtSpeaker::new(0x217A)));
        assert_eq!(gxt.entries[1].key, "0001");

        // Saving must refuse, and unlocking must never be offered.
        app.save_changes();
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("read-only")),
            "{:?}",
            app.error
        );
        assert!(app.locked);

        // Both tabs render without panicking.
        let ctx = egui::Context::default();
        app.tab = Tab::Entries;
        let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
        app.tab = Tab::Overview;
        let _ = render(&ctx, egui::RawInput::default(), |ui| app.overview(ui));

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn fxt_entries_are_searchable_and_exportable() {
        let data = fxt::build_fxt(&[
            "kYour clumsiness has cut the job short.",
            "RACE OVER!",
            "TIME OUT!",
        ]);
        let (gxt, _info) = fxt::parse(&data).unwrap();

        let mut app = App::new_inner(None, false);
        app.loaded_path = Some(PathBuf::from("example.fxt"));
        app.gxt = Some(gxt);
        app.recompute_filter();
        assert_eq!(app.filtered.len(), 3);

        app.query = "race".to_string();
        app.recompute_filter();
        assert_eq!(app.filtered, vec![1]);

        let csv = export::export(
            app.gxt.as_ref().unwrap(),
            app.loaded_path.as_deref(),
            ExportFormat::Csv,
        );
        assert!(csv.contains("0000,"), "{csv:?}");
        assert!(csv.contains("Your clumsiness"), "{csv:?}");
    }

    #[test]
    fn read_file_limited_enforces_the_size_limit() {
        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-read-limit-test-{}", std::process::id()));
        let path = directory.join("example.gxt");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(&path, b"12345678").unwrap();

        assert_eq!(read_file_limited(&path, 8).unwrap(), b"12345678");
        let error = read_file_limited(&path, 7).unwrap_err();
        assert!(error.contains("too large"), "{error}");

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_save_does_not_follow_a_symlink_at_the_old_temporary_path() {
        use std::os::unix::fs::symlink;

        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-atomic-test-{}", std::process::id()));
        let path = directory.join("example.gxt");
        let victim = directory.join("victim.txt");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(&victim, b"untouched").unwrap();

        let old_temporary = directory.join(format!(".example.gxt.tmp-{}", std::process::id()));
        symlink(&victim, &old_temporary).unwrap();

        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn backups_are_copied_to_the_backup_folder() {
        let directory =
            std::env::temp_dir().join(format!("gxt-viewer-backup-test-{}", std::process::id()));
        let source = directory.join("e.gxt");
        let backup_directory = directory.join("backups");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(&source, synthetic_gxt()).unwrap();

        let backup = backup_file_to(&source, &backup_directory).unwrap();
        assert_eq!(backup.parent(), Some(backup_directory.as_path()));
        assert_eq!(std::fs::read(&backup).unwrap(), synthetic_gxt());

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn entry_rows_are_left_aligned_regardless_of_key_length() {
        let keys = ["A", "LONGKEY"];
        let texts: Vec<Vec<u16>> = keys
            .iter()
            .map(|_| "Text".encode_utf16().collect())
            .collect();
        let pairs: Vec<(&str, &[u16])> = keys
            .iter()
            .zip(texts.iter())
            .map(|(key, text)| (*key, text.as_slice()))
            .collect();
        let data = build_gxt(b'E', &pairs);
        let gxt = GxtFile::parse(&data).unwrap();

        let mut app = App::new_inner(None, false);
        app.file_size = data.len();
        app.gxt = Some(gxt);
        app.recompute_filter();

        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let output = render(&ctx, raw, |ui| app.entries_tab(ui));

        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            collect_text_positions(&clipped.shape, &mut shapes);
        }

        let row_x = |key: &str| {
            shapes
                .iter()
                .find(|(text, _)| text.starts_with(&format!("{key}\n")))
                .map(|(_, position)| position.x)
        };

        let short = row_x("A").expect("short row was painted");
        let long = row_x("LONGKEY").expect("long row was painted");
        assert_eq!(short, long, "every row must start at the same x position");
    }

    fn collect_text_positions(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => out.push((text.galley.text().to_string(), text.pos)),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text_positions(shape, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn overview_places_file_overview_and_speakers_in_columns() {
        let data = synthetic_gxt();
        let gxt = GxtFile::parse(&data).unwrap();
        let mut app = App::new_inner(None, false);
        app.file_size = data.len();
        app.gxt = Some(gxt);
        app.recompute_filter();

        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let output = render(&ctx, raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| app.overview(ui));
        });

        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            collect_text_positions(&clipped.shape, &mut shapes);
        }
        let position = |label: &str| {
            shapes
                .iter()
                .find(|(text, _)| text == label)
                .map(|(_, position)| *position)
                .unwrap_or_else(|| panic!("{label} heading was not painted"))
        };

        let overview = position("File overview");
        let speakers = position("Speakers");
        assert_eq!(
            overview.y, speakers.y,
            "both sections should start at the same height"
        );
        assert!(
            speakers.x > overview.x,
            "Speakers should be in the right-hand column"
        );
    }

    #[test]
    fn keyboard_arrows_move_the_selection_through_the_filtered_list() {
        let data = synthetic_gxt();
        let gxt = GxtFile::parse(&data).unwrap();
        let mut app = App::new_inner(None, false);
        app.gxt = Some(gxt);
        app.recompute_filter();
        app.selected = app.filtered[0];

        let ctx = egui::Context::default();
        let press = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };

        let _ = render(&ctx, press(egui::Key::ArrowDown), |ui| {
            app.handle_shortcuts(ui.ctx())
        });
        assert_eq!(app.selected, app.filtered[1]);
        let _ = render(&ctx, press(egui::Key::ArrowDown), |ui| {
            app.handle_shortcuts(ui.ctx())
        });
        assert_eq!(app.selected, app.filtered[2]);
        let _ = render(&ctx, press(egui::Key::ArrowUp), |ui| {
            app.handle_shortcuts(ui.ctx())
        });
        assert_eq!(app.selected, app.filtered[1]);
        let _ = render(&ctx, press(egui::Key::End), |ui| {
            app.handle_shortcuts(ui.ctx())
        });
        assert_eq!(app.selected, *app.filtered.last().unwrap());
        let _ = render(&ctx, press(egui::Key::Home), |ui| {
            app.handle_shortcuts(ui.ctx())
        });
        assert_eq!(app.selected, app.filtered[0]);
    }

    #[test]
    fn toolbar_offers_export_when_a_file_is_loaded() {
        let mut app = App::new_inner(None, false);
        app.gxt = Some(GxtFile::parse(&synthetic_gxt()).unwrap());

        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let _ = render(&ctx, raw, |ui| app.toolbar(ui));
        let output = render(&ctx, egui::RawInput::default(), |ui| app.toolbar(ui));

        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            collect_text_positions(&clipped.shape, &mut shapes);
        }
        assert!(
            shapes.iter().any(|(text, _)| text.contains("Export")),
            "the toolbar should show an export control for a loaded file"
        );
    }

    #[test]
    fn credits_use_colour_codes() {
        assert_eq!(credit_colour('W'), Some(Color32::from_rgb(235, 235, 235)));
        assert_eq!(credit_colour('B'), Some(Color32::from_rgb(120, 190, 255)));
        assert_eq!(credit_colour('?'), None);

        let mut job = egui::text::LayoutJob::default();
        append_credits(&mut job, "#WA*#BGTA2*", Color32::WHITE);
        assert_eq!(job.text, "A\nGTA2\n");
        assert!(job
            .sections
            .iter()
            .any(|section| section.format.color == Color32::from_rgb(120, 190, 255)));
    }

    #[test]
    fn formats_file_sizes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
    }
}
