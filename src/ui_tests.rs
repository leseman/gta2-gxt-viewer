//! Headless egui tests for the viewer's state, rendering and file handling.

use crate::app::{App, EntryFilter, SourceKind, Tab};
use crate::export::{self, ExportFormat};
use crate::fxt;
use crate::gta1fxt;
use crate::gxt::{self, GxtFile};
use crate::storage::{
    backup_file_to, format_bytes, read_file_limited, remember_last_path, restore_last_path,
    write_atomic,
};
use crate::ui::widgets::{append_credits, credit_colour};
use eframe::egui::{self, Color32};
use std::path::PathBuf;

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
    let directory = std::env::temp_dir().join(format!("gxt-viewer-test-{}", std::process::id()));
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
    for tab in [Tab::Entries, Tab::Overview, Tab::Comparison] {
        app.tab = tab;
        let _ = render(&ctx, egui::RawInput::default(), |ui| match tab {
            Tab::Entries => app.entries_tab(ui),
            Tab::Overview => {
                egui::CentralPanel::default().show(ui, |ui| app.overview(ui));
            }
            Tab::Comparison => {
                app.comparison_tab(ui);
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
fn fxt_files_open_and_can_be_edited_and_saved() {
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
    assert_eq!(app.format, SourceKind::PsxFxt);
    assert!(app.fxt_info.is_some());
    assert!(app.locked);
    let gxt = app.gxt.as_ref().expect("FXT file should be loaded");
    assert_eq!(gxt.entries.len(), 2);
    assert_eq!(gxt.entries[0].text, "What happened, Gecko?");
    assert_eq!(gxt.entries[0].speaker, Some(gxt::GxtSpeaker::new(0x217A)));
    assert_eq!(gxt.entries[1].key, "0001");

    // Saving is refused while editing is locked.
    app.save_changes();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Unlock")),
        "{:?}",
        app.error
    );

    // Unlock, edit a line and save it back as a valid FXT file.
    app.locked = false;
    app.set_entry_text(0, "What happened, Gecko? (edited)".to_string());
    assert!(app.has_unsaved_changes());
    app.save_changes();
    assert!(app.error.is_none(), "{:?}", app.error);
    assert!(!app.has_unsaved_changes());

    let saved = std::fs::read(&path).unwrap();
    let (reparsed, _info) = fxt::parse(&saved).unwrap();
    assert_eq!(reparsed.entries[0].text, "What happened, Gecko? (edited)");
    assert_eq!(
        reparsed.entries[0].speaker,
        Some(gxt::GxtSpeaker::new(0x217A))
    );
    assert_eq!(
        reparsed.entries[1].text,
        "Use the #Flamethrower# to kill #30 people#!"
    );

    // Both tabs render without panicking.
    let ctx = egui::Context::default();
    app.tab = Tab::Entries;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
    app.tab = Tab::Overview;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.overview(ui));

    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn gta1_fxt_files_open_and_can_be_edited_and_saved() {
    let directory =
        std::env::temp_dir().join(format!("gxt-viewer-gta1-test-{}", std::process::id()));
    let path = directory.join("AMERICAN.FXT");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        &path,
        gta1fxt::build_fxt(&[
            ("1001", "Original text\nSecond line."),
            ("MENU", "&Options"),
        ]),
    )
    .unwrap();

    let mut app = App::new_inner(None, false);
    app.load_path(path.clone());
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.format, SourceKind::Gta1Fxt);
    assert!(app.gta1_info.is_some());
    assert!(app.fxt_info.is_none());
    assert!(app.locked);

    let gxt = app.gxt.as_ref().expect("GTA1 FXT file should be loaded");
    assert_eq!(gxt.entries.len(), 2);
    assert_eq!(gxt.entries[0].key, "1001");
    assert_eq!(gxt.entries[0].text, "Original text\nSecond line.");
    assert_eq!(gxt.entries[0].code_unit_bytes, 1);
    assert!(!gxt.entries[0].markup);
    assert_eq!(gxt.entries[1].key, "MENU");

    // Saving is refused while editing is locked.
    app.save_changes();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Unlock")),
        "{:?}",
        app.error
    );

    // The editor rejects text the format cannot store.
    app.locked = false;
    app.set_entry_text(0, "bad [ record".to_string());
    app.save_changes();
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("starts a record name")),
        "{:?}",
        app.error
    );

    // A valid edit is written and decodes back unchanged.
    app.set_entry_text(0, "Edited café text\nwith a new length".to_string());
    app.save_changes();
    assert!(app.error.is_none(), "{:?}", app.error);
    assert!(!app.has_unsaved_changes());

    let saved = std::fs::read(&path).unwrap();
    let (reparsed, _info) = gta1fxt::parse(&saved).unwrap();
    assert_eq!(reparsed.entries[0].key, "1001");
    assert_eq!(
        reparsed.entries[0].text,
        "Edited café text\nwith a new length"
    );
    assert_eq!(reparsed.entries[1].text, "&Options");

    // Both tabs render without panicking.
    let ctx = egui::Context::default();
    app.tab = Tab::Entries;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
    app.tab = Tab::Overview;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.overview(ui));

    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn unrecognized_files_report_the_supported_formats() {
    let directory =
        std::env::temp_dir().join(format!("gxt-viewer-unknown-test-{}", std::process::id()));
    let path = directory.join("unknown.bin");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(&path, b"this is not a game text file").unwrap();

    let mut app = App::new_inner(None, false);
    app.load_path(path);
    assert!(app.gxt.is_none());
    let error = app.error.as_deref().expect("unknown file should error");
    assert!(error.contains("GTA1"), "{error}");
    assert!(error.contains("GTA2 GXT"), "{error}");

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
fn loading_a_comparison_file_switches_to_the_comparison_tab() {
    let directory =
        std::env::temp_dir().join(format!("gxt-viewer-compare-test-{}", std::process::id()));
    let path = directory.join("f.gxt");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(&path, synthetic_gxt()).unwrap();

    let mut app = App::new_inner(None, false);
    app.gxt = Some(GxtFile::parse(&synthetic_gxt()).unwrap());
    app.load_comparison_file(path.clone());
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.tab, Tab::Comparison);
    assert!(app.gxt2.is_some());
    assert_eq!(app.gxt2_format, SourceKind::Gxt);

    // A comparison file must be the same format as the loaded file: a PS1
    // FXT cannot be compared against a PC GXT.
    let fxt_path = directory.join("example.fxt");
    std::fs::write(&fxt_path, fxt::build_fxt(&["Hello"])).unwrap();
    app.load_comparison_file(fxt_path);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("same format")),
        "{:?}",
        app.error
    );
    assert!(app.gxt2.is_some(), "the failed load must keep the old pair");

    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn fxt_files_can_be_compared_with_the_same_format() {
    let directory = std::env::temp_dir().join(format!(
        "gxt-viewer-compare-fxt-test-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();

    // GTA1 FXT: keys are stored inline, so two language files align by key.
    let gta1_path = directory.join("AMERICAN.FXT");
    std::fs::write(
        &gta1_path,
        gta1fxt::build_fxt(&[("1001", "Original text"), ("MENU", "&Options")]),
    )
    .unwrap();
    let gta1_japanese_path = directory.join("JAPANESE.FXT");
    std::fs::write(
        &gta1_japanese_path,
        gta1fxt::build_fxt(&[("1001", "Translated text"), ("MENU", "&Options")]),
    )
    .unwrap();

    let mut app = App::new_inner(None, false);
    app.load_path(gta1_path);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.format, SourceKind::Gta1Fxt);

    app.load_comparison_file(gta1_japanese_path);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.gxt2_format, SourceKind::Gta1Fxt);
    assert_eq!(app.tab, Tab::Comparison);

    let ctx = egui::Context::default();
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.comparison_tab(ui));

    // PS1 FXT: keys are positional, so files with the same string count
    // align one-to-one.
    let ps1_path = directory.join("GENERIC.FXT");
    std::fs::write(&ps1_path, fxt::build_fxt(&["Drive fast", "Time up"])).unwrap();
    let ps1_other_path = directory.join("OTHER.FXT");
    std::fs::write(
        &ps1_other_path,
        fxt::build_fxt(&["Rasen schnell", "Zeit aus"]),
    )
    .unwrap();

    let mut app = App::new_inner(None, false);
    app.load_path(ps1_path);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.format, SourceKind::PsxFxt);

    app.load_comparison_file(ps1_other_path);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.gxt2_format, SourceKind::PsxFxt);
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.comparison_tab(ui));

    // Cross-format pairs are rejected: a GTA1 FXT cannot be compared
    // against a PC GXT.
    let gxt_path = directory.join("e.gxt");
    std::fs::write(&gxt_path, synthetic_gxt()).unwrap();
    app.load_comparison_file(gxt_path);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("same format")),
        "{:?}",
        app.error
    );

    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn comparison_view_renders_and_aligns_entries_by_key() {
    let data1 = synthetic_gxt();
    let texts2: Vec<Vec<u16>> = vec![
        "Bonjour".encode_utf16().collect(),
        "Crédits".encode_utf16().collect(),
    ];
    let data2 = build_gxt(
        b'F',
        &[
            ("1001", texts2[0].as_slice()),
            ("credits", texts2[1].as_slice()),
            ("menu", &[]),
            ("extra", &[]),
        ],
    );

    let mut app = App::new_inner(None, false);
    app.file_size = data1.len();
    app.gxt = Some(GxtFile::parse(&data1).unwrap());
    app.gxt2 = Some(GxtFile::parse(&data2).unwrap());
    app.gxt2_path = Some(PathBuf::from("f.gxt"));
    app.recompute_filter();

    let ctx = egui::Context::default();
    app.tab = Tab::Comparison;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.comparison_tab(ui));

    // Selecting the second row keeps both panes on the same key, through the
    // comparison's own selection that never touches the Entries tab's.
    app.comparison_selected = 1;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.comparison_tab(ui));
    assert_eq!(app.comparison_selected, 1);

    // The Entries tab stays available while a comparison is loaded, so the
    // primary file remains editable; the comparison file is never edited.
    app.locked = false;
    app.tab = Tab::Entries;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.entries_tab(ui));
    app.set_entry_text(0, "Edited while comparing".to_string());
    assert!(app.has_unsaved_changes());
    assert!(app
        .gxt2
        .as_ref()
        .is_some_and(|gxt2| gxt2.entries[0].text == "Bonjour"));

    // Unlocked, the comparison view itself offers the editor for the primary
    // column and keeps the comparison column read-only.
    app.tab = Tab::Comparison;
    let _ = render(&ctx, egui::RawInput::default(), |ui| app.comparison_tab(ui));
    assert!(app.has_unsaved_changes());

    // Closing the comparison returns to the entries tab.
    app.clear_comparison();
    assert!(app.gxt2.is_none());
    assert_eq!(app.tab, Tab::Entries);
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
