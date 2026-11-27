//! Prepare mode (plan.md §5, notes editor): the logical slides as thumbnails on the left,
//! the selected slide large on the right with a text field for its notes below.
//!
//! ```text
//! ┌────────┬──────────────────────────────────────────┐
//! │ [1]    │ Prepare notes · talk.pdf [Orphaned (2)] [Done] │
//! │ [2] •  │        ┌──────────────────────┐           │
//! │ [3]    │        │    selected slide    │           │
//! │ ...    │        └──────────────────────┘           │
//! │        │ Notes for: [Whole slide] [Step 1] [Step 2] │  (slides with overlays)
//! │        │ Notes for slide 3                 Saved   │
//! │        │ [Edit|Formatted]  B  I  H  • List  1. List│
//! │        │ ┌──────────────────────────────────────┐  │
//! │        │ │ text field (or the formatted note)   │  │
//! └────────┴──────────────────────────────────────────┘
//! ```
//!
//! The toolbar buttons insert Markdown at the cursor or around the selection
//! (`notes::markdown::apply`); "Formatted" shows the note as the presenter view draws it.
//!
//! "Orphaned notes" (only when there are any) opens a window with the notes whose slide is
//! no longer in the PDF: move one to the selected slide, or delete it (asks first).
//!
//! The slides themselves are drawn by the slide pass under the UI; this module only says
//! where (thumbnails only when fully visible in the list, so they never spill over it).
//!
//! The thumbnail list is resizable (drag its edge), and so is the split between the slide
//! and the notes (drag the line between them); both are remembered. The large slide has a
//! magnifier: Ctrl + mouse wheel zooms in around the pointer, dragging moves the view,
//! a double-click shows the whole slide again ([`SlideZoom`]; rendered sharp at the zoom).
//! The note's text field scrolls, following the cursor.

use egui::text::{CCursor, CCursorRange};

use crate::notes::markdown::{self, Tool};

/// The magnifier on Prepare mode's large slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideZoom {
    /// 1 = the whole slide, up to [`SlideZoom::MAX`].
    pub factor: f32,
    /// The point of the slide in the middle of the view, as fractions (0 to 1) of its
    /// width and height.
    pub center: egui::Pos2,
}

impl Default for SlideZoom {
    fn default() -> Self {
        Self {
            factor: 1.0,
            center: egui::pos2(0.5, 0.5),
        }
    }
}

impl SlideZoom {
    pub const MAX: f32 = 4.0;

    pub fn is_zoomed(self) -> bool {
        self.factor > 1.001
    }

    /// The part of the slide shown: left, top and size (the same across and down), as
    /// fractions of the slide.
    pub fn crop(self) -> (f32, f32, f32) {
        let size = 1.0 / self.factor;
        (self.center.x - size / 2.0, self.center.y - size / 2.0, size)
    }

    /// Zoomed by `by`, keeping the point of the slide under `at` (fractions of the view)
    /// where it is.
    pub fn zoomed(self, by: f32, at: egui::Pos2) -> Self {
        let factor = (self.factor * by).clamp(1.0, Self::MAX);
        let (left, top, size) = self.crop();
        let point = egui::pos2(left + at.x * size, top + at.y * size);
        let new_size = 1.0 / factor;
        Self {
            factor,
            center: egui::pos2(
                point.x + (0.5 - at.x) * new_size,
                point.y + (0.5 - at.y) * new_size,
            ),
        }
        .clamped()
    }

    /// Moved with the mouse by `by` (fractions of the view): the slide follows the pointer.
    pub fn moved(self, by: egui::Vec2) -> Self {
        Self {
            center: self.center - by / self.factor,
            ..self
        }
        .clamped()
    }

    /// The view kept inside the slide.
    fn clamped(self) -> Self {
        let half = 0.5 / self.factor;
        Self {
            center: egui::pos2(self.center.x.clamp(half, 1.0 - half), self.center.y.clamp(half, 1.0 - half)),
            ..self
        }
    }
}

/// The share of the height the large slide takes at most (the rest is for the notes),
/// and its limits when dragging the line between them.
pub const DEFAULT_SPLIT: f32 = 0.55;
pub const SPLIT_RANGE: std::ops::RangeInclusive<f32> = 0.15..=0.85;
/// Width of the thumbnail list (points), and its limits when dragging its edge.
pub const DEFAULT_LIST_WIDTH: f32 = 230.0;
pub const LIST_WIDTH_RANGE: std::ops::RangeInclusive<f32> = 120.0..=600.0;

/// What Prepare mode shows.
pub struct View<'a> {
    pub file_name: &'a str,
    /// The selected logical slide (0-based) and how many there are.
    pub slide: u16,
    pub count: u16,
    /// The selected slide's label (what the notes are filed under).
    pub label: &'a str,
    /// Height / width of a slide (thumbnails and the large view).
    pub aspect: f32,
    /// Scroll the list so the selected slide is visible (after keyboard navigation).
    pub scroll_to_selected: bool,
    /// For each slide: it has a note (a dot next to its number).
    pub has_note: &'a [bool],
    pub notes_font: f32,
    /// Put the cursor into the note (the slide was changed with Page Up / Down while
    /// typing, so typing goes on in the new slide's note).
    pub focus_note: bool,
    /// The save indicator ("Saved to talk.notes.md", "Saving …") and whether it is an
    /// error.
    pub save_status: &'a str,
    pub save_failed: bool,
    /// Show the note formatted instead of the Markdown text field.
    pub formatted: bool,
    /// Pages (overlay steps) of the selected slide, and the step whose own note is being
    /// edited (`None`: the note of the whole slide).
    pub steps: u16,
    pub step: Option<u16>,
    /// Which have a note: index 0 the whole slide, then steps 1, 2, ….
    pub step_has_note: &'a [bool],
    /// Notes whose slide is no longer in the PDF, whether their window is open, and the
    /// one whose "Delete" waits for confirmation.
    pub orphans: &'a [Orphan],
    pub orphans_open: bool,
    pub confirm_delete: Option<usize>,
    /// The magnifier, the slide / notes split and the list width (see the module docs).
    pub zoom: SlideZoom,
    pub split: f32,
    pub list_width: f32,
}

/// A note whose slide is no longer in the PDF.
pub struct Orphan {
    /// Index into the notes file's notes (what the actions name).
    pub index: usize,
    /// "Slide 9 · Old title" (with ", step 2" for a step note).
    pub heading: String,
    pub text: String,
}

/// A click in Prepare mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareAction {
    Select(u16),
    Done,
    /// Switch between the text field (`false`) and the formatted note (`true`).
    Formatted(bool),
    /// Edit the note of the whole slide (`None`) or of one overlay step.
    Step(Option<u16>),
    /// Open or close the orphaned notes window.
    Orphans(bool),
    /// Move orphan (note index) to the selected slide (and step), after its note.
    Adopt(usize),
    /// "Delete" on an orphan: ask; then the answer (`Some`: delete it).
    AskDelete(usize),
    Delete(Option<usize>),
}

/// Where the slides go (points), and the magnifier, split and list width after this
/// frame's dragging.
pub struct Layout {
    pub slide: egui::Rect,
    /// Fully visible thumbnails: slide index and rectangle.
    pub thumbs: Vec<(u16, egui::Rect)>,
    pub zoom: SlideZoom,
    pub split: f32,
    pub list_width: f32,
}

const LABEL_HEIGHT: f32 = 18.0;
const ROW_GAP: f32 = 10.0;
const DIM: egui::Color32 = egui::Color32::from_gray(150);
use super::theme::ACCENT;
/// The toolbar: button text, tooltip, tool.
const TOOLS: [(&str, &str, Tool); 5] = [
    ("B", "Bold: **text** (again: remove)", Tool::Bold),
    ("I", "Italic: *text* (again: remove)", Tool::Italic),
    ("H", "Heading: ### at the start of the line", Tool::Heading),
    ("• List", "Bullet list: - at the start of each selected line", Tool::Bullet),
    ("1. List", "Numbered list: 1. 2. … at the start of each selected line", Tool::Numbered),
];
const ERROR: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x60, 0x50);
const AMBER: egui::Color32 = egui::Color32::from_rgb(0xf0, 0xb4, 0x40);

/// Draws Prepare mode; `text` is the selected slide's note and is edited in place.
/// Returns the click (if any), the layout, and whether the text changed.
pub fn show(ctx: &egui::Context, view: &View, text: &mut String) -> (Option<PrepareAction>, Layout, bool) {
    let mut action = None;
    let mut layout = Layout {
        slide: egui::Rect::NOTHING,
        thumbs: Vec::new(),
        zoom: view.zoom,
        split: view.split,
        list_width: view.list_width,
    };
    let mut changed = false;
    ctx.root_ui(|root| {
        let list = egui::Panel::left("prepare_list")
            .resizable(true)
            .default_size(view.list_width)
            .size_range(LIST_WIDTH_RANGE)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 12)))
            .show(root, |ui| {
                let width = ui.available_width();
                let thumb_h = (width * view.aspect).max(1.0);
                let row_h = thumb_h + LABEL_HEIGHT;
                ui.spacing_mut().item_spacing.y = ROW_GAP;
                let mut area = egui::ScrollArea::vertical()
                    .id_salt("prepare_thumbs")
                    .auto_shrink([false, false]);
                if view.scroll_to_selected {
                    // Centre the selected slide (clamped by the scroll area).
                    let viewport = ui.available_height();
                    let top = f32::from(view.slide) * (row_h + ROW_GAP);
                    area = area.vertical_scroll_offset((top - (viewport - row_h) / 2.0).max(0.0));
                }
                area.show_rows(ui, row_h, usize::from(view.count), |ui, rows| {
                    let visible = ui.clip_rect();
                    for row in rows {
                        let slide = row as u16;
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, row_h), egui::Sense::click());
                        let thumb = egui::Rect::from_min_size(rect.min, egui::vec2(width, thumb_h));
                        let selected = slide == view.slide;
                        if visible.contains_rect(thumb) {
                            layout.thumbs.push((slide, thumb));
                        } else {
                            ui.painter().rect_filled(thumb, 2.0, egui::Color32::from_gray(45));
                        }
                        let stroke = if selected {
                            egui::Stroke::new(3.0, ACCENT)
                        } else if response.hovered() {
                            egui::Stroke::new(1.0, egui::Color32::from_gray(160))
                        } else {
                            egui::Stroke::new(1.0, egui::Color32::from_gray(70))
                        };
                        ui.painter().rect_stroke(thumb, 2.0, stroke, egui::StrokeKind::Outside);
                        let note = if view.has_note.get(row).copied().unwrap_or(false) { "  •" } else { "" };
                        ui.painter().text(
                            egui::pos2(thumb.left(), thumb.bottom() + 2.0),
                            egui::Align2::LEFT_TOP,
                            format!("{}{note}", slide + 1),
                            egui::FontId::proportional(14.0),
                            if selected { egui::Color32::WHITE } else { DIM },
                        );
                        if response.clicked() {
                            action = Some(PrepareAction::Select(slide));
                        }
                    }
                });
            });
        layout.list_width = list.response.rect.width();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(16))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Prepare notes").size(20.0).color(egui::Color32::WHITE));
                    ui.label(egui::RichText::new(format!("·  {}", view.file_name)).size(16.0).color(DIM));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(egui::RichText::new("Done").size(16.0)).min_size(egui::vec2(80.0, 30.0)))
                            .on_hover_text("Back to the start screen (Esc when not typing)")
                            .clicked()
                        {
                            action = Some(PrepareAction::Done);
                        }
                        if !view.orphans.is_empty() {
                            let text = egui::RichText::new(format!("Orphaned notes ({})", view.orphans.len()))
                                .size(14.0)
                                .color(AMBER);
                            if ui
                                .add(egui::Button::selectable(view.orphans_open, text).sense(egui::Sense::CLICK))
                                .on_hover_text("Notes whose slide is no longer in the PDF")
                                .clicked()
                            {
                                action = Some(PrepareAction::Orphans(!view.orphans_open));
                            }
                        }
                    });
                });
                ui.add_space(10.0);

                // The selected slide, centred, at most `split` of the height.
                let avail = ui.available_rect_before_wrap();
                let height = (avail.width() * view.aspect).min(avail.height() * view.split).max(1.0);
                let width = height / view.aspect.max(0.01);
                let slide = egui::Rect::from_min_size(
                    egui::pos2(avail.center().x - width / 2.0, avail.top()),
                    egui::vec2(width, height),
                );
                ui.allocate_rect(egui::Rect::from_min_max(avail.min, egui::pos2(avail.max.x, slide.bottom())), egui::Sense::hover());
                layout.slide = slide;
                layout.zoom = magnifier(ui, slide, view.zoom);

                // The line between the slide and the notes: drag it to share the height.
                let handle = egui::Rect::from_min_size(
                    egui::pos2(avail.left(), slide.bottom() + 2.0),
                    egui::vec2(avail.width(), 10.0),
                );
                let drag = ui
                    .interact(handle, ui.scope_id().with("prepare_split"), egui::Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::ResizeVertical)
                    .on_hover_text("Drag: more room for the slide or for the notes");
                if drag.dragged()
                    && let Some(pointer) = drag.interact_pointer_pos()
                {
                    layout.split = ((pointer.y - avail.top()) / avail.height().max(1.0))
                        .clamp(*SPLIT_RANGE.start(), *SPLIT_RANGE.end());
                }
                let line = if drag.hovered() || drag.dragged() { 140 } else { 60 };
                ui.painter().hline(
                    handle.x_range().shrink(avail.width() * 0.3),
                    handle.center().y,
                    egui::Stroke::new(2.0, egui::Color32::from_gray(line)),
                );
                ui.allocate_rect(handle, egui::Sense::hover());
                ui.add_space(4.0);
                if view.steps > 1 {
                    // Slides with overlays: the note for all steps, or one step's own note.
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Notes for:").color(DIM));
                        let dot = |i: u16| if view.step_has_note.get(usize::from(i)).copied().unwrap_or(false) { " •" } else { "" };
                        let choice = |on: bool, text: String| egui::Button::selectable(on, text).sense(egui::Sense::CLICK);
                        if ui
                            .add(choice(view.step.is_none(), format!("Whole slide{}", dot(0))))
                            .on_hover_text("One note for every overlay step of this slide")
                            .clicked()
                        {
                            action = Some(PrepareAction::Step(None));
                        }
                        for s in 1..=view.steps {
                            if ui
                                .add(choice(view.step == Some(s), format!("Step {s}{}", dot(s))))
                                .on_hover_text(format!(
                                    "A note only for step {s} of {}; shown there instead of the slide's note",
                                    view.steps
                                ))
                                .clicked()
                            {
                                action = Some(PrepareAction::Step(Some(s)));
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    let title = match view.step {
                        Some(s) => format!("Notes for slide {} of {}, step {s} of {}", view.slide + 1, view.count, view.steps),
                        None => format!("Notes for slide {} of {}", view.slide + 1, view.count),
                    };
                    ui.label(egui::RichText::new(title).size(16.0).color(egui::Color32::WHITE));
                    ui.label(
                        egui::RichText::new(format!("(label {})  ·  Markdown  ·  PgUp / PgDn: other slide", view.label))
                            .size(13.0)
                            .color(DIM),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let colour = if view.save_failed { ERROR } else { DIM };
                        ui.label(egui::RichText::new(view.save_status).size(13.0).color(colour));
                    });
                });
                ui.add_space(4.0);
                let mut tool = None;
                ui.horizontal(|ui| {
                    let toggle = |on: bool, text: &str| egui::Button::selectable(on, text).sense(egui::Sense::CLICK);
                    if ui.add(toggle(!view.formatted, "Edit")).on_hover_text("The Markdown text").clicked() {
                        action = Some(PrepareAction::Formatted(false));
                    }
                    if ui
                        .add(toggle(view.formatted, "Formatted"))
                        .on_hover_text("The note as the presenter view shows it")
                        .clicked()
                    {
                        action = Some(PrepareAction::Formatted(true));
                    }
                    ui.separator();
                    ui.add_enabled_ui(!view.formatted, |ui| {
                        for (label, tip, t) in TOOLS {
                            let text = match t {
                                Tool::Bold => egui::RichText::new(label).strong(),
                                Tool::Italic => egui::RichText::new(label).italics(),
                                _ => egui::RichText::new(label),
                            };
                            // Not focusable: clicking keeps the keyboard in the text field.
                            let button = egui::Button::new(text).sense(egui::Sense::CLICK);
                            if ui.add(button).on_hover_text(tip).clicked() {
                                tool = Some(t);
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                let size = ui.available_size();
                if view.formatted {
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, egui::Color32::from_gray(10));
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
                    egui::ScrollArea::vertical()
                        .id_salt(("prepare_formatted", view.label, view.step))
                        .auto_shrink([false, false])
                        .show(&mut inner, |ui| {
                            if text.trim().is_empty() {
                                ui.label(egui::RichText::new("No note for this slide.").color(DIM));
                            } else {
                                super::markdown::show(ui, text, view.notes_font);
                            }
                        });
                } else {
                    let id = ui.make_persistent_id(("prepare_note", view.label, view.step));
                    if let Some(tool) = tool {
                        // Apply the button to the text at the cursor / selection the field
                        // had, then give the field its focus back with the new selection.
                        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                        let end = text.chars().count();
                        let range = state
                            .cursor
                            .char_range()
                            .map_or(end..end, |r| {
                                let r = r.as_sorted_char_range();
                                r.start.0..r.end.0
                            });
                        let new = markdown::apply(text, range, tool);
                        state
                            .cursor
                            .set_char_range(Some(CCursorRange::two(CCursor::new(new.start), CCursor::new(new.end))));
                        state.store(ui.ctx(), id);
                        changed = true;
                    }
                    // In a scroll area that follows the cursor (egui's text field scrolls
                    // its cursor into view), so long notes never go out of sight.
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    egui::ScrollArea::vertical()
                        .id_salt(("prepare_note_scroll", view.label, view.step))
                        .auto_shrink([false, false])
                        .show(&mut inner, |ui| {
                            let rows = ((rect.height() - 20.0) / (view.notes_font * 1.3)).max(3.0) as usize;
                            let edit = egui::TextEdit::multiline(text)
                                .id(id)
                                .font(egui::FontId::proportional(view.notes_font))
                                .hint_text("What to say on this slide …  (Markdown: **bold**, *italic*, - list)")
                                .desired_width(f32::INFINITY)
                                .desired_rows(rows)
                                .margin(egui::Margin::same(10));
                            let response = ui.add(edit);
                            if view.focus_note || tool.is_some() {
                                response.request_focus();
                            }
                            changed |= response.changed();
                        });
                }
            });
        if view.orphans_open && !view.orphans.is_empty() {
            let target = match view.step {
                Some(s) => format!("slide {}, step {s}", view.slide + 1),
                None => format!("slide {}", view.slide + 1),
            };
            let mut open = true;
            egui::Window::new("Orphaned notes")
                .open(&mut open)
                .collapsible(false)
                .default_width(460.0)
                .default_pos(root.ctx().content_rect().center() - egui::vec2(230.0, 200.0))
                .show(root.ctx(), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "These notes belong to slides that are no longer in the PDF. Move one to the \
                             selected slide ({target}; pick another on the left), or delete it."
                        ))
                        .color(DIM),
                    );
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        for orphan in view.orphans {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(egui::RichText::new(&orphan.heading).strong().color(egui::Color32::WHITE));
                                let preview: Vec<&str> = orphan.text.lines().take(4).collect();
                                let more = if orphan.text.lines().count() > 4 { "\n…" } else { "" };
                                ui.label(egui::RichText::new(format!("{}{more}", preview.join("\n"))).color(DIM));
                                ui.horizontal(|ui| {
                                    if view.confirm_delete == Some(orphan.index) {
                                        ui.label(egui::RichText::new("Delete this note for good?").color(ERROR));
                                        if ui.button("Delete").clicked() {
                                            action = Some(PrepareAction::Delete(Some(orphan.index)));
                                        }
                                        if ui.button("Keep").clicked() {
                                            action = Some(PrepareAction::Delete(None));
                                        }
                                    } else {
                                        if ui
                                            .button(format!("Move to {target}"))
                                            .on_hover_text("Added after that slide's note, if it has one")
                                            .clicked()
                                        {
                                            action = Some(PrepareAction::Adopt(orphan.index));
                                        }
                                        if ui.button("Delete…").clicked() {
                                            action = Some(PrepareAction::AskDelete(orphan.index));
                                        }
                                    }
                                });
                            });
                        }
                    });
                });
            if !open {
                action = Some(PrepareAction::Orphans(false));
            }
        }
    });
    (action, layout, changed)
}

/// The magnifier on the large slide: Ctrl + mouse wheel zooms around the pointer, dragging
/// moves the view, a double-click shows the whole slide. Returns the new zoom.
fn magnifier(ui: &mut egui::Ui, slide: egui::Rect, zoom: SlideZoom) -> SlideZoom {
    let mut zoom = zoom;
    let response = ui.interact(slide, ui.scope_id().with("prepare_magnifier"), egui::Sense::click_and_drag());
    if let Some(pointer) = response.hover_pos() {
        let by = ui.input(|i| i.zoom_delta());
        if (by - 1.0).abs() > f32::EPSILON {
            let at = ((pointer - slide.min) / slide.size()).to_pos2();
            zoom = zoom.zoomed(by, at);
        }
    }
    if response.dragged() && zoom.is_zoomed() {
        zoom = zoom.moved(response.drag_delta() / slide.size());
    }
    if response.double_clicked() {
        zoom = SlideZoom::default();
    }
    let dragged = response.dragged();
    let response = if zoom.is_zoomed() {
        response.on_hover_cursor(if dragged {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        })
    } else {
        response
    };
    let hovered = response.hovered() || response.contains_pointer();
    response.on_hover_text("Ctrl + mouse wheel: zoom in.  Drag: move.  Double-click: the whole slide.");
    // A small bar in the corner (while the pointer is on the slide, or zoomed in):
    // − 150 % +, for touchpads and for whoever doesn't know Ctrl + wheel.
    let bar = egui::Rect::from_min_size(slide.right_bottom() - egui::vec2(132.0, 34.0), egui::vec2(126.0, 28.0));
    let over_bar = ui.rect_contains_pointer(bar);
    if zoom.is_zoomed() || hovered || over_bar {
        ui.painter().rect_filled(bar, 6.0, egui::Color32::from_black_alpha(190));
        let third = bar.width() / 3.0;
        let cell = |k: f32| egui::Rect::from_min_size(bar.min + egui::vec2(third * k, 0.0), egui::vec2(third, bar.height()));
        let button = |text: &str| egui::Button::new(egui::RichText::new(text).size(16.0).color(egui::Color32::WHITE)).frame(false);
        let centre = egui::pos2(0.5, 0.5);
        if ui.put(cell(0.0).shrink(2.0), button("−")).on_hover_text("Zoom out").clicked() {
            zoom = zoom.zoomed(1.0 / 1.5, centre);
        }
        ui.painter().text(
            cell(1.0).center(),
            egui::Align2::CENTER_CENTER,
            format!("{:.0} %", zoom.factor * 100.0),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        if ui.put(cell(2.0).shrink(2.0), button("+")).on_hover_text("Zoom in").clicked() {
            zoom = zoom.zoomed(1.5, centre);
        }
    }
    zoom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: egui::Pos2, b: egui::Pos2) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn magnifier_zooms_around_the_pointer() {
        let whole = SlideZoom::default();
        assert!(!whole.is_zoomed());
        assert_eq!(whole.crop(), (0.0, 0.0, 1.0));
        // Zoom 2x with the pointer at the top left quarter point: that point stays put.
        let z = whole.zoomed(2.0, egui::pos2(0.25, 0.25));
        assert!(z.is_zoomed());
        let (left, top, size) = z.crop();
        assert!((size - 0.5).abs() < 1e-6);
        assert!(close(egui::pos2(left + 0.25 * size, top + 0.25 * size), egui::pos2(0.25, 0.25)));
        // Never past the edges or the limits.
        let corner = whole.zoomed(2.0, egui::pos2(0.0, 0.0));
        assert_eq!(corner.crop().0, 0.0);
        assert_eq!(whole.zoomed(100.0, egui::pos2(0.5, 0.5)).factor, SlideZoom::MAX);
        assert_eq!(z.zoomed(0.01, egui::pos2(0.5, 0.5)), SlideZoom { factor: 1.0, center: egui::pos2(0.5, 0.5) });
    }

    #[test]
    fn magnifier_moves_with_the_mouse() {
        let z = SlideZoom::default().zoomed(2.0, egui::pos2(0.5, 0.5));
        // Dragging right by a quarter of the view shows more of the left.
        let moved = z.moved(egui::vec2(0.25, 0.0));
        assert!(close(moved.center, egui::pos2(0.375, 0.5)));
        // Not past the edge.
        let far = z.moved(egui::vec2(5.0, -5.0));
        assert!(close(far.center, egui::pos2(0.25, 0.75)));
        // Whole slide: nothing to move.
        assert_eq!(SlideZoom::default().moved(egui::vec2(0.3, 0.3)), SlideZoom::default());
    }
}
