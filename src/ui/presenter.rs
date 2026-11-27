//! Presenter view layout during a talk (plan.md §7):
//!
//! ```text
//! │ File  Go  Screens  View  Timer  Help           │  (can be hidden: Ctrl+M)
//! ┌──────────────────────────────┬────────────────┐
//! │  current slide (large)       │ NEXT           │
//! │                              ├────────────────┤
//! │        ◀ [ 7 ] / 32 ▶        │ NOTES          │
//! ├──────────────────────────────┴────────────────┤
//! │ BLACK  FROZEN on 4               12:34  14:05 ✕ │
//! └───────────────────────────────────────────────┘
//! ```
//!
//! egui lays out the panels; the slides themselves are drawn by the slide pass underneath,
//! into the rectangles returned in [`Layout`] (so they are rendered at their exact pixel
//! size and stay sharp). The panels over the slides are therefore transparent.

use crate::gpu::slide_pass::PixelRect;
use crate::input::Action;
use crate::state::{TimerState, Urgency};
use crate::ui::menu::{self, MenuChoice, MenuView};

/// A request from the presenter view's buttons or a click on the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Previous,
    Next,
    /// Close the presentation and go back to the start screen.
    Close,
    /// The timer was clicked (pause / continue / start).
    Timer,
    /// A page number was entered in the page field (0-based).
    GoTo(u16),
    /// A menu item (or the "Menu" button while the menu bar is hidden).
    Do(Action),
    /// The notes panel's pencil (`true`) or "Done" (`false`) button.
    EditNotes(bool),
    /// The lock on the notes panel during a real talk was clicked.
    UnlockNotes,
}

/// Editing the note in the notes panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesEdit {
    /// A real talk: the notes can't be changed; a click on the lock allows editing.
    Locked,
    /// Not editing: a pencil button starts.
    Off,
    /// The note is a text field; `focus` puts the cursor into it this frame.
    On { focus: bool },
}

/// What the presenter view shows.
pub struct View<'a> {
    /// Current page (0-based) and page count.
    pub current: u16,
    pub count: u16,
    /// "Slide 7/24 (2/3)" for decks with overlays.
    pub slide_counter: Option<&'a str>,
    /// The "Next" preview shows the next logical slide (fully built), not the next page.
    pub next_is_slide: bool,
    /// Height / width of the notes half of the current page (Beamer notes), if any.
    pub notes_aspect: Option<f32>,
    /// The current slide's note from the notes file (Markdown, drawn formatted).
    pub note: Option<&'a str>,
    /// Shown in the notes panel when there is neither a note nor Beamer notes.
    pub no_notes: &'a str,
    /// Notes text size (points).
    pub notes_font: f32,
    /// The edit button and whether the note is a text field.
    pub notes_edit: NotesEdit,
    /// Which note is edited (label and step), to keep each note's cursor apart.
    pub note_key: (&'a str, Option<u16>),
    /// Height / width of the current and the next page, for the size of the slide areas.
    pub current_aspect: Option<f32>,
    pub next_aspect: Option<f32>,
    /// "BLACK" / "WHITE" while the audience doesn't see the slide.
    pub cover: Option<&'a str>,
    /// The page the audience is frozen on (F).
    pub frozen_on: Option<u16>,
    /// A page number being typed (number + Enter).
    pub jump: Option<&'a str>,
    /// Elapsed talk time ("12:34"), or the time left when a talk length is set, and
    /// whether the timer runs.
    pub timer: &'a str,
    pub timer_state: TimerState,
    /// Set when the talk has a length (countdown).
    pub talk: Option<Talk<'a>>,
    /// Wall clock ("14:05").
    pub clock: &'a str,
    /// The menu bar, or `None` while it is hidden.
    pub menu: Option<MenuView<'a>>,
    /// Rehearsal: no beamer (a tag instead of "Audience sees this page").
    pub rehearsal: bool,
    /// The most of the side panel's height the Next preview takes (dragged, saved).
    pub next_share: f32,
}

/// A talk with a set length: how urgent the countdown is, and the times for its tooltip.
pub struct Talk<'a> {
    pub urgency: Urgency,
    pub elapsed: &'a str,
    pub length: &'a str,
}

const YELLOW: egui::Color32 = egui::Color32::from_rgb(0xf5, 0xd5, 0x40);
const RED: egui::Color32 = egui::Color32::from_rgb(0xf0, 0x50, 0x48);

/// The render overlay (Ctrl+D): small monospace text in the bottom left, above the status
/// bar, on top of everything.
pub fn debug_overlay(ctx: &egui::Context, text: &str) {
    egui::Area::new(egui::Id::unique("render_overlay"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(10.0, -52.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.label(
                    egui::RichText::new(text)
                        .monospace()
                        .size(12.0)
                        .color(egui::Color32::from_gray(220)),
                );
            });
        });
}

/// Where the slides go, in points (egui's logical pixels).
pub struct Layout {
    pub current: egui::Rect,
    pub next: Option<egui::Rect>,
    /// Where the Beamer notes image goes.
    pub notes: Option<egui::Rect>,
    /// The note's text was edited this frame.
    pub note_changed: bool,
    /// `View::next_share`, changed while the line between Next and Notes is dragged.
    pub next_share: f32,
}

/// Default and range of `View::next_share` (half the side panel, as before step 55).
pub const DEFAULT_NEXT_SHARE: f32 = 0.5;
pub const NEXT_SHARE_RANGE: std::ops::RangeInclusive<f32> = 0.1..=0.8;

/// The button next to "NOTES": lock (real talk), pencil, or "Done". Not focusable, so
/// typing goes on in the note after a click.
fn edit_button(ui: &mut egui::Ui, edit: NotesEdit) -> Option<Nav> {
    // The icons are drawn: egui's built-in fonts have no pencil or lock (only with its
    // emoji fonts, ~740 KB more).
    let (text, hint, nav) = match edit {
        NotesEdit::Locked => (
            "Locked",
            "Notes can't be changed during a talk, so no key press changes them. Click to allow editing.",
            Nav::UnlockNotes,
        ),
        NotesEdit::Off => (
            "Edit",
            "Edit this page's note (saved automatically; Page Up / Down still turn pages)",
            Nav::EditNotes(true),
        ),
        NotesEdit::On { .. } => ("Done", "Stop editing; the keys turn pages again", Nav::EditNotes(false)),
    };
    let icon = !matches!(edit, NotesEdit::On { .. });
    let label = if icon { format!("     {text}") } else { text.to_owned() };
    let response = ui
        .add(egui::Button::new(egui::RichText::new(label).size(13.0)).sense(egui::Sense::CLICK))
        .on_hover_text(hint);
    if icon {
        let color = ui.style().interact(&response).text_color();
        let c = egui::pos2(response.rect.left() + 13.0, response.rect.center().y);
        let painter = ui.painter();
        if edit == NotesEdit::Locked {
            // Body and shackle.
            painter.rect_filled(egui::Rect::from_center_size(c + egui::vec2(0.0, 2.5), egui::vec2(10.0, 7.0)), 1.5, color);
            let shackle: Vec<egui::Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                    c + egui::vec2(3.2 * a.cos(), -1.5 + 3.2 * a.sin())
                })
                .collect();
            let mut points = vec![c + egui::vec2(-3.2, 0.0)];
            points.extend(shackle);
            points.push(c + egui::vec2(3.2, 0.0));
            painter.add(egui::Shape::line(points, egui::Stroke::new(1.6, color)));
        } else {
            // A pencil, tip at the bottom left.
            let along = egui::vec2(1.0, -1.0).normalized();
            let tip = c + egui::vec2(-5.5, 5.5);
            let start = tip + along * 3.5;
            painter.line_segment([start, tip + along * 14.0], egui::Stroke::new(3.2, color));
            let side = egui::vec2(along.y, -along.x) * 1.6;
            painter.add(egui::Shape::convex_polygon(
                vec![tip, start + side, start - side],
                color,
                egui::Stroke::NONE,
            ));
        }
    }
    response.clicked().then_some(nav)
}

/// Status bar height in points.
const STATUS_HEIGHT: f32 = 40.0;
const STATUS_FILL: egui::Color32 = egui::Color32::from_gray(crate::ui::theme::BACKGROUND_GREY);
const LABEL: egui::Color32 = egui::Color32::from_gray(150);
/// Height of the ◀ page ▶ row under the current slide, and its gap to the slide.
const NAV_HEIGHT: f32 = 34.0;
const NAV_GAP: f32 = 8.0;
const AMBER: egui::Color32 = egui::Color32::from_rgb(0xf0, 0xb4, 0x40);

/// Draws the presenter view. Returns the clicked button (if any) and where the slides go.
/// `text` is the note being edited (used while `view.notes_edit` is `On`).
pub fn show(ctx: &egui::Context, view: &View, text: &mut String) -> (Option<Nav>, Layout) {
    let mut clicked = None;
    let mut layout = Layout {
        current: egui::Rect::NOTHING,
        next: None,
        notes: None,
        note_changed: false,
        next_share: view.next_share,
    };
    ctx.root_ui(|root| {
        let total_width = root.available_width();

        if let Some(menu_view) = &view.menu {
            egui::Panel::top("presenter_menu")
                .frame(
                    egui::Frame::new()
                        .fill(STATUS_FILL)
                        .inner_margin(egui::Margin::symmetric(8, 3)),
                )
                .show(root, |ui| match menu::bar(ui, menu_view) {
                    Some(MenuChoice::Do(action)) => clicked = Some(Nav::Do(action)),
                    Some(MenuChoice::FocusPageField) => {
                        ctx.memory_mut(|m| m.request_focus(page_field_id()));
                    }
                    None => {}
                });
        }

        egui::Panel::bottom("presenter_status")
            .exact_size(STATUS_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(STATUS_FILL)
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(root, |ui| {
                if let Some(nav) = status_bar(ui, view) {
                    clicked = Some(nav);
                }
            });

        // The side panel keeps its share of the window width (egui's own resizing would
        // keep its width in points, so a smaller window would squeeze the current slide).
        let fraction_id = egui::Id::unique("presenter_side_fraction");
        let fraction: f32 = ctx.data(|d| d.get_temp(fraction_id)).unwrap_or(SIDE_FRACTION);
        let side_width = side_width(total_width, fraction);
        let side = egui::Panel::right("presenter_side")
            .resizable(false)
            .exact_size(side_width)
            .frame(egui::Frame::new().inner_margin(12))
            .show(root, |ui| {
                let title = if view.next_is_slide { "NEXT SLIDE" } else { "NEXT" };
                ui.label(egui::RichText::new(title).size(13.0).strong().color(LABEL))
                    .on_hover_text("View ▸ Next preview: next page or the whole next slide");
                ui.add_space(4.0);
                let width = ui.available_width();
                let aspect = view.next_aspect.unwrap_or(9.0 / 16.0);
                let (top, room) = (ui.cursor().top(), ui.available_height().max(1.0));
                let height = (width * aspect).min(room * view.next_share).max(1.0);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                if view.next_aspect.is_some() {
                    layout.next = Some(rect);
                } else {
                    ui.painter().rect_stroke(
                        rect,
                        4.0,
                        egui::Stroke::new(1.0, egui::Color32::from_gray(60)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "End of presentation",
                        egui::FontId::proportional(16.0),
                        LABEL,
                    );
                }

                // The line between Next and Notes: drag for a smaller preview and more
                // room for the notes (or back). The preview never grows past the panel's
                // width, so the drag stops there.
                let handle = egui::Rect::from_min_size(
                    egui::pos2(rect.left(), rect.bottom() + 2.0),
                    egui::vec2(width, 10.0),
                );
                let drag = ui
                    .interact(handle, ui.scope_id().with("next_notes_split"), egui::Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::ResizeVertical)
                    .on_hover_text("Drag: a smaller Next preview and more room for the notes");
                if drag.dragged()
                    && let Some(pointer) = drag.interact_pointer_pos()
                {
                    let most = (width * aspect / room).clamp(*NEXT_SHARE_RANGE.start(), *NEXT_SHARE_RANGE.end());
                    layout.next_share = ((pointer.y - top) / room).clamp(*NEXT_SHARE_RANGE.start(), most);
                }
                let line = if drag.hovered() || drag.dragged() { 140 } else { 60 };
                ui.painter().hline(
                    handle.x_range().shrink(width * 0.3),
                    handle.center().y,
                    egui::Stroke::new(2.0, egui::Color32::from_gray(line)),
                );
                ui.add_space(14.0);
                let editing = matches!(view.notes_edit, NotesEdit::On { .. });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("NOTES").size(13.0).strong().color(LABEL));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(nav) = edit_button(ui, view.notes_edit) {
                            clicked = Some(nav);
                        }
                    });
                });
                ui.add_space(4.0);
                if let Some(aspect) = view.notes_aspect {
                    // The notes half of the page, as wide as the panel (top-aligned); with a
                    // note from the notes file as well, the image leaves it at least half.
                    let width = ui.available_width();
                    let limit = if view.note.is_some() || editing { 0.5 } else { 1.0 };
                    let height = (width * aspect).min(ui.available_height() * limit).max(1.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                    layout.notes = Some(rect);
                    if view.note.is_none() && !editing {
                        return;
                    }
                    ui.add_space(8.0);
                }
                let notes = egui::Rect::from_min_size(ui.cursor().min, ui.available_size());
                ui.painter()
                    .rect_filled(notes, 6.0, egui::Color32::from_gray(35));
                let inner = notes.shrink(12.0);
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| match view.note {
                    _ if editing => {
                        // The text field fills the panel (it grows and scrolls with longer notes).
                        let rows = ((ui.available_height() - 12.0) / (view.notes_font * 1.3)).max(3.0) as usize;
                        egui::ScrollArea::vertical()
                            .id_salt("notes_edit")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let id = ui.make_persistent_id(("talk_note", view.note_key));
                                let edit = egui::TextEdit::multiline(text)
                                    .id(id)
                                    .font(egui::FontId::proportional(view.notes_font))
                                    .hint_text("What to say on this page …  (Markdown)")
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(rows);
                                let response = ui.add(edit);
                                if view.notes_edit == (NotesEdit::On { focus: true }) {
                                    response.request_focus();
                                }
                                layout.note_changed = response.changed();
                            });
                    }
                    Some(note) => {
                        egui::ScrollArea::vertical()
                            .id_salt("notes_text")
                            .auto_shrink([false, false])
                            .show(ui, |ui| super::markdown::show(ui, note, view.notes_font));
                    }
                    None => {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(view.no_notes)
                                    .size(15.0)
                                    .color(egui::Color32::from_gray(110)),
                            )
                            .wrap(),
                        );
                    }
                });
            })
            .response
            .rect;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(12))
            .show(root, |ui| {
                let (slide, row) = current_areas(
                    ui.available_rect_before_wrap(),
                    view.current_aspect.unwrap_or(9.0 / 16.0),
                );
                layout.current = slide;
                // A click on the current slide turns the page, as on the beamer.
                if ui
                    .interact(slide, ui.scope_id().with("current_slide"), egui::Sense::click())
                    .clicked()
                {
                    clicked = Some(Nav::Next);
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(row)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        if let Some(nav) = page_controls(ui, view) {
                            clicked = Some(nav);
                        }
                    },
                );
            });

        // Drag handle on the side panel's left edge (added last, so it wins over the
        // click area of the current slide).
        let handle = egui::Rect::from_min_max(
            egui::pos2(side.left() - 4.0, side.top()),
            egui::pos2(side.left() + 4.0, side.bottom()),
        );
        let response = root.interact(handle, fraction_id.with("handle"), egui::Sense::drag());
        if response.hovered() || response.dragged() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
            && total_width > 0.0
        {
            let fraction = ((side.right() - pointer.x) / total_width).clamp(0.15, 0.6);
            ctx.data_mut(|d| d.insert_temp(fraction_id, fraction));
        }
    });
    (clicked, layout)
}

/// Default share of the window width for the next/notes panel.
const SIDE_FRACTION: f32 = 0.36;

/// Width of the next/notes panel: `fraction` of the window, at least 200 points (but never
/// more than half a narrow window) and at most 60 %.
fn side_width(total: f32, fraction: f32) -> f32 {
    let min = 200.0_f32.min(total * 0.5);
    (total * fraction).clamp(min, (total * 0.6).max(min))
}

/// The status bar: what the audience sees on the left; timer, clock and ✕ on the right.
fn status_bar(ui: &mut egui::Ui, view: &View) -> Option<Nav> {
    let mut clicked = None;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if view.menu.is_none() {
            let menu = egui::Button::new(egui::RichText::new("Menu").color(LABEL)).frame(false);
            if ui
                .add(menu)
                .on_hover_text("Show the menu bar (Ctrl+M)")
                .clicked()
            {
                clicked = Some(Nav::Do(Action::ToggleMenuBar));
            }
            ui.add_space(8.0);
        }
        if let Some(cover) = view.cover {
            let (fill, text) = if cover == "WHITE" {
                (egui::Color32::WHITE, egui::Color32::BLACK)
            } else {
                (egui::Color32::BLACK, egui::Color32::WHITE)
            };
            tag(ui, cover, fill, text)
                .on_hover_text("The audience sees a blank screen (B / W to show the slide)");
        }
        if let Some(page) = view.frozen_on {
            tag(
                ui,
                &format!("FROZEN on {}", page + 1),
                egui::Color32::from_rgb(0x5a, 0x40, 0x0c),
                egui::Color32::WHITE,
            )
            .on_hover_text("The audience keeps seeing this page (F to unfreeze)");
        }
        if view.rehearsal {
            tag(ui, "REHEARSAL", egui::Color32::from_rgb(0x2d, 0x4a, 0x7a), egui::Color32::WHITE)
                .on_hover_text("No beamer: the slides are only shown here (Screens ▸ Slides in a window)");
        } else if view.cover.is_none() && view.frozen_on.is_none() {
            ui.label(egui::RichText::new("Audience sees this page").color(LABEL));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if close_button(ui)
                .on_hover_text("Close presentation (Ctrl+W)")
                .clicked()
            {
                clicked = Some(Nav::Close);
            }
            if crate::ui::settings::gear_button(ui)
                .on_hover_text("Settings (Ctrl+,)")
                .clicked()
            {
                clicked = Some(Nav::Do(Action::Settings));
            }
            ui.add_space(12.0);
            ui.label(egui::RichText::new(view.clock).size(20.0).color(egui::Color32::from_gray(200)))
                .on_hover_text("Time of day");
            ui.add_space(20.0);
            let (mut color, hint) = match view.timer_state {
                TimerState::NotStarted => (
                    egui::Color32::from_gray(130),
                    "Starts with the first page change. Click or T to start now.",
                ),
                TimerState::Running => (
                    egui::Color32::WHITE,
                    "Click or P to pause, R to reset.",
                ),
                TimerState::Paused => (
                    AMBER,
                    "Paused. Click or P to continue, R to reset.",
                ),
            };
            let mut hint = hint.to_owned();
            if let Some(talk) = &view.talk {
                if view.timer_state == TimerState::Running {
                    color = match talk.urgency {
                        Urgency::Normal => egui::Color32::WHITE,
                        Urgency::Soon => YELLOW,
                        Urgency::Last | Urgency::Over => RED,
                    };
                }
                let (word, what) = if talk.urgency == Urgency::Over {
                    ("over", "over time")
                } else {
                    ("left", "left")
                };
                ui.label(egui::RichText::new(word).size(14.0).color(color));
                hint = format!(
                    "Time {what} of a {} talk ({} elapsed). Timer menu: change the length.\n{hint}",
                    talk.length, talk.elapsed
                );
            } else if view.timer_state != TimerState::NotStarted {
                hint = format!("Time since the talk started. {hint}");
            }
            let timer = egui::Button::new(
                egui::RichText::new(view.timer).size(20.0).strong().color(color),
            )
            .frame(false);
            if ui.add(timer).on_hover_text(hint).clicked() {
                clicked = Some(Nav::Timer);
            }
            if view.timer_state == TimerState::Paused {
                ui.label(egui::RichText::new("paused").color(color));
            }
        });
    });
    clicked
}

/// Splits the central area into the current slide (fitted to the page's `aspect`, height /
/// width) and the ◀ page ▶ row right under it; both centred together.
fn current_areas(area: egui::Rect, aspect: f32) -> (egui::Rect, egui::Rect) {
    let room = (area.height() - NAV_HEIGHT - NAV_GAP).max(1.0);
    let (mut width, mut height) = (area.width().max(1.0), area.width().max(1.0) * aspect);
    if height > room {
        height = room;
        width = room / aspect.max(0.01);
    }
    let top = area.top() + (area.height() - height - NAV_GAP - NAV_HEIGHT).max(0.0) / 2.0;
    let slide = egui::Rect::from_min_size(
        egui::pos2(area.center().x - width / 2.0, top),
        egui::vec2(width, height),
    );
    let row = egui::Rect::from_min_size(
        egui::pos2(area.left(), slide.bottom() + NAV_GAP),
        egui::vec2(area.width(), NAV_HEIGHT),
    );
    (slide, row)
}

/// ◀ [page] / N ▶ under the current slide. The page field takes a number + Enter;
/// a number typed without the field (digits + Enter) shows in it in amber.
fn page_controls(ui: &mut egui::Ui, view: &View) -> Option<Nav> {
    let mut clicked = None;
    let field_id = page_field_id();
    let font = egui::FontId::proportional(18.0);
    let count_text = format!("/ {}", view.count);
    let count_width = ui
        .painter()
        .layout_no_wrap(count_text.clone(), font.clone(), egui::Color32::WHITE)
        .size()
        .x;
    let field_width = 56.0;
    let spacing = 6.0;
    let counter_font = egui::FontId::proportional(15.0);
    // Centred without the slide counter, which hangs off to the right.
    let total = 28.0 * 2.0 + field_width + count_width + spacing * 4.0;
    ui.spacing_mut().item_spacing.x = spacing;
    ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));

    if arrow_button(ui, Nav::Previous, view.current > 0)
        .on_hover_text("Previous page (Left, Page Up)")
        .clicked()
    {
        clicked = Some(Nav::Previous);
    }

    let focused = ui.memory(|m| m.has_focus(field_id));
    let buffer_id = field_id.with("text");
    let mut text = if focused {
        ui.data(|d| d.get_temp::<String>(buffer_id)).unwrap_or_default()
    } else {
        view.jump.map_or_else(|| (view.current + 1).to_string(), str::to_owned)
    };
    let color = if !focused && view.jump.is_some() {
        AMBER
    } else {
        egui::Color32::WHITE
    };
    let output = egui::TextEdit::singleline(&mut text)
        .id(field_id)
        .font(font.clone())
        .text_color(color)
        .desired_width(field_width - 8.0)
        .align(egui::Align2::CENTER_CENTER)
        .char_limit(5)
        .show(ui);
    text.retain(|c| c.is_ascii_digit());
    let response = output.response.response.clone().on_hover_text("Type a page number and press Enter");
    if response.gained_focus() {
        // Typing replaces the number instead of adding to it.
        let mut state = output.state;
        state
            .cursor
            .set_char_range(Some(egui::text_selection::CCursorRange::select_all_str(&text)));
        state.store(ui.ctx(), field_id);
    }
    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if let Ok(n) = text.parse::<u32>() {
            clicked = Some(Nav::GoTo(n.saturating_sub(1).min(u32::from(u16::MAX)) as u16));
        }
    } else if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(buffer_id, text));
    }

    ui.label(egui::RichText::new(count_text).font(font).color(egui::Color32::WHITE));
    if arrow_button(ui, Nav::Next, view.current + 1 < view.count)
        .on_hover_text("Next page (Right, Page Down, Space, click on the slide)")
        .clicked()
    {
        clicked = Some(Nav::Next);
    }
    if let Some(text) = view.slide_counter {
        ui.add_space(16.0);
        ui.label(egui::RichText::new(text).font(counter_font).color(LABEL))
            .on_hover_text("Logical slide (overlay step). Shift+→ / Shift+← skip the overlays.");
    }
    clicked
}

/// The page field under the current slide (the menu's "Go to page…" focuses it).
fn page_field_id() -> egui::Id {
    egui::Id::unique("presenter_page_field")
}

/// A small coloured label in the status bar.
fn tag(ui: &mut egui::Ui, text: &str, fill: egui::Color32, color: egui::Color32) -> egui::Response {
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(150)))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).strong().color(color));
        })
        .response
}

/// Converts a rectangle in points to whole physical pixels inside a `size` window.
/// `None` if nothing of it is left.
pub fn to_pixels(rect: egui::Rect, pixels_per_point: f32, size: (u32, u32)) -> Option<PixelRect> {
    let clamp = |v: f32, max: u32| (v * pixels_per_point).round().clamp(0.0, max as f32) as u32;
    let (x0, y0) = (clamp(rect.min.x, size.0), clamp(rect.min.y, size.1));
    let (x1, y1) = (clamp(rect.max.x, size.0), clamp(rect.max.y, size.1));
    (x1 > x0 && y1 > y0).then(|| PixelRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// A triangle button, painted directly so it doesn't depend on font coverage
/// (egui's bundled fonts have no ◀ ▶ glyphs).
fn arrow_button(ui: &mut egui::Ui, direction: Nav, enabled: bool) -> egui::Response {
    let size = egui::vec2(28.0, 28.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if enabled && response.hovered() {
            painter.rect_filled(rect, 6.0, egui::Color32::from_white_alpha(40));
        }
        let color = if enabled {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_gray(90)
        };
        let c = rect.center();
        let (w, h) = (6.0, 8.0);
        let points = match direction {
            Nav::Previous => vec![
                egui::pos2(c.x + w, c.y - h),
                egui::pos2(c.x + w, c.y + h),
                egui::pos2(c.x - w, c.y),
            ],
            _ => vec![
                egui::pos2(c.x - w, c.y - h),
                egui::pos2(c.x - w, c.y + h),
                egui::pos2(c.x + w, c.y),
            ],
        };
        painter.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    }
    response
}

/// A painted ✕ button (same reason as `arrow_button`).
fn close_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, 6.0, egui::Color32::from_rgba_unmultiplied(220, 60, 60, 90));
        }
        let c = rect.center();
        let d = 6.0;
        let stroke = egui::Stroke::new(2.0, egui::Color32::WHITE);
        painter.line_segment([egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)], stroke);
        painter.line_segment([egui::pos2(c.x - d, c.y + d), egui::pos2(c.x + d, c.y - d)], stroke);
    }
    response
}

/// An amber notice at the top of the presenter view (e.g. "beamer disconnected").
pub fn notice(ctx: &egui::Context, text: &str) {
    egui::Area::new(egui::Id::unique("presenter_notice"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 16.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(0x5a, 0x40, 0x0c))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(0xf0, 0xb4, 0x40)))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(text).size(16.0).color(egui::Color32::WHITE));
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_panel_scales_with_the_window() {
        assert!((side_width(1920.0, SIDE_FRACTION) - 691.2).abs() < 0.01);
        assert!((side_width(900.0, SIDE_FRACTION) - 324.0).abs() < 0.01);
        // Minimum 200, but at most half of a very narrow window.
        assert!((side_width(500.0, SIDE_FRACTION) - 200.0).abs() < 0.01);
        assert!((side_width(300.0, SIDE_FRACTION) - 150.0).abs() < 0.01);
        // Maximum 60 %.
        assert!((side_width(1000.0, 0.9) - 600.0).abs() < 0.01);
    }

    #[test]
    fn current_slide_and_page_row_fit_together() {
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 1000.0));
        // A wide slide fills the width; slide and row are centred vertically together.
        let (slide, row) = current_areas(area, 0.5625);
        assert!((slide.width() - 1000.0).abs() < 0.01);
        assert!((slide.height() - 562.5).abs() < 0.01);
        assert!((row.top() - slide.bottom() - NAV_GAP).abs() < 0.01);
        assert!(((slide.top() - area.top()) - (area.bottom() - row.bottom())).abs() < 0.01);
        // A tall slide is limited by the height (room left for the row) and centred.
        let (slide, row) = current_areas(area, 2.0);
        assert!((slide.height() - (1000.0 - NAV_HEIGHT - NAV_GAP)).abs() < 0.01);
        assert!((slide.center().x - 500.0).abs() < 0.01);
        assert!((row.bottom() - 1000.0).abs() < 0.01);
    }

    #[test]
    fn points_to_pixels() {
        let r = egui::Rect::from_min_max(egui::pos2(12.0, 12.0), egui::pos2(612.3, 400.0));
        assert_eq!(
            to_pixels(r, 1.5, (2000, 2000)),
            Some(PixelRect { x: 18, y: 18, width: 900, height: 582 })
        );
        // Clamped to the window.
        let r = egui::Rect::from_min_max(egui::pos2(-10.0, 0.0), egui::pos2(5000.0, 50.0));
        assert_eq!(
            to_pixels(r, 1.0, (800, 600)),
            Some(PixelRect { x: 0, y: 0, width: 800, height: 50 })
        );
        // Nothing left.
        assert_eq!(to_pixels(egui::Rect::NOTHING, 1.0, (800, 600)), None);
        let r = egui::Rect::from_min_max(egui::pos2(900.0, 0.0), egui::pos2(950.0, 50.0));
        assert_eq!(to_pixels(r, 1.0, (800, 600)), None);
    }
}
