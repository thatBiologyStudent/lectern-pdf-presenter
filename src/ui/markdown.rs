//! Draws a note's Markdown (parsed by `notes/markdown.rs`) with egui: in the presenter's
//! notes panel and in Prepare mode's formatted view.
//!
//! egui's built-in fonts have no bold face, so **bold** is drawn in a warm highlight
//! colour, which also stands out better at a glance during a talk. *Italic* is slanted.

use crate::notes::markdown::{self, Block, Kind, Span};

/// Normal note text.
const TEXT: egui::Color32 = egui::Color32::from_gray(235);
/// **Bold** text and headings.
const STRONG: egui::Color32 = egui::Color32::from_rgb(0xff, 0xd6, 0x78);
const HEADING: egui::Color32 = egui::Color32::WHITE;
const DIM: egui::Color32 = egui::Color32::from_gray(170);
const CODE_BACKGROUND: egui::Color32 = egui::Color32::from_gray(55);

/// Draws `text` at font size `size` (points) into `ui`, wrapping at its width.
pub fn show(ui: &mut egui::Ui, text: &str, size: f32) {
    ui.spacing_mut().item_spacing.y = size * 0.25;
    for block in markdown::parse(text) {
        show_block(ui, &block, size);
    }
}

fn show_block(ui: &mut egui::Ui, block: &Block, size: f32) {
    let indent = |depth: u8| f32::from(depth) * size * 1.3;
    match &block.kind {
        // An empty line makes a gap about a line high (with the item spacing around it).
        Kind::Blank => ui.add_space(size * 0.7),
        Kind::Rule => {
            ui.separator();
        }
        Kind::Heading(level) => {
            let scale = match level {
                1 => 1.45,
                2 => 1.3,
                3 => 1.15,
                _ => 1.05,
            };
            ui.add_space(size * 0.2);
            wrapped(ui, &block.spans, size * scale, HEADING);
        }
        Kind::Text { indent: depth } => {
            ui.horizontal_top(|ui| {
                ui.add_space(indent(*depth));
                wrapped(ui, &block.spans, size, TEXT);
            });
        }
        Kind::Bullet { depth } => {
            let marker = if depth % 2 == 0 { "•" } else { "–" };
            item(ui, indent(*depth), marker, &block.spans, size);
        }
        Kind::Numbered { depth, number } => {
            item(ui, indent(*depth), &format!("{number}."), &block.spans, size);
        }
        Kind::Quote => {
            let response = ui.horizontal_top(|ui| {
                ui.add_space(size * 0.8);
                wrapped(ui, &block.spans, size, DIM);
            });
            let rect = response.response.rect;
            ui.painter().vline(
                rect.left() + size * 0.25,
                rect.y_range(),
                egui::Stroke::new(3.0, egui::Color32::from_gray(90)),
            );
        }
        Kind::Code => {
            let text = block.spans.first().map_or("", |s| s.text.as_str());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(if text.is_empty() { " " } else { text })
                        .font(egui::FontId::monospace(size * 0.85))
                        .color(TEXT)
                        .background_color(CODE_BACKGROUND),
                )
                .wrap(),
            );
        }
    }
}

/// A list item: the marker in a column of its own, the text wrapping beside it.
fn item(ui: &mut egui::Ui, indent: f32, marker: &str, spans: &[Span], size: f32) {
    ui.horizontal_top(|ui| {
        ui.add_space(indent);
        let marker_width = size * 1.3;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(marker_width, size * 1.2), egui::Sense::hover());
        ui.painter().text(
            rect.left_top(),
            egui::Align2::LEFT_TOP,
            marker,
            egui::FontId::proportional(size),
            DIM,
        );
        ui.spacing_mut().item_spacing.x = 0.0;
        wrapped(ui, spans, size, TEXT);
    });
}

/// The spans as one wrapping label.
fn wrapped(ui: &mut egui::Ui, spans: &[Span], size: f32, colour: egui::Color32) {
    let mut job = egui::text::LayoutJob::default();
    for span in spans {
        let mut format = egui::TextFormat {
            font_id: if span.code {
                egui::FontId::monospace(size * 0.85)
            } else {
                egui::FontId::proportional(size)
            },
            color: if span.bold { STRONG } else { colour },
            italics: span.italic,
            ..Default::default()
        };
        if span.code {
            format.background = CODE_BACKGROUND;
        }
        job.append(&span.text, 0.0, format);
    }
    if job.text.is_empty() {
        job.append(" ", 0.0, egui::TextFormat::simple(egui::FontId::proportional(size), colour));
    }
    ui.add(egui::Label::new(job).wrap());
}
