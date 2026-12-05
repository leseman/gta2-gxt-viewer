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
use std::sync::Arc;

/// Bundled Japanese font, so Japanese text renders the same on every platform.
///
/// Noto Sans JP is licensed under the SIL Open Font License 1.1; see
/// `assets/LICENSE-NotoSansJP.txt`.
const NOTO_SANS_JP: &[u8] = include_bytes!("../assets/NotoSansJP-Regular.otf");

/// Add Noto Sans JP as a fallback for both proportional and monospace text.
///
/// The editor and the entry list use monospace text, so both families need the
/// CJK fallback. The font is appended (not prepended) so the existing Latin
/// appearance is unchanged.
fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "noto_sans_jp".to_owned(),
        Arc::new(egui::FontData::from_static(NOTO_SANS_JP)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push("noto_sans_jp".to_owned());
    }
    ctx.set_fonts(fonts);
}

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
        Box::new(move |cc| {
            configure_fonts(&cc.egui_ctx);
            Ok(Box::new(App::new(initial_path)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::NOTO_SANS_JP;
    use eframe::egui;

    #[test]
    fn bundled_japanese_font_covers_shift_jis_text() {
        let face = ttf_parser::Face::parse(NOTO_SANS_JP, 0)
            .expect("the bundled Noto Sans JP font should parse");

        for ch in ['あ', 'ア', '漢', '。', '１', 'Ａ', 'ｱ', '～'] {
            assert!(
                face.glyph_index(ch).is_some(),
                "the bundled Noto Sans JP font is missing a glyph for {ch:?}"
            );
        }
    }

    #[test]
    fn bundled_japanese_font_lays_out_cjk_text() {
        let ctx = egui::Context::default();
        super::configure_fonts(&ctx);

        let galley = ctx.fonts_mut(|fonts| {
            fonts.layout_no_wrap(
                "日本語".to_owned(),
                egui::FontId::monospace(14.0),
                egui::Color32::WHITE,
            )
        });

        assert_eq!(galley.text(), "日本語");
        assert!(galley.size().x > 0.0);
    }
}
