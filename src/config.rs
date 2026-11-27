//! Persisted settings and recent files (plan.md §9): `settings.toml` in the OS config
//! directory (Windows: `%APPDATA%\Lectern\config`). The environment variable
//! `LECTERN_SETTINGS` points to another file (tests, portable use). Settings from the
//! working title's folder (`rust-presenter`) are copied over once (see [`Settings::path`]).
//!
//! A missing file gives the defaults. A broken one is kept as `settings.toml.broken` for
//! the user to look at, and the defaults are used. Saving writes a temporary file and
//! renames it, so a crash never leaves a half-written file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::notes::beamer::NotesLayout;
use crate::state::NextPreview;

/// Notes text size: default and limits (points).
pub const DEFAULT_NOTES_FONT: f32 = 18.0;
pub const NOTES_FONT_RANGE: std::ops::RangeInclusive<f32> = 10.0..=48.0;

/// Hide the beamer's mouse pointer after this many seconds without movement (0 = never).
pub const DEFAULT_HIDE_CURSOR: u32 = 2;
pub const HIDE_CURSOR_RANGE: std::ops::RangeInclusive<u32> = 0..=30;
/// The countdown turns yellow / red this many minutes before the end (0 = never).
pub const DEFAULT_WARN_SOON: u32 = 5;
pub const DEFAULT_WARN_LAST: u32 = 1;
pub const WARN_RANGE: std::ops::RangeInclusive<u32> = 0..=60;

/// How many recent files are remembered.
pub const MAX_RECENT: usize = 10;

/// Everything that survives a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Recently opened PDFs, newest first.
    pub recent: Vec<String>,
    /// The beamer chosen for a monitor setup: [`crate::monitors::setup_key`] →
    /// [`crate::monitors::MonitorInfo::key`] of the monitor that got the slides.
    pub beamers: BTreeMap<String, String>,
    /// The presenter's menu bar is shown (Ctrl+M).
    pub menu_bar: bool,
    /// What the "Next" preview shows: the next page or the next logical slide.
    pub next_preview: NextPreview,
    /// Font size of the notes text in the presenter view (points; `+` / `-`).
    pub notes_font: f32,
    /// Beamer notes layout for PDFs without a choice of their own (settings panel).
    pub default_notes: NotesLayout,
    /// Seconds without mouse movement before the pointer hides on the beamer; 0 = never.
    pub hide_cursor_seconds: u32,
    /// The countdown turns yellow / red this many minutes before the end; 0 = never.
    pub warn_soon_minutes: u32,
    pub warn_last_minutes: u32,
    /// macOS: fullscreen without the Spaces animation (`set_simple_fullscreen`).
    pub macos_instant_fullscreen: bool,
    /// Prepare mode: the share of the height for the slide, and the thumbnail list's
    /// width (points); both dragged by the user.
    pub prepare_split: f32,
    pub prepare_list_width: f32,
    /// Presenter view: the most of the side panel's height the Next preview may take
    /// (the notes get the rest); dragged by the user.
    pub presenter_next_share: f32,
    /// Options per PDF (full path → options).
    pub pdfs: BTreeMap<String, PdfOptions>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            beamers: BTreeMap::new(),
            menu_bar: true,
            next_preview: NextPreview::Page,
            notes_font: DEFAULT_NOTES_FONT,
            default_notes: NotesLayout::Auto,
            hide_cursor_seconds: DEFAULT_HIDE_CURSOR,
            warn_soon_minutes: DEFAULT_WARN_SOON,
            warn_last_minutes: DEFAULT_WARN_LAST,
            macos_instant_fullscreen: true,
            prepare_split: crate::ui::prepare::DEFAULT_SPLIT,
            prepare_list_width: crate::ui::prepare::DEFAULT_LIST_WIDTH,
            presenter_next_share: crate::ui::presenter::DEFAULT_NEXT_SHARE,
            pdfs: BTreeMap::new(),
        }
    }
}

/// Options remembered for one PDF (start screen). Defaults are not written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PdfOptions {
    /// Talk length in seconds for the countdown (`None` = no limit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub talk_seconds: Option<u32>,
    /// Files written before minutes:seconds: the talk length in whole minutes. Read,
    /// never written; see [`PdfOptions::talk_length`].
    #[serde(skip_serializing)]
    pub talk_minutes: Option<u32>,
    /// Page the talk starts on, 1-based (`None` = the first).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_page: Option<u16>,
    /// Rehearsal: presenter view only, no beamer window.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rehearsal: bool,
    /// Where the Beamer notes are on the pages; `None` = the default from the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<NotesLayout>,
}

impl PdfOptions {
    /// The talk length in seconds, also from an older file's whole minutes.
    pub fn talk_length(&self) -> Option<u32> {
        self.talk_seconds
            .or_else(|| self.talk_minutes.map(|m| m.saturating_mul(60)))
    }
}

impl Settings {
    /// The countdown colours.
    pub fn warnings(&self) -> crate::state::Warnings {
        let minutes = |m: u32| std::time::Duration::from_secs(u64::from(m) * 60);
        crate::state::Warnings {
            soon: minutes(self.warn_soon_minutes),
            last: minutes(self.warn_last_minutes),
        }
    }

    /// How long the beamer's pointer stays after a movement (`None` = always shown).
    pub fn hide_cursor_after(&self) -> Option<std::time::Duration> {
        (self.hide_cursor_seconds > 0)
            .then(|| std::time::Duration::from_secs(u64::from(self.hide_cursor_seconds)))
    }

    /// Values a hand-edited file may have out of range are brought back into it.
    fn clamp(&mut self) {
        self.recent.truncate(MAX_RECENT);
        if !self.notes_font.is_finite() {
            self.notes_font = DEFAULT_NOTES_FONT;
        }
        self.notes_font = self.notes_font.clamp(*NOTES_FONT_RANGE.start(), *NOTES_FONT_RANGE.end());
        self.hide_cursor_seconds = self.hide_cursor_seconds.min(*HIDE_CURSOR_RANGE.end());
        self.warn_soon_minutes = self.warn_soon_minutes.min(*WARN_RANGE.end());
        self.warn_last_minutes = self.warn_last_minutes.min(*WARN_RANGE.end());
        let (split, width) = (crate::ui::prepare::SPLIT_RANGE, crate::ui::prepare::LIST_WIDTH_RANGE);
        self.prepare_split = if self.prepare_split.is_finite() {
            self.prepare_split.clamp(*split.start(), *split.end())
        } else {
            crate::ui::prepare::DEFAULT_SPLIT
        };
        self.prepare_list_width = if self.prepare_list_width.is_finite() {
            self.prepare_list_width.clamp(*width.start(), *width.end())
        } else {
            crate::ui::prepare::DEFAULT_LIST_WIDTH
        };
        let next = crate::ui::presenter::NEXT_SHARE_RANGE;
        self.presenter_next_share = if self.presenter_next_share.is_finite() {
            self.presenter_next_share.clamp(*next.start(), *next.end())
        } else {
            crate::ui::presenter::DEFAULT_NEXT_SHARE
        };
    }

    /// Where the settings live (`None` if the OS has no config directory for us). The
    /// first time, settings saved under the working title "rust-presenter" are copied
    /// here (the old file stays).
    pub fn path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("LECTERN_SETTINGS") {
            return Some(PathBuf::from(p));
        }
        let file = |name: &str| {
            directories::ProjectDirs::from("", "", name).map(|d| d.config_dir().join("settings.toml"))
        };
        let path = file("Lectern")?;
        if let Some(old) = file("rust-presenter") {
            copy_old_settings(&old, &path);
        }
        Some(path)
    }

    /// Loads the settings from `path`. Never fails: missing or broken files give defaults.
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                log::info!("No settings yet ({}), using defaults", path.display());
                return Self::default();
            }
            Err(err) => {
                log::warn!("Could not read {}: {err}; using defaults", path.display());
                return Self::default();
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut settings) => {
                settings.clamp();
                log::info!("Settings loaded from {}", path.display());
                settings
            }
            Err(err) => {
                let backup = path.with_extension("toml.broken");
                log::warn!(
                    "Settings file {} is broken ({err}); kept as {}, using defaults",
                    path.display(),
                    backup.display()
                );
                if let Err(err) = std::fs::copy(path, &backup) {
                    log::warn!("Could not keep a copy: {err}");
                }
                Self::default()
            }
        }
    }

    /// Writes the settings to `path` (temporary file + rename).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Puts `path` at the top of the recent files (moving it up if it is already there).
    pub fn add_recent(&mut self, path: &Path) {
        let path = path.to_string_lossy().into_owned();
        self.recent.retain(|p| !same_path(p, &path));
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
    }

    /// Removes `path` from the recent files.
    pub fn remove_recent(&mut self, path: &str) {
        self.recent.retain(|p| !same_path(p, path));
    }

    /// The beamer remembered for a monitor setup (a monitor key).
    pub fn beamer_for(&self, setup: &str) -> Option<&str> {
        self.beamers.get(setup).map(String::as_str)
    }

    /// Stores the options for the PDF at `path` (all defaults: forgets it). Returns `true`
    /// if something changed.
    pub fn set_pdf_options(&mut self, path: &str, options: PdfOptions) -> bool {
        let key = self
            .pdfs
            .keys()
            .find(|k| same_path(k, path))
            .cloned()
            .unwrap_or_else(|| path.to_owned());
        let old = self.pdfs.get(&key).cloned().unwrap_or_default();
        if old == options {
            return false;
        }
        if options == PdfOptions::default() {
            self.pdfs.remove(&key);
        } else {
            self.pdfs.insert(key, options);
        }
        true
    }

    /// The options remembered for the PDF at `path`.
    pub fn pdf_options(&self, path: &str) -> PdfOptions {
        self.pdfs
            .iter()
            .find(|(k, _)| same_path(k, path))
            .map(|(_, o)| o.clone())
            .unwrap_or_default()
    }

    /// Remembers `monitor` as the beamer for `setup`. Returns `true` if that is new.
    pub fn set_beamer(&mut self, setup: &str, monitor: &str) -> bool {
        if self.beamer_for(setup) == Some(monitor) {
            return false;
        }
        self.beamers.insert(setup.to_owned(), monitor.to_owned());
        true
    }
}

/// Copies the settings file `old` (the working title's) to `new` if there is none at
/// `new` yet. Returns whether it copied.
fn copy_old_settings(old: &Path, new: &Path) -> bool {
    if new.exists() || !old.exists() {
        return false;
    }
    let copied = new.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
        && std::fs::copy(old, new).is_ok();
    if copied {
        log::info!("Settings copied from {} to {}", old.display(), new.display());
    } else {
        log::warn!("Could not copy the old settings from {} to {}", old.display(), new.display());
    }
    copied
}

/// Paths are compared without case on Windows and macOS (case-insensitive file systems).
fn same_path(a: &str, b: &str) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lectern-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn save_and_load_round_trip() {
        let path = temp_file("round_trip/settings.toml"); // directory is created by save
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let mut s = Settings::default();
        s.add_recent(Path::new(r"C:\talks\a.pdf"));
        s.set_beamer("Built-in display 2560x1600 + EPSON PJ 1920x1080", "EPSON PJ 1920x1080");
        s.menu_bar = false;
        s.pdfs.insert(
            r"C:\talks\a.pdf".into(),
            PdfOptions {
                talk_seconds: Some(450),
                start_page: Some(3),
                rehearsal: true,
                notes: Some(NotesLayout::Bottom),
                ..PdfOptions::default()
            },
        );
        s.default_notes = NotesLayout::Right;
        s.hide_cursor_seconds = 0;
        s.warn_soon_minutes = 10;
        s.warn_last_minutes = 0;
        s.macos_instant_fullscreen = false;
        s.notes_font = 24.0;
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        assert!(!path.with_extension("toml.tmp").exists(), "temporary file renamed");
    }

    #[test]
    fn missing_file_gives_defaults() {
        let path = temp_file("does_not_exist.toml");
        let s = Settings::load(&path);
        assert_eq!(s, Settings::default());
        assert!(s.menu_bar);
    }

    #[test]
    fn broken_file_gives_defaults_and_is_kept() {
        let path = temp_file("broken.toml");
        std::fs::write(&path, "recent = [ this is not toml").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let backup = path.with_extension("toml.broken");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "recent = [ this is not toml");
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        // An older file (no menu_bar) with a key from a newer version.
        let path = temp_file("partial.toml");
        std::fs::write(&path, "recent = [\"x.pdf\"]\nfuture_option = 3\n").unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.recent, vec!["x.pdf".to_string()]);
        assert!(s.menu_bar, "missing field gets its default");
    }

    #[test]
    fn recent_files_newest_first_without_duplicates() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.add_recent(Path::new(&format!("{i}.pdf")));
        }
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], "11.pdf");
        s.add_recent(Path::new("5.pdf"));
        assert_eq!(s.recent[0], "5.pdf");
        assert_eq!(s.recent.iter().filter(|p| *p == "5.pdf").count(), 1);
        s.remove_recent("5.pdf");
        assert!(!s.recent.contains(&"5.pdf".to_string()));
    }

    #[test]
    fn pdf_options_defaults_are_not_stored() {
        let mut s = Settings::default();
        let o = PdfOptions {
            talk_seconds: Some(900),
            ..PdfOptions::default()
        };
        assert!(s.set_pdf_options(r"C:\A.pdf", o.clone()));
        if cfg!(any(windows, target_os = "macos")) {
            assert!(!s.set_pdf_options(r"c:\a.pdf", o.clone()), "same file, other case");
            assert_eq!(s.pdf_options(r"c:\a.pdf"), o);
        } else {
            assert!(!s.set_pdf_options(r"C:\A.pdf", o.clone()), "same file");
            assert_eq!(s.pdf_options(r"C:\A.pdf"), o);
            assert_eq!(s.pdf_options(r"c:\a.pdf"), PdfOptions::default());
        }
        assert!(s.set_pdf_options(r"C:\A.pdf", PdfOptions::default()));
        assert!(s.pdfs.is_empty());
        assert_eq!(s.pdf_options("other.pdf"), PdfOptions::default());
    }

    #[test]
    fn old_whole_minutes_still_load() {
        let path = temp_file("old_minutes.toml");
        std::fs::write(&path, "[pdfs.'a.pdf']\ntalk_minutes = 20\n").unwrap();
        let mut s = Settings::load(&path);
        assert_eq!(s.pdf_options("a.pdf").talk_length(), Some(1200));
        // Saved again, it is written in seconds only.
        let o = PdfOptions {
            talk_seconds: Some(1200),
            ..PdfOptions::default()
        };
        assert!(s.set_pdf_options("a.pdf", o));
        s.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("talk_seconds = 1200") && !text.contains("talk_minutes"), "{text}");
    }

    #[test]
    fn notes_layout_per_pdf_or_default() {
        // Older files wrote `notes = "bottom"`, or nothing for automatic.
        let path = temp_file("notes_layout.toml");
        std::fs::write(&path, "[pdfs.'a.pdf']\nnotes = \"bottom\"\n[pdfs.'b.pdf']\nrehearsal = true\n").unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.pdf_options("a.pdf").notes, Some(NotesLayout::Bottom));
        assert_eq!(s.pdf_options("b.pdf").notes, None, "uses the default from the settings");
        assert_eq!(s.default_notes, NotesLayout::Auto);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let path = temp_file("clamped.toml");
        std::fs::write(&path, "notes_font = 500.0\nhide_cursor_seconds = 9999\nwarn_soon_minutes = 1000\n").unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.notes_font, *NOTES_FONT_RANGE.end());
        assert_eq!(s.hide_cursor_seconds, *HIDE_CURSOR_RANGE.end());
        assert_eq!(s.warn_soon_minutes, *WARN_RANGE.end());
        assert_eq!(s.warn_last_minutes, DEFAULT_WARN_LAST);
        assert_eq!(s.hide_cursor_after(), Some(std::time::Duration::from_secs(30)));
        assert_eq!(Settings { hide_cursor_seconds: 0, ..s }.hide_cursor_after(), None);
    }

    #[test]
    fn old_settings_are_copied_once() {
        let dir = temp_file("rename");
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join("rust-presenter/config/settings.toml");
        let new = dir.join("Lectern/config/settings.toml");
        assert!(!copy_old_settings(&old, &new), "nothing to copy");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "menu_bar = false\n").unwrap();
        assert!(copy_old_settings(&old, &new));
        assert!(!Settings::load(&new).menu_bar);
        assert!(old.exists(), "the old file stays");
        std::fs::write(&new, "menu_bar = true\n").unwrap();
        assert!(!copy_old_settings(&old, &new), "never over the new file");
        assert!(Settings::load(&new).menu_bar);
    }

    #[test]
    fn beamer_per_setup() {
        let mut s = Settings::default();
        assert!(s.set_beamer("home", "EPSON 1920x1080"));
        assert!(!s.set_beamer("home", "EPSON 1920x1080"), "unchanged");
        assert!(s.set_beamer("hall", "NEC 1280x800"));
        assert_eq!(s.beamer_for("home"), Some("EPSON 1920x1080"));
        assert_eq!(s.beamer_for("hall"), Some("NEC 1280x800"));
        assert_eq!(s.beamer_for("office"), None);
    }
}
