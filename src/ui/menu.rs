//! Menu bar of the presenter view (plan.md §7): every key binding is also a menu item, so
//! everything can be done without remembering keys. Items that come in later steps are
//! shown greyed out with a note.

use crate::input::Action;
use crate::monitors::MonitorInfo;
use crate::state::{Cover, TimerState};

/// What the menus need to show ticks and enabled states.
pub struct MenuView<'a> {
    pub current: u16,
    pub count: u16,
    pub cover: Cover,
    pub frozen: bool,
    pub timer_state: TimerState,
    pub monitors: &'a [MonitorInfo],
    /// Monitor indices of the beamer window and the presenter window.
    pub audience: Option<usize>,
    pub presenter: Option<usize>,
    /// Recently opened PDFs (full paths), newest first.
    pub recent: &'a [String],
    /// Rehearsal (no beamer), and whether the slides are shown in a window meanwhile.
    pub rehearsal: bool,
    pub slides_window: bool,
    /// The render overlay is shown.
    pub debug: bool,
    /// The "Next" preview shows the next logical slide instead of the next page.
    pub next_is_slide: bool,
}

/// A menu item that was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuChoice {
    Do(Action),
    /// "Go to page…": put the cursor into the page field.
    FocusPageField,
}

/// Draws the menu bar into `ui` (a top panel). Returns the chosen item, if any.
pub fn bar(ui: &mut egui::Ui, view: &MenuView) -> Option<MenuChoice> {
    let mut chosen = None;
    let not_first = view.current > 0;
    let not_last = view.current + 1 < view.count;

    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| {
            if item(ui, "Open PDF…", "Ctrl+O") {
                chosen = Some(MenuChoice::Do(Action::OpenFile));
            }
            if view.rehearsal {
                if item(ui, "Edit notes…", "") {
                    chosen = Some(MenuChoice::Do(Action::EditNotes));
                }
            } else {
                later(
                    ui,
                    "Edit notes…",
                    "",
                    "Notes are locked during a talk. Edit them from the start screen or in a rehearsal.",
                );
            }
            if view.recent.is_empty() {
                later(ui, "Recent files", "", "No PDFs opened yet.");
            } else {
                ui.menu_button("Recent files", |ui| {
                    for (k, path) in view.recent.iter().enumerate() {
                        let name = std::path::Path::new(path)
                            .file_name()
                            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                        if ui.button(name).on_hover_text(path).clicked() {
                            chosen = Some(MenuChoice::Do(Action::OpenRecent(
                                u8::try_from(k).unwrap_or(u8::MAX),
                            )));
                        }
                    }
                });
            }
            if item(ui, "Reload PDF", "") {
                chosen = Some(MenuChoice::Do(Action::Reload));
            }
            ui.separator();
            let close = if view.rehearsal { "End rehearsal…" } else { "End talk…" };
            if item(ui, close, "Esc, Ctrl+W") {
                chosen = Some(MenuChoice::Do(Action::ClosePresentation));
            }
            if item(ui, "Quit…", "Q, Ctrl+Q") {
                chosen = Some(MenuChoice::Do(Action::Quit));
            }
        });

        ui.menu_button("Go", |ui| {
            if item_enabled(ui, not_last, "Next page", "→, Space, PgDn") {
                chosen = Some(MenuChoice::Do(Action::NextPage));
            }
            if item_enabled(ui, not_first, "Previous page", "←, Backspace, PgUp") {
                chosen = Some(MenuChoice::Do(Action::PreviousPage));
            }
            if item_enabled(ui, not_last, "Next slide", "Shift+→, Ctrl+→") {
                chosen = Some(MenuChoice::Do(Action::NextSlide));
            }
            if item_enabled(ui, not_first, "Previous slide", "Shift+←, Ctrl+←") {
                chosen = Some(MenuChoice::Do(Action::PreviousSlide));
            }
            ui.separator();
            if item_enabled(ui, not_first, "First page", "Home, F5") {
                chosen = Some(MenuChoice::Do(Action::FirstPage));
            }
            if item_enabled(ui, not_last, "Last page", "End") {
                chosen = Some(MenuChoice::Do(Action::LastPage));
            }
            if item(ui, "Go to page…", "number + Enter") {
                chosen = Some(MenuChoice::FocusPageField);
            }
        });

        ui.menu_button("Screens", |ui| {
            if view.rehearsal {
                if check(ui, view.slides_window, "Slides in a window", "") {
                    chosen = Some(MenuChoice::Do(Action::SlidesWindow));
                }
                ui.separator();
            }
            let two = view.monitors.len() > 1 && !view.rehearsal;
            if item_enabled(ui, two, "Swap screens", "S") {
                chosen = Some(MenuChoice::Do(Action::SwapScreens));
            }
            if item_enabled(ui, two, "Slides to the next screen", "M") {
                chosen = Some(MenuChoice::Do(Action::NextMonitor));
            }
            ui.add_enabled_ui(!view.rehearsal, |ui| ui.menu_button("Slides on screen", |ui| {
                for (k, m) in view.monitors.iter().enumerate() {
                    let mut text = format!("{}: {}  ({}×{})", k + 1, m.name, m.size.0, m.size.1);
                    if view.presenter == Some(k) && view.audience != Some(k) {
                        text.push_str("  — presenter");
                    }
                    let selected = view.audience == Some(k);
                    if ui.add(egui::Button::selectable(selected, text)).clicked() && !selected {
                        chosen = Some(MenuChoice::Do(Action::AudienceTo(
                            u8::try_from(k).unwrap_or(u8::MAX),
                        )));
                    }
                }
            }));
            ui.separator();
            if check(ui, view.cover == Cover::Black, "Black screen", "B, .") {
                chosen = Some(MenuChoice::Do(Action::Black));
            }
            if check(ui, view.cover == Cover::White, "White screen", "W, ,") {
                chosen = Some(MenuChoice::Do(Action::White));
            }
            if check(ui, view.frozen, "Freeze slides", "F") {
                chosen = Some(MenuChoice::Do(Action::Freeze));
            }
        });

        ui.menu_button("View", |ui| {
            if item(ui, "Notes bigger", "+") {
                chosen = Some(MenuChoice::Do(Action::NotesBigger));
            }
            if item(ui, "Notes smaller", "-") {
                chosen = Some(MenuChoice::Do(Action::NotesSmaller));
            }
            ui.separator();
            if check(ui, view.next_is_slide, "Next preview: whole next slide", "") {
                chosen = Some(MenuChoice::Do(Action::NextPreviewMode));
            }
            ui.separator();
            if item(ui, "Hide menu bar", "Ctrl+M") {
                chosen = Some(MenuChoice::Do(Action::ToggleMenuBar));
            }
            if check(ui, view.debug, "Render overlay", "Ctrl+D") {
                chosen = Some(MenuChoice::Do(Action::DebugOverlay));
            }
            ui.separator();
            if item(ui, "Settings…", "Ctrl+,") {
                chosen = Some(MenuChoice::Do(Action::Settings));
            }
        });

        ui.menu_button("Timer", |ui| {
            if item_enabled(ui, view.timer_state != TimerState::Running, "Start", "T") {
                chosen = Some(MenuChoice::Do(Action::TimerStart));
            }
            let pause = if view.timer_state == TimerState::Paused {
                "Continue"
            } else {
                "Pause"
            };
            if item(ui, pause, "P, click on the timer") {
                chosen = Some(MenuChoice::Do(Action::TimerPause));
            }
            if item(ui, "Reset", "R") {
                chosen = Some(MenuChoice::Do(Action::TimerReset));
            }
            ui.separator();
            if item(ui, "Talk length…", "") {
                chosen = Some(MenuChoice::Do(Action::TalkLength));
            }
        });

        ui.menu_button("Help", |ui| {
            if item(ui, "Key bindings", "F1") {
                chosen = Some(MenuChoice::Do(Action::KeyHelp));
            }
        });
    });
    chosen
}

/// A menu item with its key on the right. Returns `true` when clicked.
fn item(ui: &mut egui::Ui, text: &str, keys: &str) -> bool {
    item_enabled(ui, true, text, keys)
}

fn item_enabled(ui: &mut egui::Ui, enabled: bool, text: &str, keys: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(shortcut(keys)))
        .clicked()
}

/// A menu item with a tick when `on`.
fn check(ui: &mut egui::Ui, on: bool, text: &str, keys: &str) -> bool {
    ui.add(egui::Button::selectable(on, text).shortcut_text(shortcut(keys)))
        .clicked()
}

/// A greyed-out item for something that comes in a later step.
fn later(ui: &mut egui::Ui, text: &str, keys: &str, why: &str) {
    ui.add_enabled(false, egui::Button::new(text).shortcut_text(shortcut(keys)))
        .on_disabled_hover_text(why);
}

/// Key names on the right of a menu item, in the monospace font: egui's proportional
/// font has no arrow glyphs (→ ←).
fn shortcut(keys: &str) -> egui::RichText {
    egui::RichText::new(keys).monospace()
}
