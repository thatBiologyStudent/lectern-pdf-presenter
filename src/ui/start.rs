//! Start screen (plan.md §9): open a PDF, recent files, a preview of the start page,
//! options (talk length, start page, rehearsal), the monitor picker, and Start.
//!
//! ```text
//! │ Lectern                                                      │
//! │ [ Open PDF… ]            │  ┌──────────────────────────┐     │
//! │ or drop a PDF here       │  │  preview of the start    │     │
//! │                          │  │  page                    │     │
//! │ Recent                   │  └──────────────────────────┘     │
//! │  talk.pdf  C:\talks   x  │  talk.pdf · 32 pages · 16:9       │
//! │  …                       │  Talk length [20 min]  Start at   │
//! │                          │  page [1]  ☐ Rehearsal            │
//! │                          │  [ Start presentation ]  Close    │
//! │                    Screens (monitor picker)                  │
//! ```
//!
//! The preview is drawn by the slide pass underneath egui (like the slides in the
//! presenter view), so the panels here are transparent; [`show`] returns where it goes.

use super::monitor_picker::{self, Screens};
use crate::notes::beamer::{NotesLayout, NotesSide, Part};

/// What the user asked for on the start screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartAction {
    OpenDialog,
    /// Open / remove entry `n` of the recent files.
    OpenRecent(usize),
    RemoveRecent(usize),
    /// Show the slides on this monitor (index into the monitor list).
    ChooseAudience(usize),
    /// Show each monitor's number on that monitor for a few seconds.
    IdentifyScreens,
    /// Put the slides on the audience screen and switch to the presenter view.
    StartPresentation,
    /// Unload the open PDF.
    CloseFile,
    /// Open Prepare mode to write notes.
    EditNotes,
    /// The settings panel (gear).
    Settings,
}

/// The PDF that is open, as the start screen shows it.
pub struct Loaded {
    pub path: String,
    pub file_name: String,
    pub page_count: u16,
    /// Logical slides (overlay pages grouped); equal to `page_count` without overlays.
    pub slide_count: u16,
    /// Height / width of the start page (for the preview and the aspect ratio).
    pub aspect: Option<f32>,
    /// Beamer notes found by the page shape.
    pub detected_notes: Option<NotesSide>,
    /// Slides with a note in the notes file (`talk.notes.md`), if there is one.
    pub notes_file: Option<usize>,
}

/// The options for the next talk (remembered per PDF).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Talk length in seconds for the countdown; 0 = no limit (the timer counts up).
    pub talk_seconds: u32,
    /// Page the talk starts on (1-based).
    pub start_page: u16,
    /// Rehearsal: presenter view only, no beamer window.
    pub rehearsal: bool,
    /// Where the Beamer notes are on the pages.
    pub notes: NotesLayout,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            talk_seconds: 0,
            start_page: 1,
            rehearsal: false,
            notes: NotesLayout::Auto,
        }
    }
}

/// Everything the start screen shows besides the options.
pub struct View<'a> {
    /// A file is dragged over the window.
    pub file_hovering: bool,
    pub screens: &'a Screens<'a>,
    pub loaded: Option<&'a Loaded>,
    /// Recent PDFs (full paths), newest first.
    pub recent: &'a [String],
}

/// Background of the start screen (also the slide pass's clear colour behind it).
pub const BACKGROUND: egui::Color32 = egui::Color32::from_gray(super::theme::BACKGROUND_GREY);
use super::theme::ACCENT;
const DIM: egui::Color32 = egui::Color32::from_gray(150);

/// Height of the monitor drawing, in points.
const PICKER_HEIGHT: f32 = 150.0;
/// Height of the whole "Screens" section at the bottom.
const SCREENS_HEIGHT: f32 = PICKER_HEIGHT + 110.0;

/// Draws the start screen. Returns what was clicked and where the preview goes (points).
pub fn show(
    ctx: &egui::Context,
    view: &View,
    options: &mut Options,
) -> (Option<StartAction>, Option<egui::Rect>) {
    let mut action = None;
    let mut preview = None;
    ctx.root_ui(|root| {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(24))
            .show(root, |ui| {
                // Drop zone: the whole window accepts drops; the frame shows it.
                let zone = ui.max_rect();
                let stroke = if view.file_hovering {
                    egui::Stroke::new(3.0, ACCENT)
                } else {
                    egui::Stroke::new(1.0, egui::Color32::from_gray(70))
                };
                ui.painter()
                    .rect_stroke(zone, 12.0, stroke, egui::StrokeKind::Inside);
                if view.file_hovering {
                    ui.painter().rect_filled(
                        zone.shrink(3.0),
                        10.0,
                        egui::Color32::from_rgba_unmultiplied(0x40, 0x8c, 0xd9, 25),
                    );
                }

                let screens_top = zone.bottom() - SCREENS_HEIGHT - 16.0;
                let upper = egui::Rect::from_min_max(
                    zone.min + egui::vec2(24.0, 16.0),
                    egui::pos2(zone.right() - 24.0, screens_top - 8.0),
                );
                // The gear in the top right corner.
                let gear = egui::Rect::from_min_size(
                    egui::pos2(upper.right() - 28.0, upper.top()),
                    egui::vec2(28.0, 28.0),
                );
                if ui
                    .put(gear, |ui: &mut egui::Ui| super::settings::gear_button(ui))
                    .on_hover_text("Settings (Ctrl+,)")
                    .clicked()
                {
                    action = Some(StartAction::Settings);
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(upper), |ui| {
                    ui.label(
                        egui::RichText::new("Lectern")
                            .size(26.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.add_space(10.0);
                    let body = egui::Rect::from_min_max(
                        egui::pos2(upper.left(), ui.cursor().top()),
                        upper.max,
                    );
                    let left_width = (body.width() * 0.36).clamp(240.0, 420.0);
                    let left = egui::Rect::from_min_size(
                        body.min,
                        egui::vec2(left_width, body.height()),
                    );
                    let right = egui::Rect::from_min_max(
                        egui::pos2(left.right() + 32.0, body.top()),
                        body.max,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                        if let Some(a) = open_and_recent(ui, view) {
                            action = Some(a);
                        }
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
                        match view.loaded {
                            Some(loaded) => {
                                let (a, rect) = loaded_pdf(ui, loaded, options);
                                if a.is_some() {
                                    action = a;
                                }
                                preview = rect;
                            }
                            None => no_pdf(ui),
                        }
                    });
                });

                // Screens: at the bottom of the window.
                let section = egui::Rect::from_min_max(
                    egui::pos2(zone.left() + 24.0, screens_top),
                    egui::pos2(zone.right() - 24.0, zone.bottom() - 16.0),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(section), |ui| {
                    ui.vertical_centered(|ui| {
                        if let Some(a) = screens_section(ui, view.screens, options.rehearsal) {
                            action = Some(a);
                        }
                    });
                });
            });
    });
    (action, preview)
}

/// Left column: "Open PDF…", the drop hint and the recent files.
fn open_and_recent(ui: &mut egui::Ui, view: &View) -> Option<StartAction> {
    let mut action = None;
    let button = egui::Button::new(egui::RichText::new("Open PDF…").size(18.0))
        .min_size(egui::vec2(180.0, 40.0));
    if ui
        .add(button)
        .on_hover_text("Choose a PDF file (Ctrl+O)")
        .clicked()
    {
        action = Some(StartAction::OpenDialog);
    }
    ui.add_space(6.0);
    let hint = if view.file_hovering {
        egui::RichText::new("Drop to open").size(15.0).color(ACCENT)
    } else {
        egui::RichText::new("or drop a PDF here").size(15.0).color(DIM)
    };
    ui.label(hint);

    ui.add_space(18.0);
    ui.label(egui::RichText::new("Recent").size(16.0).strong().color(egui::Color32::WHITE));
    ui.add_space(4.0);
    if view.recent.is_empty() {
        ui.label(egui::RichText::new("No PDFs opened yet.").color(DIM));
        return action;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (k, path) in view.recent.iter().enumerate() {
                let p = std::path::Path::new(path);
                let name = p
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                let is_open = view
                    .loaded
                    .is_some_and(|l| l.path.to_lowercase() == path.to_lowercase());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if remove_button(ui)
                        .on_hover_text("Remove from the list (the file stays)")
                        .clicked()
                    {
                        action = Some(StartAction::RemoveRecent(k));
                    }
                    let color = if is_open { ACCENT } else { egui::Color32::WHITE };
                    let entry = egui::Button::new(
                        egui::RichText::new(&name).size(15.0).color(color),
                    )
                    .frame(false)
                    .truncate();
                    let response = ui
                        .add(entry)
                        .on_hover_text(format!("{path}

Click to open"));
                    if response.clicked() {
                        action = Some(StartAction::OpenRecent(k));
                    }
                });
            }
        });
    action
}

/// Right column without a PDF.
fn no_pdf(ui: &mut egui::Ui) {
    let rect = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), (ui.available_height() * 0.6).max(60.0)),
    );
    ui.painter().rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(60)),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "No PDF open",
        egui::FontId::proportional(18.0),
        DIM,
    );
}

/// Right column with a PDF: preview, facts, options, Start. Returns the preview rectangle.
fn loaded_pdf(
    ui: &mut egui::Ui,
    loaded: &Loaded,
    options: &mut Options,
) -> (Option<StartAction>, Option<egui::Rect>) {
    let mut action = None;
    // Room below the preview: facts, options, buttons.
    let below = 24.0 + 10.0 + 30.0 + 30.0 + 14.0 + 48.0;
    let aspect = loaded.aspect.unwrap_or(9.0 / 16.0).max(0.05);
    let room = egui::vec2(ui.available_width(), (ui.available_height() - below).max(60.0));
    let width = room.x.min(room.y / aspect);
    let (area, _) = ui.allocate_exact_size(egui::vec2(room.x, width * aspect), egui::Sense::hover());
    let preview = egui::Rect::from_min_size(
        egui::pos2(area.left(), area.top()),
        egui::vec2(width, width * aspect),
    );
    ui.painter().rect_stroke(
        preview.expand(1.0),
        2.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(80)),
        egui::StrokeKind::Outside,
    );
    // With notes on the pages: the beamer half outlined, the notes half dimmed.
    if let Some(side) = options.notes.resolve(loaded.detected_notes) {
        let part_rect = |part: Part| {
            let r = part.crop(1000, 1000);
            egui::Rect::from_min_size(
                preview.min + egui::vec2(r.x as f32, r.y as f32) * preview.size() / 1000.0,
                egui::vec2(r.width as f32, r.height as f32) * preview.size() / 1000.0,
            )
        };
        let (beamer, notes) = (part_rect(side.slide_part()), part_rect(side.notes_part()));
        let painter = ui.painter();
        painter.rect_filled(notes, 0.0, egui::Color32::from_black_alpha(150));
        painter.rect_stroke(beamer, 0.0, egui::Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
        let tag = |rect: egui::Rect, text: &str, fill: egui::Color32| {
            let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE);
            let at = rect.left_top() + egui::vec2(6.0, 6.0);
            painter.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(4.0, 2.0)),
                3.0,
                fill,
            );
            painter.galley(at, galley, egui::Color32::WHITE);
        };
        tag(beamer, "BEAMER", ACCENT);
        tag(notes, "NOTES (presenter only)", egui::Color32::from_gray(70));
    }

    ui.add_space(6.0);
    let mut facts = format!("{} · {} pages", loaded.file_name, loaded.page_count);
    if loaded.slide_count != loaded.page_count {
        facts.push_str(&format!(" · {} slides", loaded.slide_count));
    }
    if let Some(a) = loaded.aspect {
        facts.push_str(" · ");
        facts.push_str(&aspect_label(a));
    }
    if let Some(n) = loaded.notes_file {
        facts.push_str(&format!(" · notes for {n} slide{}", if n == 1 { "" } else { "s" }));
    }
    ui.label(egui::RichText::new(facts).size(16.0).color(egui::Color32::from_gray(220)));

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label("Talk length");
        ui.add(
            // Dragging moves in steps of 30 s; typing takes "20" or "7:30".
            egui::DragValue::new(&mut options.talk_seconds)
                .range(0..=crate::state::MAX_TALK_SECONDS)
                .speed(6.0)
                .custom_formatter(|s, _| {
                    let s = s.max(0.0) as u32;
                    crate::state::format_talk_length(s)
                })
                .custom_parser(|text| crate::state::parse_talk_length(text).map(f64::from)),
        )
        .on_hover_text(
            "Shows the time left during the talk, yellow near the end, red when over.\n\
             Type minutes (20) or minutes:seconds (7:30); 0 = no limit (the timer counts up).",
        );
        ui.add_space(12.0);
        ui.label("Start at page");
        ui.add(
            egui::DragValue::new(&mut options.start_page)
                .range(1..=loaded.page_count.max(1))
                .speed(0.1),
        )
        .on_hover_text("The talk starts on this page (F5 always starts on page 1)");
        ui.add_space(12.0);
        ui.checkbox(&mut options.rehearsal, "Rehearsal").on_hover_text(
            "Practise without a beamer: only the presenter view, on this screen.\n\
             Screens ▸ Slides in a window shows what the audience would see.",
        );
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label("Notes");
        let detected = loaded.detected_notes;
        egui::ComboBox::from_id_salt("notes_layout")
            .selected_text(options.notes.label(detected))
            .width(280.0)
            .show_ui(ui, |ui| {
                for choice in NotesLayout::ALL {
                    ui.selectable_value(&mut options.notes, choice, choice.label(detected));
                }
            })
            .response
            .on_hover_text(
                "Beamer notes (show notes on second screen): the page holds the slide and its \
                 notes. The beamer gets only the slide half, the presenter view shows the notes.",
            );
    });

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let start = egui::Button::new(
            egui::RichText::new(if options.rehearsal { "Start rehearsal" } else { "Start presentation" })
                .size(20.0)
                .color(egui::Color32::WHITE),
        )
        .fill(egui::Color32::from_rgb(0x2d, 0x6a, 0xa8))
        .min_size(egui::vec2(240.0, 46.0));
        if ui
            .add(start)
            .on_hover_text(if options.rehearsal {
                "Presenter view only, on this screen (Enter)"
            } else {
                "Show the slides on the AUDIENCE screen (Enter)"
            })
            .clicked()
        {
            action = Some(StartAction::StartPresentation);
        }
        ui.add_space(8.0);
        if ui
            .button("Edit notes…")
            .on_hover_text("Write notes for each slide (saved next to the PDF as .notes.md)")
            .clicked()
        {
            action = Some(StartAction::EditNotes);
        }
        if ui
            .button("Close file")
            .on_hover_text("Close this PDF (Ctrl+W)")
            .clicked()
        {
            action = Some(StartAction::CloseFile);
        }
    });
    (action, Some(preview))
}

/// "16:9", "4:3", … for a page's height / width, or "1.85:1" for others.
pub fn aspect_label(height_over_width: f32) -> String {
    let ratio = 1.0 / height_over_width.max(0.01);
    for (name, w, h) in [
        ("16:9", 16.0, 9.0),
        ("16:10", 16.0, 10.0),
        ("4:3", 4.0, 3.0),
        ("3:2", 3.0, 2.0),
        ("1:1", 1.0, 1.0),
        ("A4 landscape", 297.0, 210.0),
        ("A4 portrait", 210.0, 297.0),
        ("3:4", 3.0, 4.0),
    ] {
        if (ratio - w / h).abs() < 0.01 {
            return name.to_owned();
        }
    }
    format!("{ratio:.2}:1")
}

/// A small painted × (egui's fonts have no ✕).
fn remove_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, 4.0, egui::Color32::from_white_alpha(25));
        }
        let c = rect.center();
        let d = 4.0;
        let color = if response.hovered() {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_gray(110)
        };
        let stroke = egui::Stroke::new(1.5, color);
        painter.line_segment([egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)], stroke);
        painter.line_segment([egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)], stroke);
    }
    response
}

/// The "Screens" heading, the monitor drawing and the hint or warning below it.
fn screens_section(ui: &mut egui::Ui, screens: &Screens, rehearsal: bool) -> Option<StartAction> {
    ui.label(egui::RichText::new("Screens").size(18.0).strong().color(egui::Color32::WHITE));
    ui.add_space(6.0);
    let width = ui.available_width().min(720.0);
    let mut action =
        monitor_picker::show(ui, screens, width, PICKER_HEIGHT).map(StartAction::ChooseAudience);
    ui.add_space(8.0);
    let mirrored = screens.monitors.iter().any(|m| m.mirrored);
    if mirrored || crate::monitors::single_display(screens.monitors) {
        let how = if cfg!(windows) { " (Windows: press Win+P)" } else { "" };
        let text = if mirrored {
            format!("Your displays are duplicated: set them to \"Extend\"{how}.")
        } else {
            format!(
                "Only one display found: connect the beamer and set displays to \"Extend\"{how}, or tick Rehearsal to practise on this screen."
            )
        };
        ui.label(egui::RichText::new(text).size(14.0).color(egui::Color32::from_rgb(0xf0, 0xb4, 0x40)));
    } else if rehearsal {
        ui.label(
            egui::RichText::new(
                "Rehearsal: only the presenter view, on this screen. The audience screen is for real talks.",
            )
            .size(14.0)
            .color(DIM),
        );
    } else {
        ui.label(
            egui::RichText::new("Click a screen to show the slides there.")
                .size(14.0)
                .color(DIM),
        );
    }
    ui.add_space(6.0);
    if ui
        .button("Identify screens")
        .on_hover_text("Shows each screen's number on that screen for 3 seconds")
        .clicked()
    {
        action = Some(StartAction::IdentifyScreens);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_names() {
        assert_eq!(aspect_label(9.0 / 16.0), "16:9");
        assert_eq!(aspect_label(0.75), "4:3");
        assert_eq!(aspect_label(10.0 / 16.0), "16:10");
        assert_eq!(aspect_label(297.0 / 210.0), "A4 portrait");
        assert_eq!(aspect_label(1.0 / 1.85), "1.85:1");
    }
}
