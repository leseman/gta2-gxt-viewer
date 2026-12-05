//! A small, standalone viewer and optional editor for GTA text files: GTA2's PC
//! `.gxt` format and PlayStation `.fxt` format, plus GTA1 and GTA London `.FXT`.
//!
//! The viewer loads a file chosen by the user, lists its keys and decoded
//! strings, and shows GTA2's colour and accelerator markers. Editing is locked
//! by default; saving only happens after the user unlocks editing and confirms
//! a backup. It never contains or downloads game data.

mod app;
mod export;
mod fxt;
mod gta1fxt;
mod gxt;
mod storage;
mod ui;
#[cfg(test)]
mod ui_tests;

use app::App;
use eframe::egui;
use std::path::PathBuf;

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
        "GTA GXT/FXT Viewer",
        options,
        Box::new(move |_cc| Ok(Box::new(App::new(initial_path)))),
    )
}
