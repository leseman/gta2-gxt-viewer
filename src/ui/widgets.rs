//! Shared rendering helpers: entry rows, styled text layout and the credits
//! colour codes.

use crate::app::SourceKind;
use crate::fxt;
use crate::gta1fxt;
use crate::gxt::{self, GxtLanguage, GxtTextCodec};
use crate::gxt::{styled_runs, GxtEntry};
use eframe::egui::{self, Color32, FontId, RichText, Stroke};

pub(super) const ROW_HEIGHT: f32 = 46.0;

pub(super) const SPEAKER_COLOUR: Color32 = Color32::from_rgb(245, 190, 95);

/// A full-width, left-aligned selectable row.
///
/// `Ui::add_sized` puts its child in a centred-and-justified layout, which makes
/// `SelectableLabel` centre each row's text and gives entries of different
/// lengths different indentation. Painting the row ourselves keeps every key
/// flush with the left edge and makes the whole row clickable.
pub(super) fn entry_row(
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

pub(super) fn entry_row_job(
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

pub(super) fn text_job(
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

pub(super) fn is_credits_key(key: &str) -> bool {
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

pub(crate) fn credit_colour(code: char) -> Option<Color32> {
    match code.to_ascii_uppercase() {
        'W' => Some(Color32::from_rgb(235, 235, 235)),
        'B' => Some(Color32::from_rgb(120, 190, 255)),
        'C' => Some(Color32::from_rgb(120, 225, 230)),
        'G' => Some(Color32::from_rgb(140, 220, 130)),
        _ => None,
    }
}

/// The shared multiline text editor with live format validation, used by the
/// Entries tab and the comparison view's primary column.
///
/// Edits are applied to `entry.text` in place; the caller decides what a
/// change means (dirty tracking, list refreshes). Returns the text edit's
/// response so callers can react to edits and lost focus.
pub(super) fn text_edit_box(
    ui: &mut egui::Ui,
    entry: &mut GxtEntry,
    format: SourceKind,
    language: GxtLanguage,
    gta1_japanese: bool,
) -> egui::Response {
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
            .desired_width(ui.available_width())
            .hint_text(hint),
    );

    let validation = match format {
        SourceKind::PsxFxt => fxt::entry_units(entry).map(|_| ()),
        SourceKind::Gta1Fxt => gta1fxt::validate_text(&entry.text, gta1_japanese),
        SourceKind::Gxt => {
            gxt::encode_text_with(&entry.text, GxtTextCodec::for_entry(language, &entry.key))
                .map(|_| ())
        }
    };
    match validation {
        Ok(()) => {
            let hint = match format {
                SourceKind::PsxFxt => {
                    "FXT words are separated by single spaces; markers are stored literally."
                }
                SourceKind::Gta1Fxt => {
                    "Text is stored as Windows-1252 bytes; newlines are allowed."
                }
                SourceKind::Gxt => "Formatting markers are stored literally. Newlines are allowed.",
            };
            ui.label(RichText::new(hint).small().weak());
        }
        Err(error) => {
            ui.colored_label(Color32::from_rgb(235, 110, 110), error);
        }
    }

    response
}
