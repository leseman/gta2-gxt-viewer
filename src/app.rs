//! Application state: loading, editing, filtering and saving.

use crate::export::{self, ExportFormat};
use crate::fxt;
use crate::gta1fxt;
use crate::gxt::{GxtFile, MAX_FILE_SIZE};
use crate::storage::{read_file_limited, remember_last_path, restore_last_path, write_atomic};
use eframe::egui;
use fxt::FxtInfo;
use gta1fxt::Gta1Info;
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Entries,
    Overview,
    Comparison,
}

/// Which container format the loaded file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Gxt,
    PsxFxt,
    Gta1Fxt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryFilter {
    All,
    Dialogue,
    Numeric,
    Named,
}

impl EntryFilter {
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Dialogue, Self::Numeric, Self::Named];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dialogue => "Dialogue",
            Self::Numeric => "Numeric keys",
            Self::Named => "Named keys",
        }
    }
}

pub(crate) struct App {
    pub(crate) path_field: String,
    pub(crate) loaded_path: Option<PathBuf>,
    pub(crate) file_size: usize,
    /// What kind of file `gxt` was parsed from.
    pub(crate) format: SourceKind,
    /// Extra metadata when the file is a GTA2 PS1 FXT file.
    pub(crate) fxt_info: Option<FxtInfo>,
    /// Extra metadata when the file is a GTA1/GTA London FXT file.
    pub(crate) gta1_info: Option<Gta1Info>,
    pub(crate) gxt: Option<GxtFile>,
    /// Second file for comparison mode (same format as the primary file).
    pub(crate) gxt2: Option<GxtFile>,
    pub(crate) gxt2_path: Option<PathBuf>,
    /// What kind of file `gxt2` was parsed from.
    pub(crate) gxt2_format: SourceKind,
    pub(crate) error: Option<String>,
    pub(crate) notice: Option<String>,
    pub(crate) tab: Tab,
    pub(crate) query: String,
    pub(crate) filter: EntryFilter,
    pub(crate) filtered: Vec<usize>,
    pub(crate) selected: usize,
    /// Selected row of the comparison list (a row of the key alignment, not
    /// an entry index into either file).
    pub(crate) comparison_selected: usize,
    pub(crate) show_markers: bool,
    pub(crate) locked: bool,
    pub(crate) original_gxt: Option<GxtFile>,
    pub(crate) dirty_entries: BTreeSet<usize>,
    pub(crate) show_unlock_warning: bool,
    pub(crate) unlock_error: Option<String>,
    pub(crate) show_revert_warning: bool,
    pub(crate) pending_load: Option<PathBuf>,
    pub(crate) scroll_to_selected: bool,
    pub(crate) focus_search: bool,
}

pub(crate) fn is_numeric_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit())
}

impl App {
    pub(crate) fn new(initial_path: Option<PathBuf>) -> Self {
        Self::new_inner(initial_path, true)
    }

    pub(crate) fn new_inner(initial_path: Option<PathBuf>, restore_last: bool) -> Self {
        let mut app = Self {
            path_field: String::new(),
            loaded_path: None,
            file_size: 0,
            format: SourceKind::Gxt,
            fxt_info: None,
            gta1_info: None,
            gxt: None,
            gxt2: None,
            gxt2_path: None,
            gxt2_format: SourceKind::Gxt,
            error: None,
            notice: None,
            tab: Tab::Entries,
            query: String::new(),
            filter: EntryFilter::All,
            filtered: Vec::new(),
            selected: 0,
            comparison_selected: 0,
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

    pub(crate) fn load_path(&mut self, path: PathBuf) {
        let display_path = path.display().to_string();
        self.path_field = display_path.clone();
        self.reset_editing_state();

        let data = match read_file_limited(&path, MAX_FILE_SIZE) {
            Ok(data) => data,
            Err(error) => {
                self.file_size = 0;
                self.format = SourceKind::Gxt;
                self.fxt_info = None;
                self.gta1_info = None;
                self.gxt = None;
                self.filtered.clear();
                self.loaded_path = Some(path);
                self.notice = None;
                self.error = Some(error);
                return;
            }
        };

        // GTA2 PS1 FXT files start with the TKEY chunk, PC GXT files with GBL.
        // Everything else is tried as the much simpler GTA1/GTA London format.
        let gta1_looks_valid = gta1fxt::looks_like(&data);
        let parsed = if data.starts_with(b"TKEY") {
            fxt::parse(&data).map(|(gxt, info)| (gxt, Some(info), None, SourceKind::PsxFxt))
        } else if data.starts_with(b"GBL") {
            GxtFile::parse(&data).map(|gxt| (gxt, None, None, SourceKind::Gxt))
        } else {
            gta1fxt::parse(&data).map(|(gxt, info)| (gxt, None, Some(info), SourceKind::Gta1Fxt))
        };

        self.file_size = data.len();
        match parsed {
            Ok((gxt, fxt_info, gta1_info, kind)) => {
                self.format = kind;
                self.fxt_info = fxt_info;
                self.gta1_info = gta1_info;
                self.notice = Some(match kind {
                    SourceKind::PsxFxt => format!(
                        "Loaded {} strings from the GTA2 PS1 FXT file. Editing is locked.",
                        gxt.entries.len()
                    ),
                    SourceKind::Gta1Fxt => format!(
                        "Loaded {} strings from the GTA1 FXT file. Editing is locked.",
                        gxt.entries.len()
                    ),
                    SourceKind::Gxt => format!(
                        "Loaded {} entries ({} dialogue). Editing is locked.",
                        gxt.entries.len(),
                        gxt.dialogue_count()
                    ),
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
                self.gta1_info = None;
                self.gxt = None;
                self.filtered.clear();
                self.loaded_path = Some(path);
                self.notice = None;
                let looks_like_gta1 =
                    gta1_looks_valid && !data.starts_with(b"TKEY") && !data.starts_with(b"GBL");
                self.error = Some(if looks_like_gta1 {
                    error
                } else {
                    "Unrecognized file: expected a GTA2 GXT file (GBL…), a GTA2 PS1 FXT \
                     file (TKEY…), or a GTA1/GTA London FXT file."
                        .to_string()
                });
            }
        }
    }

    pub(crate) fn reset_editing_state(&mut self) {
        self.locked = true;
        self.original_gxt = None;
        self.dirty_entries.clear();
        self.show_unlock_warning = false;
        self.unlock_error = None;
        self.show_revert_warning = false;
        self.pending_load = None;
        self.scroll_to_selected = false;
        self.focus_search = false;
        self.comparison_selected = 0;
    }

    pub(crate) fn request_load_path(&mut self, path: PathBuf) {
        if self.dirty_entries.is_empty() {
            self.load_path(path);
        } else {
            self.pending_load = Some(path);
        }
    }

    pub(crate) fn has_unsaved_changes(&self) -> bool {
        !self.dirty_entries.is_empty()
    }

    pub(crate) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn move_selection(&mut self, delta: isize) {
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

    pub(crate) fn select_filtered_position(&mut self, position: usize) {
        let Some(&index) = self.filtered.get(position) else {
            return;
        };
        if index != self.selected {
            self.selected = index;
            self.scroll_to_selected = true;
        }
    }

    pub(crate) fn set_entry_text(&mut self, index: usize, text: String) {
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

    pub(crate) fn save_changes(&mut self) {
        let Some(path) = self.loaded_path.clone() else {
            self.error = Some("Load a .gxt or .fxt file before saving.".to_string());
            return;
        };
        if self.locked {
            self.error = Some("Unlock editing before saving changes.".to_string());
            return;
        }
        if self.dirty_entries.is_empty() {
            self.notice = Some("There are no changes to save.".to_string());
            return;
        }

        let Some(gxt) = self.gxt.as_ref() else {
            self.error = Some("Load a .gxt or .fxt file before saving.".to_string());
            return;
        };

        let bytes = match self.format {
            SourceKind::Gxt => match gxt.to_bytes(&self.dirty_entries) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.error = Some(format!("Could not encode the edited text: {error}"));
                    self.notice = None;
                    return;
                }
            },
            SourceKind::PsxFxt => {
                let Some(info) = self.fxt_info.as_ref() else {
                    self.error =
                        Some("The PS1 FXT layout is missing; reload the file.".to_string());
                    self.notice = None;
                    return;
                };
                match fxt::encode(gxt, info) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        self.error = Some(format!("Could not encode the edited text: {error}"));
                        self.notice = None;
                        return;
                    }
                }
            }
            SourceKind::Gta1Fxt => {
                let Some(info) = self.gta1_info.as_ref() else {
                    self.error =
                        Some("The GTA1 FXT layout is missing; reload the file.".to_string());
                    self.notice = None;
                    return;
                };
                match gta1fxt::encode(gxt, info, &self.dirty_entries) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        self.error = Some(format!("Could not encode the edited text: {error}"));
                        self.notice = None;
                        return;
                    }
                }
            }
        };

        let reparsed = match self.format {
            SourceKind::Gxt => GxtFile::parse(&bytes).map(|gxt| (gxt, None, None)),
            SourceKind::PsxFxt => fxt::parse(&bytes).map(|(gxt, info)| (gxt, Some(info), None)),
            SourceKind::Gta1Fxt => {
                gta1fxt::parse(&bytes).map(|(gxt, info)| (gxt, None, Some(info)))
            }
        };
        let (reparsed, new_fxt_info, new_gta1_info) = match reparsed {
            Ok(reparsed) => reparsed,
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
                self.fxt_info = new_fxt_info;
                self.gta1_info = new_gta1_info;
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

    pub(crate) fn revert_changes(&mut self) {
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

    pub(crate) fn browse_for_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Open a GTA text file")
            .add_filter("GTA text files", &["gxt", "fxt", "GXT", "FXT"])
            .add_filter("All files", &["*"]);
        if let Some(parent) = self.loaded_path.as_ref().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }
        if let Some(path) = dialog.pick_file() {
            self.request_load_path(path);
        }
    }

    /// Open a file browser to load a comparison file
    pub(crate) fn browse_for_comparison(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Load comparison file")
            .add_filter("GTA text files", &["gxt", "fxt", "GXT", "FXT"])
            .add_filter("All files", &["*"]);
        if let Some(parent) = self.loaded_path.as_ref().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(parent);
        }
        if let Some(path) = dialog.pick_file() {
            self.load_comparison_file(path);
        }
    }

    pub(crate) fn export_file(&mut self, format: ExportFormat) {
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

    pub(crate) fn recompute_filter(&mut self) {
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

    pub(crate) fn ensure_selection(&mut self) {
        if self.filtered.is_empty() {
            return;
        }
        if !self.filtered.contains(&self.selected) {
            self.selected = self.filtered[0];
        }
    }

    /// Load a second file for comparison.
    ///
    /// Any format the viewer can open is accepted, but the comparison file
    /// must be the same format as the loaded file: GTA2 PC `.gxt` pairs with
    /// `.gxt`, GTA2 PS1 `.fxt` with `.fxt`, and GTA1/GTA London `.FXT` with
    /// `.FXT`. Keys from different games' formats do not correspond, so mixed
    /// pairs are rejected. The comparison itself is read-only.
    pub(crate) fn load_comparison_file(&mut self, path: PathBuf) {
        let Ok(data) = read_file_limited(&path, MAX_FILE_SIZE) else {
            self.error = Some(format!(
                "Could not read comparison file: {}",
                path.display()
            ));
            return;
        };

        if self.gxt.is_none() {
            self.error =
                Some("Load a .gxt or .fxt file before loading a comparison file.".to_string());
            return;
        }

        // Same format sniffing as load_path: PS1 FXT starts with TKEY,
        // PC GXT with GBL, everything else is tried as GTA1 FXT.
        let parsed = if data.starts_with(b"TKEY") {
            fxt::parse(&data).map(|(gxt, _info)| (gxt, SourceKind::PsxFxt))
        } else if data.starts_with(b"GBL") {
            GxtFile::parse(&data).map(|gxt| (gxt, SourceKind::Gxt))
        } else {
            gta1fxt::parse(&data).map(|(gxt, _info)| (gxt, SourceKind::Gta1Fxt))
        };

        let (gxt, format) = match parsed {
            Ok(parsed) => parsed,
            Err(_) => {
                self.error = Some(
                    "Could not parse the comparison file as GTA2 GXT, GTA2 PS1 FXT, \
                     or GTA1/GTA London FXT."
                        .to_string(),
                );
                return;
            }
        };

        if format != self.format {
            self.error = Some(format!(
                "The comparison file must be the same format as the loaded file: \
                 expected {}, found {}.",
                format_name(self.format),
                format_name(format),
            ));
            return;
        }

        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.gxt2 = Some(gxt);
        self.gxt2_format = format;
        self.gxt2_path = Some(path);
        self.tab = Tab::Comparison;
        self.notice = Some(format!(
            "Loaded {name} for comparison; the Compare tab shows both files side by side.",
        ));
    }

    /// Clear the comparison file.
    pub(crate) fn clear_comparison(&mut self) {
        self.gxt2 = None;
        self.gxt2_path = None;
        self.gxt2_format = SourceKind::Gxt;
        self.comparison_selected = 0;
        if self.tab == Tab::Comparison {
            self.tab = Tab::Entries;
        }
    }
}

/// Human-readable name for a file format, used in error messages.
fn format_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Gxt => "GTA2 GXT",
        SourceKind::PsxFxt => "GTA2 PS1 FXT",
        SourceKind::Gta1Fxt => "GTA1/GTA London FXT",
    }
}
