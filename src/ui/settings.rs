//! The settings panel (plan.md §9): the gear in the presenter's status bar and on the start
//! screen, View ▸ Settings…, Ctrl+, (also during a talk). Changes apply at once; the app
//! writes `settings.toml` when the panel closes.

use crate::config::{self, Settings};
use crate::notes::beamer::NotesLayout;
use crate::state::NextPreview;

/// What the panel's buttons asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    Close,
    /// Show the key bindings (the panel stays open underneath).
    KeyHelp,
}

const HINT: egui::Color32 = egui::Color32::from_gray(150);

/// The gear button (28 × 28 points), drawn with the painter: egui's fonts have no gear.
pub fn gear_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, 6.0, egui::Color32::from_white_alpha(30));
        }
        let color = if response.hovered() {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_gray(200)
        };
        let c = rect.center();
        for k in 0..8u8 {
            let angle = f32::from(k) * std::f32::consts::TAU / 8.0;
            let dir = egui::vec2(angle.cos(), angle.sin());
            painter.line_segment([c + dir * 5.5, c + dir * 9.0], egui::Stroke::new(3.0, color));
        }
        painter.circle_stroke(c, 5.0, egui::Stroke::new(3.0, color));
    }
    response
}

/// Draws the panel and changes `s` directly. Returns a button's request (Close also for
/// Esc and a click outside).
pub fn show(ctx: &egui::Context, s: &mut Settings) -> Option<SettingsAction> {
    let mut action = None;
    let modal = egui::Modal::new(egui::Id::unique("settings")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.label(egui::RichText::new("Settings").size(20.0).strong());
        ui.add_space(8.0);
        egui::Grid::new("settings_grid")
            .num_columns(2)
            .min_col_width(200.0)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                group(ui, "Presenter view");
                ui.label("Notes text size");
                ui.add(
                    egui::Slider::new(&mut s.notes_font, config::NOTES_FONT_RANGE)
                        .step_by(1.0)
                        .suffix(" pt"),
                )
                .on_hover_text("Also + and - during a talk");
                ui.end_row();

                ui.label("\"Next\" preview");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.next_preview, NextPreview::Page, "Next page");
                    ui.radio_value(&mut s.next_preview, NextPreview::Slide, "Whole next slide")
                        .on_hover_text("Skips the overlays: shows the next slide fully built");
                });
                ui.end_row();

                ui.label("Beamer notes in new PDFs");
                egui::ComboBox::from_id_salt("settings_default_notes")
                    .selected_text(default_notes_label(s.default_notes))
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for choice in NotesLayout::ALL {
                            ui.selectable_value(&mut s.default_notes, choice, default_notes_label(choice));
                        }
                    })
                    .response
                    .on_hover_text(
                        "For PDFs that have no notes choice of their own yet. \
                         The start screen's Notes dropdown changes it for one PDF.",
                    );
                ui.end_row();

                group(ui, "Countdown (talks with a length)");
                ui.label("Turns yellow");
                minutes(ui, &mut s.warn_soon_minutes);
                ui.end_row();
                ui.label("Turns red");
                minutes(ui, &mut s.warn_last_minutes);
                ui.end_row();
                ui.label("");
                ui.label(
                    egui::RichText::new("Short talks: yellow at a quarter, red at a tenth of the length at the latest.")
                        .size(12.0)
                        .color(HINT),
                );
                ui.end_row();

                group(ui, "Beamer");
                ui.label("Hide the mouse pointer");
                ui.add(
                    egui::DragValue::new(&mut s.hide_cursor_seconds)
                        .range(config::HIDE_CURSOR_RANGE)
                        .speed(0.1)
                        .custom_formatter(|n, _| {
                            if n < 0.5 {
                                "never".to_owned()
                            } else {
                                format!("after {n:.0} s")
                            }
                        })
                        .custom_parser(parse_number),
                )
                .on_hover_text("Seconds without mouse movement over the slides (0 = never hide)");
                ui.end_row();

                if cfg!(target_os = "macos") {
                    ui.label("Instant fullscreen");
                    ui.checkbox(&mut s.macos_instant_fullscreen, "No Spaces animation")
                        .on_hover_text("The slides window covers the beamer at once, without its own Space");
                    ui.end_row();
                }
            });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui
                .button("Key bindings…")
                .on_hover_text("F1")
                .clicked()
            {
                action = Some(SettingsAction::KeyHelp);
            }
            if ui
                .button("Defaults")
                .on_hover_text("Puts these settings back to how they came (recent files and remembered beamers stay)")
                .clicked()
            {
                reset(s);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new("Close").min_size(egui::vec2(80.0, 28.0))).clicked() {
                    action = Some(SettingsAction::Close);
                }
            });
        });
    });
    if action.is_none() && modal.should_close() {
        action = Some(SettingsAction::Close);
    }
    action
}

/// A group heading over both columns.
fn group(ui: &mut egui::Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(13.0).strong().color(HINT));
    ui.end_row();
}

/// Minutes before the end of the talk (0 = never).
fn minutes(ui: &mut egui::Ui, value: &mut u32) {
    ui.add(
        egui::DragValue::new(value)
            .range(config::WARN_RANGE)
            .speed(0.1)
            .custom_formatter(|n, _| {
                if n < 0.5 {
                    "never".to_owned()
                } else {
                    format!("{n:.0} min before the end")
                }
            })
            .custom_parser(parse_number),
    )
    .on_hover_text("Drag or type the minutes; 0 = never");
}

/// The number at the start of a typed value ("5", "5 min …"); "never" is 0.
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("never") {
        return Some(0.0);
    }
    let text = text.strip_prefix("after").unwrap_or(text).trim_start();
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn default_notes_label(layout: NotesLayout) -> String {
    match layout {
        NotesLayout::Auto => "Automatic (from the page shape)".to_owned(),
        other => other.label(None),
    }
}

/// The panel's values back to the defaults; what the app remembers by itself stays.
fn reset(s: &mut Settings) {
    let d = Settings::default();
    s.notes_font = d.notes_font;
    s.next_preview = d.next_preview;
    s.default_notes = d.default_notes;
    s.warn_soon_minutes = d.warn_soon_minutes;
    s.warn_last_minutes = d.warn_last_minutes;
    s.hide_cursor_seconds = d.hide_cursor_seconds;
    s.macos_instant_fullscreen = d.macos_instant_fullscreen;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values() {
        assert_eq!(parse_number("5"), Some(5.0));
        assert_eq!(parse_number(" 12 min before the end"), Some(12.0));
        assert_eq!(parse_number("after 3 s"), Some(3.0));
        assert_eq!(parse_number("Never"), Some(0.0));
        assert_eq!(parse_number("soon"), None);
    }

    #[test]
    fn defaults_keep_what_the_app_remembers() {
        let mut s = Settings {
            notes_font: 30.0,
            warn_soon_minutes: 9,
            hide_cursor_seconds: 0,
            default_notes: NotesLayout::Right,
            menu_bar: false,
            recent: vec!["a.pdf".into()],
            ..Settings::default()
        };
        reset(&mut s);
        assert_eq!(s.notes_font, config::DEFAULT_NOTES_FONT);
        assert_eq!(s.warn_soon_minutes, config::DEFAULT_WARN_SOON);
        assert_eq!(s.hide_cursor_seconds, config::DEFAULT_HIDE_CURSOR);
        assert_eq!(s.default_notes, NotesLayout::Auto);
        assert!(!s.menu_bar, "Ctrl+M is not a panel setting");
        assert_eq!(s.recent, vec!["a.pdf".to_string()]);
    }
}
