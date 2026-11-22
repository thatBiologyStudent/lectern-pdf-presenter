//! Key mapping to actions and number+Enter jump (plan.md §8).
//!
//! Keys from every window go through one [`KeyInput`], so the presenter and the audience
//! window behave the same. The menu bar uses the same [`Action`]s.

use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Something the user wants done, independent of how they asked (key, click, menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    NextPage,
    PreviousPage,
    /// Next / previous logical slide (Beamer overlays grouped by page label).
    NextSlide,
    PreviousSlide,
    FirstPage,
    LastPage,
    /// Jump to page index (0-based) typed as digits + Enter.
    GoTo(u16),
    /// Toggle the black / white audience screen.
    Black,
    White,
    /// Freeze the audience screen while the presenter browses.
    Freeze,
    SwapScreens,
    NextMonitor,
    /// Put the slides on monitor `n` (index into the monitor list).
    AudienceTo(u8),
    TimerStart,
    TimerPause,
    TimerReset,
    /// Set the talk length (Timer menu).
    TalkLength,
    NotesBigger,
    NotesSmaller,
    /// Start presenting (start screen) / back to the first page (during a talk).
    StartFromBeginning,
    /// Start presenting at the current page (Enter on the start screen).
    Start,
    OpenFile,
    /// Open entry `n` of the recent files (File menu).
    OpenRecent(u8),
    /// Back to the start screen (asks first during a talk).
    ClosePresentation,
    /// Quit the app (asks first during a talk).
    Quit,
    /// Rehearsal: show / hide the slides in a normal window.
    SlidesWindow,
    /// Show / hide the key bindings dialog.
    KeyHelp,
    /// Show / hide the presenter's menu bar.
    ToggleMenuBar,
    /// Show / hide the render debug overlay.
    DebugOverlay,
    /// The "Next" preview switches between next page and next slide (View menu).
    NextPreviewMode,
    /// Open Prepare mode (write notes).
    EditNotes,
    /// Show the settings panel (gear, View menu, Ctrl+,).
    Settings,
    /// Read the PDF again (File ▸ Reload; it also happens by itself when the file changes).
    Reload,
}

/// The key bindings dialog (plan.md §8): what to press, and what it does. Keep in sync
/// with [`KeyInput::key`].
pub const KEY_HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Pages",
        &[
            ("→  ↓  Page Down  Space  Enter", "Next page"),
            ("Left click on the slide", "Next page"),
            ("←  ↑  Page Up  Backspace", "Previous page"),
            ("Shift+→  /  Shift+←", "Next / previous slide (skips overlays)"),
            ("Ctrl+→  /  Ctrl+←", "The same"),
            ("Home  /  End", "First / last page"),
            ("Number, then Enter", "Go to that page"),
            ("F5", "Back to the first page (starts the talk on the start screen)"),
        ],
    ),
    (
        "Prepare notes",
        &[
            ("Page Up  /  Page Down", "Previous / next slide, also while typing"),
            ("Esc", "Leave the text field; again: back to the start screen"),
        ],
    ),
    (
        "Beamer",
        &[
            ("B  or  .", "Black screen (again: show the slide)"),
            ("W  or  ,", "White screen (again: show the slide)"),
            ("F", "Freeze: the beamer keeps this page while you browse"),
            ("S", "Swap screens"),
            ("M", "Slides to the next screen"),
        ],
    ),
    (
        "Timer",
        &[
            ("T", "Start"),
            ("P  or  click on the timer", "Pause / continue"),
            ("R", "Reset"),
        ],
    ),
    (
        "Window",
        &[
            ("Ctrl+O", "Open PDF"),
            ("Esc  /  Ctrl+W", "End the talk (asks; Esc again confirms)"),
            ("Q  /  Ctrl+Q", "Quit (asks during a talk; Q again confirms)"),
            ("Ctrl+M", "Show / hide the menu bar"),
            ("Ctrl+,", "Settings"),
            ("F1", "This list"),
            ("Ctrl+D", "Render overlay: which pages are ready"),
            ("+  /  -", "Notes text bigger / smaller"),
        ],
    ),
];

/// Longest page number that can be typed (32 767 pages are enough).
const MAX_DIGITS: usize = 4;

/// Turns key presses into actions. Remembers digits typed for "number + Enter".
#[derive(Debug, Default)]
pub struct KeyInput {
    digits: String,
}

impl KeyInput {
    /// The page number typed so far (shown in the page bar), if any.
    pub fn pending_digits(&self) -> Option<&str> {
        (!self.digits.is_empty()).then_some(self.digits.as_str())
    }

    /// Forgets typed digits (e.g. when the talk ends).
    pub fn clear(&mut self) {
        self.digits.clear();
    }

    /// The action for a pressed key. `presenting` selects the key map: on the start screen
    /// only opening, closing and starting are keys.
    pub fn key(&mut self, key: &Key, mods: ModifiersState, presenting: bool) -> Option<Action> {
        let ctrl = mods.control_key() || mods.super_key();
        let char_is = |c: &str| matches!(key, Key::Character(k) if k.eq_ignore_ascii_case(c));

        if ctrl {
            self.digits.clear();
            return if char_is("o") {
                Some(Action::OpenFile)
            } else if char_is("w") {
                Some(Action::ClosePresentation)
            } else if char_is("q") {
                Some(Action::Quit)
            } else if char_is(",") {
                Some(Action::Settings)
            } else if presenting && matches!(key, Key::Named(NamedKey::ArrowRight)) {
                Some(Action::NextSlide)
            } else if presenting && matches!(key, Key::Named(NamedKey::ArrowLeft)) {
                Some(Action::PreviousSlide)
            } else if char_is("d") && presenting {
                Some(Action::DebugOverlay)
            } else if char_is("m") && presenting {
                Some(Action::ToggleMenuBar)
            } else {
                None
            };
        }
        if matches!(key, Key::Named(NamedKey::F1)) {
            self.digits.clear();
            return Some(Action::KeyHelp);
        }
        if !presenting {
            return match key {
                Key::Named(NamedKey::Enter) => Some(Action::Start),
                Key::Named(NamedKey::F5) => Some(Action::StartFromBeginning),
                _ => None,
            };
        }

        // Number + Enter.
        if let Key::Character(c) = key
            && let Some(d) = c.chars().next().filter(|d| d.is_ascii_digit() && c.len() == 1)
        {
            if self.digits.len() < MAX_DIGITS {
                self.digits.push(d);
            }
            return None;
        }
        if !self.digits.is_empty() {
            match key {
                Key::Named(NamedKey::Enter) => {
                    let n: u32 = self.digits.parse().unwrap_or(0);
                    self.digits.clear();
                    // Pages are counted from 1 for people; "0" means the first page too.
                    let index = n.saturating_sub(1).min(u32::from(u16::MAX)) as u16;
                    return Some(Action::GoTo(index));
                }
                Key::Named(NamedKey::Backspace) => {
                    self.digits.pop();
                    return None;
                }
                Key::Named(NamedKey::Escape) => {
                    self.digits.clear();
                    return None;
                }
                // Any other key: forget the number and do what the key says.
                _ => self.digits.clear(),
            }
        }

        let shift = mods.shift_key();
        Some(match key {
            Key::Named(NamedKey::ArrowRight) if shift => Action::NextSlide,
            Key::Named(NamedKey::ArrowLeft) if shift => Action::PreviousSlide,
            Key::Named(
                NamedKey::ArrowRight
                | NamedKey::ArrowDown
                | NamedKey::PageDown
                | NamedKey::Space
                | NamedKey::Enter,
            ) => Action::NextPage,
            Key::Named(
                NamedKey::ArrowLeft | NamedKey::ArrowUp | NamedKey::PageUp | NamedKey::Backspace,
            ) => Action::PreviousPage,
            Key::Named(NamedKey::Home) => Action::FirstPage,
            Key::Named(NamedKey::End) => Action::LastPage,
            Key::Named(NamedKey::F5) => Action::StartFromBeginning,
            Key::Named(NamedKey::Escape) => Action::ClosePresentation,
            _ if char_is("b") || char_is(".") => Action::Black,
            _ if char_is("w") || char_is(",") => Action::White,
            _ if char_is("f") => Action::Freeze,
            _ if char_is("s") => Action::SwapScreens,
            _ if char_is("m") => Action::NextMonitor,
            _ if char_is("t") => Action::TimerStart,
            _ if char_is("p") => Action::TimerPause,
            _ if char_is("r") => Action::TimerReset,
            _ if char_is("+") => Action::NotesBigger,
            _ if char_is("-") => Action::NotesSmaller,
            _ if char_is("q") => Action::Quit,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }
    fn named(k: NamedKey) -> Key {
        Key::Named(k)
    }
    const NONE: ModifiersState = ModifiersState::empty();

    fn press(input: &mut KeyInput, key: Key) -> Option<Action> {
        input.key(&key, NONE, true)
    }

    #[test]
    fn navigation_keys() {
        let mut k = KeyInput::default();
        for key in [NamedKey::ArrowRight, NamedKey::ArrowDown, NamedKey::PageDown, NamedKey::Space, NamedKey::Enter] {
            assert_eq!(press(&mut k, named(key)), Some(Action::NextPage), "{key:?}");
        }
        for key in [NamedKey::ArrowLeft, NamedKey::ArrowUp, NamedKey::PageUp, NamedKey::Backspace] {
            assert_eq!(press(&mut k, named(key)), Some(Action::PreviousPage), "{key:?}");
        }
        assert_eq!(press(&mut k, named(NamedKey::Home)), Some(Action::FirstPage));
        assert_eq!(press(&mut k, named(NamedKey::End)), Some(Action::LastPage));
        assert_eq!(press(&mut k, named(NamedKey::F5)), Some(Action::StartFromBeginning));
        assert_eq!(
            k.key(&named(NamedKey::ArrowRight), ModifiersState::SHIFT, true),
            Some(Action::NextSlide)
        );
        assert_eq!(
            k.key(&named(NamedKey::ArrowLeft), ModifiersState::SHIFT, true),
            Some(Action::PreviousSlide)
        );
        assert_eq!(
            k.key(&named(NamedKey::ArrowRight), ModifiersState::CONTROL, true),
            Some(Action::NextSlide)
        );
        assert_eq!(
            k.key(&named(NamedKey::ArrowLeft), ModifiersState::CONTROL, true),
            Some(Action::PreviousSlide)
        );
        assert_eq!(k.key(&named(NamedKey::ArrowRight), ModifiersState::CONTROL, false), None);
    }

    #[test]
    fn black_and_white_in_both_cases() {
        let mut k = KeyInput::default();
        for c in ["b", "B", "."] {
            assert_eq!(press(&mut k, ch(c)), Some(Action::Black), "{c}");
        }
        for c in ["w", "W", ","] {
            assert_eq!(press(&mut k, ch(c)), Some(Action::White), "{c}");
        }
    }

    #[test]
    fn ctrl_keys_work_everywhere() {
        let mut k = KeyInput::default();
        for presenting in [false, true] {
            assert_eq!(k.key(&ch("o"), ModifiersState::CONTROL, presenting), Some(Action::OpenFile));
            assert_eq!(
                k.key(&ch("w"), ModifiersState::CONTROL, presenting),
                Some(Action::ClosePresentation)
            );
            assert_eq!(k.key(&ch(","), ModifiersState::CONTROL, presenting), Some(Action::Settings));
        }
        assert_eq!(k.key(&ch(","), ModifiersState::empty(), true), Some(Action::White), "without Ctrl");
    }

    #[test]
    fn help_and_menu_keys() {
        let mut k = KeyInput::default();
        for presenting in [false, true] {
            assert_eq!(k.key(&named(NamedKey::F1), NONE, presenting), Some(Action::KeyHelp));
        }
        assert_eq!(k.key(&ch("m"), ModifiersState::CONTROL, true), Some(Action::ToggleMenuBar));
        assert_eq!(k.key(&ch("m"), ModifiersState::CONTROL, false), None);
        assert_eq!(k.key(&ch("d"), ModifiersState::CONTROL, true), Some(Action::DebugOverlay));
        assert_eq!(k.key(&ch("d"), ModifiersState::CONTROL, false), None);
        assert_eq!(press(&mut k, ch("m")), Some(Action::NextMonitor), "M without Ctrl");
    }

    #[test]
    fn end_and_quit_keys() {
        let mut k = KeyInput::default();
        assert_eq!(press(&mut k, named(NamedKey::Escape)), Some(Action::ClosePresentation));
        assert_eq!(press(&mut k, ch("q")), Some(Action::Quit));
        assert_eq!(press(&mut k, ch("Q")), Some(Action::Quit));
        for presenting in [false, true] {
            assert_eq!(k.key(&ch("q"), ModifiersState::CONTROL, presenting), Some(Action::Quit));
            assert_eq!(
                k.key(&ch("w"), ModifiersState::CONTROL, presenting),
                Some(Action::ClosePresentation)
            );
        }
        // On the start screen Esc and Q alone do nothing (Ctrl+Q quits).
        assert_eq!(k.key(&named(NamedKey::Escape), NONE, false), None);
        assert_eq!(k.key(&ch("q"), NONE, false), None);
    }

    #[test]
    fn start_screen_only_knows_start_keys() {
        let mut k = KeyInput::default();
        assert_eq!(k.key(&named(NamedKey::Enter), NONE, false), Some(Action::Start));
        assert_eq!(k.key(&named(NamedKey::F5), NONE, false), Some(Action::StartFromBeginning));
        assert_eq!(k.key(&named(NamedKey::ArrowRight), NONE, false), None);
        assert_eq!(k.key(&ch("b"), NONE, false), None);
        assert_eq!(k.key(&ch("5"), NONE, false), None);
        assert_eq!(k.pending_digits(), None);
    }

    #[test]
    fn number_and_enter_jumps() {
        let mut k = KeyInput::default();
        assert_eq!(press(&mut k, ch("1")), None);
        assert_eq!(press(&mut k, ch("2")), None);
        assert_eq!(k.pending_digits(), Some("12"));
        assert_eq!(press(&mut k, named(NamedKey::Enter)), Some(Action::GoTo(11)));
        assert_eq!(k.pending_digits(), None);
        // Enter without digits is "next" again.
        assert_eq!(press(&mut k, named(NamedKey::Enter)), Some(Action::NextPage));
    }

    #[test]
    fn number_editing() {
        let mut k = KeyInput::default();
        press(&mut k, ch("4"));
        press(&mut k, ch("2"));
        // Backspace removes a digit instead of going back a page.
        assert_eq!(press(&mut k, named(NamedKey::Backspace)), None);
        assert_eq!(k.pending_digits(), Some("4"));
        // Esc forgets the number instead of ending the talk.
        assert_eq!(press(&mut k, named(NamedKey::Escape)), None);
        assert_eq!(k.pending_digits(), None);
        // Another key forgets the number and does its own thing.
        press(&mut k, ch("7"));
        assert_eq!(press(&mut k, named(NamedKey::ArrowRight)), Some(Action::NextPage));
        assert_eq!(k.pending_digits(), None);
        // "0" and huge numbers stay in range.
        press(&mut k, ch("0"));
        assert_eq!(press(&mut k, named(NamedKey::Enter)), Some(Action::GoTo(0)));
        for _ in 0..6 {
            press(&mut k, ch("9"));
        }
        assert_eq!(k.pending_digits(), Some("9999"));
        assert_eq!(press(&mut k, named(NamedKey::Enter)), Some(Action::GoTo(9998)));
    }
}
