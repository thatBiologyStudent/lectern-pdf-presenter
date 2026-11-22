//! Password prompt, quit confirmation, notices.
//!
//! These are egui modals drawn inside the window, not native message boxes: a native
//! modal loop started from inside a winit event handler makes winit re-request paints
//! endlessly (100 % CPU, and Windows never shows the box). See the step 7 log.

/// A modal error notice with an OK button. Returns `true` once it is dismissed
/// (OK, Enter, Esc or a click outside).
pub fn error(ctx: &egui::Context, title: &str, message: &str) -> bool {
    let modal = egui::Modal::new(egui::Id::unique("error_dialog")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.label(egui::RichText::new(title).size(18.0).strong());
        ui.add_space(8.0);
        ui.label(message);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = ui.add(egui::Button::new("OK").min_size(egui::vec2(80.0, 28.0)));
            ok.request_focus();
            ok.clicked()
        })
        .inner
    });
    let enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    modal.inner || enter || modal.should_close()
}

/// The key bindings list (F1, Help menu). Returns `true` once it is closed (Close, Enter,
/// Esc or a click outside; F1 again is handled by the app).
pub fn key_help(ctx: &egui::Context) -> bool {
    let modal = egui::Modal::new(egui::Id::unique("key_help")).show(ctx, |ui| {
        ui.set_max_width(620.0);
        ui.label(egui::RichText::new("Key bindings").size(20.0).strong());
        ui.add_space(6.0);
        let max_height = (ctx.content_rect().height() - 160.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_height).show(ui, |ui| {
            // One grid for all groups, so the columns line up.
            egui::Grid::new("key_help_grid")
                .num_columns(2)
                .min_col_width(220.0)
                .spacing([16.0, 5.0])
                .show(ui, |ui| {
                    for (group, keys) in crate::input::KEY_HELP {
                        ui.label(
                            egui::RichText::new(*group)
                                .size(13.0)
                                .strong()
                                .color(egui::Color32::from_gray(150)),
                        );
                        ui.end_row();
                        for (key, what) in *keys {
                            ui.label(egui::RichText::new(*key).monospace().strong());
                            ui.label(*what);
                            ui.end_row();
                        }
                    }
                });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Every key is also in the menu bar (Ctrl+M shows it).")
                    .color(egui::Color32::from_gray(150)),
            );
        });
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = ui.add(egui::Button::new("Close").min_size(egui::vec2(80.0, 28.0)));
            close.request_focus();
            close.clicked()
        })
        .inner
    });
    let enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    modal.inner || enter || modal.should_close()
}

/// The talk length dialog (Timer menu). `text` is the minutes being typed (empty when the
/// dialog opens; `current` shows as a hint, and OK with nothing typed keeps it).
/// `Some(true)` = OK, `Some(false)` = cancelled.
pub fn talk_length(ctx: &egui::Context, text: &mut String, current_seconds: u32) -> Option<bool> {
    // Read before the field is drawn: the field takes the Enter that ends its editing.
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let modal = egui::Modal::new(egui::Id::unique("talk_length")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(egui::RichText::new("Talk length").size(18.0).strong());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let id = egui::Id::unique("talk_length_minutes");
            let hint = match (current_seconds / 60, current_seconds % 60) {
                (0, 0) => "none".to_owned(),
                (m, 0) => m.to_string(),
                (m, s) => format!("{m}:{s:02}"),
            };
            let output = egui::TextEdit::singleline(text)
                .id(id)
                .hint_text(hint)
                .desired_width(70.0)
                .char_limit(7)
                .show(ui);
            text.retain(|c| c.is_ascii_digit() || c == ':');
            // The field always has the keyboard (the clicked menu item would keep it
            // otherwise); OK / Cancel are clicks, Enter and Esc work anyway.
            if !output.response.has_focus() {
                output.response.request_focus();
            }
            ui.label("min   (or min:sec, e.g. 7:30; 0 = no limit)");
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "The timer shows the time left: yellow near the end, red when over.",
            )
            .color(egui::Color32::from_gray(150)),
        );
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = ui
                .add(egui::Button::new("OK").min_size(egui::vec2(80.0, 28.0)))
                .clicked();
            let cancel = ui.button("Cancel").clicked();
            (ok, cancel)
        })
        .inner
    });
    let (ok, cancel) = modal.inner;
    if ok || enter {
        Some(true)
    } else if cancel || modal.should_close() {
        Some(false)
    } else {
        None
    }
}

/// What is being confirmed during a talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// Esc, Ctrl+W, ✕, File ▸ Close, Alt+F4 on the beamer: back to the start screen.
    EndTalk,
    /// Q, Ctrl+Q, File ▸ Quit, closing the presenter window.
    Quit,
}

/// The answer to a [`Confirm`] dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmChoice {
    EndTalk,
    Quit,
    Keep,
}

/// "End the talk?" / "Quit?" during a talk. Keys are handled by the app (the key that
/// opened the dialog confirms, any other key keeps presenting), so this only reports the
/// buttons and a click outside (keep presenting). Esc is not read here: the Esc that
/// opened the dialog is still in this frame's input.
pub fn confirm(ctx: &egui::Context, what: Confirm, rehearsal: bool, elapsed: &str) -> Option<ConfirmChoice> {
    let talk = if rehearsal { "rehearsal" } else { "talk" };
    let modal = egui::Modal::new(egui::Id::unique("confirm_end")).show(ctx, |ui| {
        ui.set_max_width(440.0);
        let (title, text, key) = match what {
            Confirm::EndTalk => (
                format!("End the {talk}?"),
                "The slides close and the start screen comes back.",
                "Esc",
            ),
            Confirm::Quit => (
                "Quit Lectern?".to_owned(),
                "The slides and the presenter view close.",
                "Q",
            ),
        };
        ui.label(egui::RichText::new(title).size(18.0).strong());
        ui.add_space(8.0);
        ui.label(text);
        ui.label(
            egui::RichText::new(format!(
                "Press {key} again to confirm, any other key to keep presenting.  (Timer: {elapsed})"
            ))
            .color(egui::Color32::from_gray(150)),
        );
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let keep = ui
                .add(egui::Button::new("Keep presenting").min_size(egui::vec2(140.0, 28.0)))
                .clicked();
            let quit = ui.button("Quit").clicked();
            let end = what == Confirm::EndTalk
                && ui.button(format!("End {talk}")).clicked();
            if end {
                Some(ConfirmChoice::EndTalk)
            } else if quit {
                Some(ConfirmChoice::Quit)
            } else if keep {
                Some(ConfirmChoice::Keep)
            } else {
                None
            }
        })
        .inner
    });
    modal
        .inner
        .or_else(|| modal.backdrop_response.clicked().then_some(ConfirmChoice::Keep))
}

/// The answer to "The notes file changed outside the app".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesConflict {
    /// Load the file; the app's unsaved edits are dropped.
    LoadFile,
    /// Keep the app's notes and save them over the file.
    KeepMine,
}

/// Asked when the notes file changed on disk (another editor, a sync) while the app has
/// edits that aren't saved yet. No default: a click outside does nothing.
pub fn notes_conflict(ctx: &egui::Context, file_name: &str) -> Option<NotesConflict> {
    egui::Modal::new(egui::Id::unique("notes_conflict"))
        .show(ctx, |ui| {
            ui.set_max_width(480.0);
            ui.label(egui::RichText::new("The notes file changed").size(18.0).strong());
            ui.add_space(8.0);
            ui.label(format!(
                "{file_name} was changed outside Lectern (another editor or a sync) while \
                 your latest edits here weren't saved yet. Which version do you want to keep?"
            ));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mine = ui
                    .add(egui::Button::new("Keep mine").min_size(egui::vec2(120.0, 28.0)))
                    .on_hover_text("Save the notes as they are in the app over the file");
                let file = ui
                    .button("Load the file")
                    .on_hover_text("Show the file's version; your unsaved edits here are lost");
                if mine.clicked() {
                    Some(NotesConflict::KeepMine)
                } else if file.clicked() {
                    Some(NotesConflict::LoadFile)
                } else {
                    None
                }
            })
            .inner
        })
        .inner
}

/// What the user did in the password prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordAction {
    Submit,
    Cancel,
}

/// A modal password prompt for `file_name`. The text goes into `input` (shown masked).
/// `wrong` shows a "wrong password" message above the field.
/// Enter or "Open" submits, Esc or "Cancel" cancels; a click outside does nothing.
pub fn password(
    ctx: &egui::Context,
    file_name: &str,
    input: &mut String,
    wrong: bool,
) -> Option<PasswordAction> {
    let mut action = None;
    egui::Modal::new(egui::Id::unique("password_dialog")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(egui::RichText::new("Password required").size(18.0).strong());
        ui.add_space(8.0);
        ui.label(format!("\"{file_name}\" is protected. Enter its password to open it."));
        ui.add_space(8.0);
        if wrong {
            ui.colored_label(
                egui::Color32::from_rgb(0xff, 0x6b, 0x6b),
                "Wrong password. Please try again.",
            );
            ui.add_space(4.0);
        }
        let field = ui.add(
            egui::TextEdit::singleline(input)
                .password(true)
                .hint_text("Password")
                .desired_width(f32::INFINITY),
        );
        field.request_focus();
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = egui::vec2(80.0, 28.0);
            if ui.add(egui::Button::new("Open").min_size(size)).clicked() || enter {
                action = Some(PasswordAction::Submit);
            }
            if ui.add(egui::Button::new("Cancel").min_size(size)).clicked() {
                action = Some(PasswordAction::Cancel);
            }
        });
    });
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        action = Some(PasswordAction::Cancel);
    }
    action
}
